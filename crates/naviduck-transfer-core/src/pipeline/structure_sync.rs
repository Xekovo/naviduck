//! Live Structure Synchronization comparison & guarded DDL deployment engine
//! (`F-XFER-003`, `80-data-transfer-sync.md` §§7.3, 7.5).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::CancelHandle;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{StructureCompareOptions, StructureDeployOptions, TransferError};
use naviduck_schema::schema_diff::{
    BaselineChange, LiveSchemaSnapshot, SchemaDiffItem, SchemaDiffOp, SchemaDiffPlan,
    SchemaItemKind, detect_target_changes, diff_live_snapshots, is_case_sensitive,
    load_live_snapshot, rebuild_schema_deploy_steps,
};
use naviduck_schema::table_design;
use naviduck_sql::dialect::Dialect;

use super::data_sync::{CompareStage, MAX_CLIPBOARD_BYTES, MAX_QUERY_EDITOR_STMTS};
use super::deploy::{DeployEvent, DeployReport, DeployStatement, compose_script_text};
use super::export::PauseController;
use super::row_writer::{SqlOutcome, exec_with_guard};

#[derive(Clone, Debug)]
pub enum StructureCompareEvent {
    Progress {
        side: &'static str,
        current_object: String,
        stage: CompareStage,
    },
}

pub struct StructureSyncCompareJob {
    pub source_session: SharedSession,
    pub target_session: SharedSession,
    pub source_dialect: Arc<dyn Dialect>,
    pub target_dialect: Arc<dyn Dialect>,
    pub source_scope: Scope,
    pub target_scope: Scope,
    pub source_driver: String,
    pub source_version: String,
    pub target_driver: String,
    pub target_version: String,
    pub options: StructureCompareOptions,
    pub include_system: bool,
}

#[derive(Clone, Debug)]
pub struct StructureCompareReport {
    pub plan: SchemaDiffPlan,
    pub target_snapshot: LiveSchemaSnapshot,
    pub cancelled: bool,
    pub fatal_error: Option<String>,
}

/// Runs live snapshot extraction on both endpoints and computes the structural diff plan.
pub async fn run_structure_compare<F>(
    job: StructureSyncCompareJob,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> StructureCompareReport
where
    F: FnMut(StructureCompareEvent) + Send + 'static,
{
    let mut out = StructureCompareReport {
        plan: SchemaDiffPlan::default(),
        target_snapshot: LiveSchemaSnapshot::default(),
        cancelled: false,
        fatal_error: None,
    };

    if let Some(handle) = sessions::session_cancel_handle(&job.source_session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    let cancel_src = Arc::clone(&cancel);
    let src_scope = job.source_scope.clone();
    let src_opts = job.options.clone();
    let src_drv = job.source_driver.clone();
    let src_ver = job.source_version.clone();
    let include_sys = job.include_system;
    let src_res = sessions::run_on(job.source_session.clone(), move |rel| {
        async move {
            let mut progress = |name: String| {
                on_event(StructureCompareEvent::Progress {
                    side: "source",
                    current_object: name,
                    stage: CompareStage::FetchingSourceInfo,
                });
            };
            load_live_snapshot(
                rel,
                &src_scope,
                &src_opts,
                &src_drv,
                &src_ver,
                include_sys,
                &cancel_src,
                &mut progress,
            )
            .await
        }
        .boxed()
    })
    .await;

    let src_snap = match src_res {
        Ok(Ok(Some(s))) => s,
        Ok(Ok(None)) => {
            out.cancelled = true;
            close_pair(&job.source_session, &job.target_session, &cancel_slot).await;
            return out;
        }
        Ok(Err(e)) => {
            out.fatal_error = Some(e.to_string());
            close_pair(&job.source_session, &job.target_session, &cancel_slot).await;
            return out;
        }
        Err(e) => {
            out.fatal_error = Some(e.to_string());
            close_pair(&job.source_session, &job.target_session, &cancel_slot).await;
            return out;
        }
    };

    if let Some(handle) = sessions::session_cancel_handle(&job.target_session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    let cancel_tgt = Arc::clone(&cancel);
    let tgt_scope = job.target_scope.clone();
    let tgt_opts = job.options.clone();
    let tgt_drv = job.target_driver.clone();
    let tgt_ver = job.target_version.clone();
    let tgt_dialect_for_names = Arc::clone(&job.target_dialect);
    let tgt_res = sessions::run_on(job.target_session.clone(), move |rel| {
        async move {
            let mut noop = |_name: String| {};
            let snap = load_live_snapshot(
                rel,
                &tgt_scope,
                &tgt_opts,
                &tgt_drv,
                &tgt_ver,
                include_sys,
                &cancel_tgt,
                &mut noop,
            )
            .await?;
            let Some(snap) = snap else {
                return Ok(None);
            };
            let occupied = if tgt_dialect_for_names.features().rebuilds_tables {
                table_design::sqlite_table_names(rel, &tgt_scope)
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            Ok(Some((snap, occupied)))
        }
        .boxed()
    })
    .await;

    close_pair(&job.source_session, &job.target_session, &cancel_slot).await;

    let (tgt_snap, occupied) = match tgt_res {
        Ok(Ok(Some(pair))) => pair,
        Ok(Ok(None)) => {
            out.cancelled = true;
            return out;
        }
        Ok(Err(e)) => {
            out.fatal_error = Some(e.to_string());
            return out;
        }
        Err(e) => {
            out.fatal_error = Some(e.to_string());
            return out;
        }
    };

    if cancel.load(Ordering::Relaxed) {
        out.cancelled = true;
        return out;
    }

    out.plan = diff_live_snapshots(
        &src_snap,
        &tgt_snap,
        &job.target_scope,
        job.source_dialect.as_ref(),
        job.target_dialect.as_ref(),
        &job.options,
        &occupied,
    );
    out.target_snapshot = tgt_snap;
    out
}

async fn close_pair(
    src: &SharedSession,
    dst: &SharedSession,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
) {
    *cancel_slot.lock().expect("cancel mutex") = None;
    if let Some(raw) = src.lock().await.take() {
        let _ = raw.close().await;
    }
    if let Some(raw) = dst.lock().await.take() {
        let _ = raw.close().await;
    }
}

#[derive(Clone, Debug)]
pub struct StructureDeployPlan {
    pub target_scope: Scope,
    pub target_dialect: Arc<dyn Dialect>,
    pub target_driver: String,
    pub target_version: String,
    pub compare_options: StructureCompareOptions,
    pub items: Vec<SchemaDiffItem>,
    pub statements: Vec<DeployStatement>,
    pub item_keys: Vec<String>,
    pub script_customized: bool,
}

impl StructureDeployPlan {
    pub fn compose_clipboard_capped(&self) -> (String, bool) {
        let full = compose_script_text(&self.statements);
        if full.len() <= MAX_CLIPBOARD_BYTES {
            return (full, false);
        }
        let mut cut = MAX_CLIPBOARD_BYTES;
        while cut > 0 && !full.is_char_boundary(cut) {
            cut -= 1;
        }
        (full[..cut].to_string(), true)
    }

    pub fn compose_query_editor_capped(&self) -> (String, bool) {
        let active: Vec<DeployStatement> = self
            .statements
            .iter()
            .filter(|s| s.enabled)
            .take(MAX_QUERY_EDITOR_STMTS)
            .cloned()
            .collect();
        let total_active = self.statements.iter().filter(|s| s.enabled).count();
        (
            compose_script_text(&active),
            total_active > MAX_QUERY_EDITOR_STMTS,
        )
    }
}

/// Builds ordered [`DeployStatement`]s from the checked [`SchemaDiffItem`]s.
pub fn build_structure_deploy_plan(
    items: &[SchemaDiffItem],
    target_dialect: Arc<dyn Dialect>,
    target_scope: Scope,
    target_driver: String,
    target_version: String,
    compare_options: StructureCompareOptions,
) -> StructureDeployPlan {
    let steps = rebuild_schema_deploy_steps(items, target_dialect.as_ref());
    let mut statements = Vec::with_capacity(steps.len());
    let mut item_keys = Vec::with_capacity(steps.len());
    for step in steps {
        let op_tag = match step.op {
            naviduck_schema::schema_diff::SchemaDiffOp::Create => "CREATE",
            naviduck_schema::schema_diff::SchemaDiffOp::Modify => "ALTER",
            naviduck_schema::schema_diff::SchemaDiffOp::Delete => "DROP",
            naviduck_schema::schema_diff::SchemaDiffOp::Same => "SAME",
        };
        let kind_tag = match step.kind {
            SchemaItemKind::Table => "TABLE",
            SchemaItemKind::View => "VIEW",
            SchemaItemKind::Function => "FUNCTION",
            SchemaItemKind::Procedure => "PROCEDURE",
            SchemaItemKind::Sequence => "SEQUENCE",
            SchemaItemKind::Event => "EVENT",
            SchemaItemKind::Trigger => "TRIGGER",
            SchemaItemKind::Index => "INDEX",
        };
        statements.push(DeployStatement {
            label: format!("{op_tag} {kind_tag}: {}", step.object_name),
            sql: step.sql,
            enabled: true,
        });
        item_keys.push(step.item_key);
    }
    StructureDeployPlan {
        target_scope,
        target_dialect,
        target_driver,
        target_version,
        compare_options,
        items: items.to_vec(),
        statements,
        item_keys,
        script_customized: false,
    }
}

#[derive(Clone, Debug)]
pub enum StructureDeployOutcome {
    BaselineChanged(Vec<BaselineChange>),
    Completed(DeployReport),
}

/// Checks concurrent target baseline changes (unless `skip_baseline_check` is true) and executes
/// the deployment plan. On `transactional_ddl == true` dialects, statements for each object run
/// inside a per-object short transaction so a failing object rolls back cleanly while
/// `continue_on_error` can proceed to subsequent objects.
#[allow(clippy::too_many_arguments)]
pub async fn execute_structure_deploy<F>(
    session: SharedSession,
    plan: StructureDeployPlan,
    options: StructureDeployOptions,
    skip_baseline_check: bool,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause: Arc<PauseController>,
    mut on_event: F,
) -> StructureDeployOutcome
where
    F: FnMut(DeployEvent) + Send + 'static,
{
    let active_indices: Vec<usize> = plan
        .statements
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.enabled.then_some(i))
        .collect();
    if active_indices.is_empty() {
        if let Some(raw) = session.lock().await.take() {
            let _ = raw.close().await;
        }
        return StructureDeployOutcome::Completed(DeployReport::default());
    }

    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    let cancel_c = Arc::clone(&cancel);
    let dialect = Arc::clone(&plan.target_dialect);
    let scope = plan.target_scope.clone();
    let total = active_indices.len();

    let exec_res = sessions::run_on(session.clone(), move |rel| {
        async move {
            sessions::prepare_database(rel, dialect.as_ref(), &scope.database).await?;
            if let Some(schema) = scope.schema.as_deref()
                && let Some(sql) = dialect.set_search_path_sql(schema)
            {
                let _ = rel.execute(&sql).await?;
            }

            if !skip_baseline_check {
                let mut noop = |_name: String| {};
                let fresh = load_live_snapshot(
                    rel,
                    &scope,
                    &plan.compare_options,
                    &plan.target_driver,
                    &plan.target_version,
                    false,
                    &cancel_c,
                    &mut noop,
                )
                .await?;
                let Some(fresh) = fresh else {
                    return Ok(StructureDeployOutcome::Completed(DeployReport {
                        total,
                        cancelled: true,
                        ..DeployReport::default()
                    }));
                };
                let selected: Vec<&SchemaDiffItem> = plan
                    .items
                    .iter()
                    .filter(|it| it.selected && it.selectable && it.op != SchemaDiffOp::Same)
                    .collect();
                let case_sensitive = is_case_sensitive(&plan.compare_options, dialect.as_ref());
                let changes = detect_target_changes(&selected, &fresh, case_sensitive);
                if !changes.is_empty() {
                    return Ok(StructureDeployOutcome::BaselineChanged(changes));
                }
            }

            let started = std::time::Instant::now();
            let mut report = DeployReport {
                total,
                ..DeployReport::default()
            };

            let transactional_ddl = dialect.features().transactional_ddl;
            let rebuild_prologue = dialect.structure_rebuild_prologue_sql();
            let rebuild_epilogue = dialect.structure_rebuild_epilogue_sql();
            for sql in &rebuild_prologue {
                let _ = rel.execute(sql).await;
            }
            let groups = group_active_statements(&plan, &active_indices, transactional_ddl);
            let mut done = 0usize;

            'outer: for group in groups {
                if cancel_c.load(Ordering::Relaxed) {
                    report.cancelled = true;
                    break;
                }
                if let Err(TransferError::Cancelled) = pause.wait_if_paused(&cancel_c).await {
                    report.cancelled = true;
                    break;
                }

                let use_tx = transactional_ddl;
                let mut tx_open = false;
                if use_tx {
                    let begin_sql = if dialect.features().begin_immediate {
                        "BEGIN IMMEDIATE"
                    } else {
                        dialect.begin_transaction()
                    };
                    if let Err(err) = rel.execute(begin_sql).await {
                        report.aborted_unknown = err.is_outcome_unknown();
                        report.fatal_error = Some(err.to_string());
                        on_event(DeployEvent::LogLine(format!("FATAL [BEGIN]: {err}")));
                        break;
                    }
                    tx_open = true;
                }

                let mut group_failed = false;
                let mut group_executed = 0usize;
                for stmt in &group {
                    if cancel_c.load(Ordering::Relaxed) {
                        report.cancelled = true;
                        group_failed = true;
                        break;
                    }
                    if let Err(TransferError::Cancelled) = pause.wait_if_paused(&cancel_c).await {
                        report.cancelled = true;
                        group_failed = true;
                        break;
                    }
                    if options.log_queries {
                        on_event(DeployEvent::LogLine(stmt.sql.clone()));
                    }
                    match exec_with_guard(rel, dialect.as_ref(), &stmt.sql, false, &mut 0).await {
                        SqlOutcome::Ok(_) => {
                            group_executed += 1;
                            done += 1;
                            if !use_tx {
                                report.succeeded += 1;
                            }
                            report.elapsed_ms = started.elapsed().as_millis() as u64;
                            on_event(DeployEvent::Progress {
                                done,
                                total,
                                succeeded: report.succeeded
                                    + if use_tx { group_executed } else { 0 },
                                failed: report.failed,
                                elapsed_ms: report.elapsed_ms,
                                current_label: stmt.label.clone(),
                            });
                        }
                        SqlOutcome::RowError(msg) => {
                            if !options.log_queries {
                                on_event(DeployEvent::LogLine(format!("SQL: {}", stmt.sql)));
                            }
                            on_event(DeployEvent::LogLine(format!(
                                "ERROR [{}]: {msg}",
                                stmt.label
                            )));
                            group_failed = true;
                            if use_tx {
                                // Entire object transaction will roll back; count all executed + this failed.
                                report.failed += 1;
                                done += 1;
                            } else {
                                report.failed += 1;
                                done += 1;
                            }
                            if !options.continue_on_error {
                                report.fatal_error = Some(msg);
                            }
                            break;
                        }
                        SqlOutcome::Fatal(msg, unknown) => {
                            report.failed += 1;
                            report.aborted_unknown = unknown;
                            report.fatal_error = Some(msg.clone());
                            on_event(DeployEvent::LogLine(format!(
                                "FATAL [{}]: {msg}",
                                stmt.label
                            )));
                            if tx_open && !unknown && rel.execute("ROLLBACK").await.is_ok() {
                                report.rolled_back = true;
                            }
                            break 'outer;
                        }
                    }
                }

                if tx_open {
                    if group_failed {
                        if rel.execute("ROLLBACK").await.is_ok() {
                            report.rolled_back = true;
                        }
                    } else if let Err(err) = rel.execute("COMMIT").await {
                        report.aborted_unknown = err.is_outcome_unknown();
                        report.fatal_error = Some(format!("COMMIT failed: {err}"));
                        report.failed += group_executed;
                        let _ = rel.execute("ROLLBACK").await;
                        break;
                    } else {
                        report.succeeded += group_executed;
                    }
                    report.elapsed_ms = started.elapsed().as_millis() as u64;
                    on_event(DeployEvent::Progress {
                        done,
                        total,
                        succeeded: report.succeeded,
                        failed: report.failed,
                        elapsed_ms: report.elapsed_ms,
                        current_label: group.first().map(|s| s.label.clone()).unwrap_or_default(),
                    });
                }

                if report.cancelled || (group_failed && !options.continue_on_error) {
                    break;
                }
            }

            for sql in &rebuild_epilogue {
                let _ = rel.execute(sql).await;
            }
            report.elapsed_ms = started.elapsed().as_millis() as u64;
            Ok(StructureDeployOutcome::Completed(report))
        }
        .boxed()
    })
    .await;

    *cancel_slot.lock().expect("cancel mutex") = None;
    if let Some(raw) = session.lock().await.take() {
        let _ = raw.close().await;
    }

    match exec_res {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(err)) => StructureDeployOutcome::Completed(DeployReport {
            total,
            failed: 1,
            aborted_unknown: err.is_outcome_unknown(),
            fatal_error: Some(err.to_string()),
            ..DeployReport::default()
        }),
        Err(err) => StructureDeployOutcome::Completed(DeployReport {
            total,
            failed: 1,
            fatal_error: Some(err.to_string()),
            ..DeployReport::default()
        }),
    }
}

fn group_active_statements(
    plan: &StructureDeployPlan,
    active_indices: &[usize],
    transactional_ddl: bool,
) -> Vec<Vec<DeployStatement>> {
    if !transactional_ddl || plan.script_customized {
        return active_indices
            .iter()
            .map(|&i| vec![plan.statements[i].clone()])
            .collect();
    }
    let mut groups: Vec<Vec<DeployStatement>> = Vec::new();
    let mut prev_key: Option<&str> = None;
    for &i in active_indices {
        let key = plan.item_keys.get(i).map(String::as_str).unwrap_or("");
        if prev_key == Some(key)
            && !key.is_empty()
            && let Some(last) = groups.last_mut()
        {
            last.push(plan.statements[i].clone());
            continue;
        }
        groups.push(vec![plan.statements[i].clone()]);
        prev_key = Some(key);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_db::{ConnectParams, connect};
    use naviduck_sqlite::SqliteDriver;

    #[tokio::test]
    async fn structure_compare_deploy_and_baseline_check_on_sqlite() {
        let dir = std::env::temp_dir().join(format!("naviduck-ss-pipe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.db");
        let dst_path = dir.join("dst.db");
        std::fs::write(&src_path, b"").unwrap();
        std::fs::write(&dst_path, b"").unwrap();

        let drv = Arc::new(SqliteDriver::default());
        let src_sess = connect(
            drv.clone(),
            ConnectParams {
                file: Some(src_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let dst_sess = connect(
            drv.clone(),
            ConnectParams {
                file: Some(dst_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let src_shared = Arc::new(tokio::sync::Mutex::new(Some(src_sess)));
        let dst_shared = Arc::new(tokio::sync::Mutex::new(Some(dst_sess)));
        sessions::run_on(src_shared.clone(), |rel| {
            async move {
                rel.execute(
                    "CREATE TABLE parent (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
                     CREATE TABLE child (id INTEGER PRIMARY KEY, pid INTEGER REFERENCES parent(id));
                     CREATE VIEW v_parent AS SELECT id, name FROM parent;",
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        sessions::run_on(dst_shared.clone(), |rel| {
            async move {
                rel.execute("CREATE TABLE legacy_only (id INTEGER PRIMARY KEY);")
                    .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();

        let dialect = Arc::new(naviduck_sqlite::SqliteDialect);
        let src_scope = Scope::new("c1", "main", None);
        let dst_scope = Scope::new("c2", "main", None);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_slot = Arc::new(Mutex::new(None));

        let report = run_structure_compare(
            StructureSyncCompareJob {
                source_session: src_shared,
                target_session: dst_shared,
                source_dialect: dialect.clone(),
                target_dialect: dialect.clone(),
                source_scope: src_scope.clone(),
                target_scope: dst_scope.clone(),
                source_driver: "sqlite".into(),
                source_version: "3".into(),
                target_driver: "sqlite".into(),
                target_version: "3".into(),
                options: StructureCompareOptions::default(),
                include_system: false,
            },
            cancel.clone(),
            cancel_slot.clone(),
            |_| {},
        )
        .await;
        assert!(report.fatal_error.is_none(), "{report:?}");
        assert!(!report.cancelled);
        assert!(
            report
                .plan
                .items
                .iter()
                .any(|i| i.name == "parent" && i.op == SchemaDiffOp::Create)
        );
        assert!(
            report
                .plan
                .items
                .iter()
                .any(|i| i.name == "child" && i.op == SchemaDiffOp::Create)
        );
        assert!(
            report
                .plan
                .items
                .iter()
                .any(|i| i.name == "v_parent" && i.op == SchemaDiffOp::Create)
        );
        assert!(
            report
                .plan
                .items
                .iter()
                .any(|i| i.name == "legacy_only" && i.op == SchemaDiffOp::Delete)
        );

        // Simulate concurrent external change on target before deploy:
        let mut ext = connect(
            drv.clone(),
            ConnectParams {
                file: Some(dst_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        ext.relational()
            .unwrap()
            .execute("CREATE TABLE parent (id INTEGER PRIMARY KEY);")
            .await
            .unwrap();
        ext.close().await.unwrap();

        let plan = build_structure_deploy_plan(
            &report.plan.items,
            dialect.clone(),
            dst_scope.clone(),
            "sqlite".into(),
            "3".into(),
            StructureCompareOptions::default(),
        );
        let deploy_sess = Arc::new(tokio::sync::Mutex::new(Some(
            connect(
                drv.clone(),
                ConnectParams {
                    file: Some(dst_path.clone()),
                    ..Default::default()
                },
            )
            .await
            .unwrap(),
        )));
        let outcome = execute_structure_deploy(
            deploy_sess,
            plan.clone(),
            StructureDeployOptions::default(),
            false,
            cancel.clone(),
            cancel_slot.clone(),
            PauseController::new(),
            |_| {},
        )
        .await;
        match outcome {
            StructureDeployOutcome::BaselineChanged(changes) => {
                assert!(changes.iter().any(|c| c.name == "parent"), "{changes:?}");
            }
            other => panic!("expected baseline mismatch, got {other:?}"),
        }

        // Remove conflicting external table and execute cleanly -> recompare yields all Same.
        let mut ext2 = connect(
            drv.clone(),
            ConnectParams {
                file: Some(dst_path.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        ext2.relational()
            .unwrap()
            .execute("DROP TABLE parent")
            .await
            .unwrap();
        ext2.close().await.unwrap();

        let deploy_sess2 = Arc::new(tokio::sync::Mutex::new(Some(
            connect(
                drv.clone(),
                ConnectParams {
                    file: Some(dst_path.clone()),
                    ..Default::default()
                },
            )
            .await
            .unwrap(),
        )));
        let outcome2 = execute_structure_deploy(
            deploy_sess2,
            plan,
            StructureDeployOptions::default(),
            false,
            cancel.clone(),
            cancel_slot.clone(),
            PauseController::new(),
            |_| {},
        )
        .await;
        match outcome2 {
            StructureDeployOutcome::Completed(rep) => {
                assert_eq!(rep.failed, 0, "{rep:?}");
                assert!(rep.succeeded > 0);
            }
            other => panic!("expected completed deploy, got {other:?}"),
        }

        // Recompare should now report all Same.
        let src2 = Arc::new(tokio::sync::Mutex::new(Some(
            connect(
                drv.clone(),
                ConnectParams {
                    file: Some(src_path),
                    ..Default::default()
                },
            )
            .await
            .unwrap(),
        )));
        let dst2 = Arc::new(tokio::sync::Mutex::new(Some(
            connect(
                drv,
                ConnectParams {
                    file: Some(dst_path),
                    ..Default::default()
                },
            )
            .await
            .unwrap(),
        )));
        let recompare = run_structure_compare(
            StructureSyncCompareJob {
                source_session: src2,
                target_session: dst2,
                source_dialect: dialect.clone(),
                target_dialect: dialect,
                source_scope: src_scope,
                target_scope: dst_scope,
                source_driver: "sqlite".into(),
                source_version: "3".into(),
                target_driver: "sqlite".into(),
                target_version: "3".into(),
                options: StructureCompareOptions::default(),
                include_system: false,
            },
            cancel,
            cancel_slot,
            |_| {},
        )
        .await;
        assert!(
            recompare
                .plan
                .items
                .iter()
                .all(|i| i.op == SchemaDiffOp::Same),
            "{:?}",
            recompare.plan.items
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
