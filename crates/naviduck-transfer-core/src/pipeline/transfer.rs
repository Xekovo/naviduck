//! Streaming Data Transfer execution engine (`F-XFER-001`, §5.6).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies. Supports both
//! live `Relational` connection targets (same-family and cross-dialect) and atomic `.sql` file
//! targets, batch-boundary pause/resume, cooperative cancellation, and `outcome_unknown` safety.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, ColumnInfo, Relational};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    ExportColumn, ExportValue, ObjectTransferMode, RecordRangeMode, SelectionSpec,
    TransferAdvancedOptions, TransferError,
};
use naviduck_schema::object_design::plan as plan_object_ddl;
use naviduck_schema::table_design::{self, TableDesign};
use naviduck_sql::definition::{DefinitionDraft, DefinitionKind};
use naviduck_sql::dialect::Dialect;

use crate::dump::{format_ddl_block, format_dump_value, topo_sort_tables};
use crate::encoding::{EncodedWriter, TextEncoding};
use crate::io::AtomicFileWriter;

use super::export::PauseController;
use super::recordset::{build_select_page_sql, resolve_active_field_map};
use super::row_writer::{
    RowInsertMode, SqlOutcome, build_transfer_write_sql, exec_key_probe_row, exec_with_guard,
};
use super::type_map_ddl::{build_table_transfer_ddl, build_view_transfer_ddl, convert_target_name};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTransferObject {
    pub kind: ObjectKind,
    pub source_name: String,
    pub mode: ObjectTransferMode,
}

pub enum TransferTarget {
    Connection {
        session: SharedSession,
        dialect: Arc<dyn Dialect>,
        scope: Scope,
        /// Optional admin/default-db session used when `create_target_db_schema` needs to
        /// create the target database before switching into it.
        admin_session: Option<SharedSession>,
    },
    SqlFile {
        path: PathBuf,
        encoding: TextEncoding,
        dialect: Arc<dyn Dialect>,
        target_scope: Scope,
    },
}

pub struct TransferJobConfig {
    pub source_session: SharedSession,
    pub source_dialect: Arc<dyn Dialect>,
    pub source_scope: Scope,
    pub target: TransferTarget,
    pub advanced: TransferAdvancedOptions,
    pub selection: SelectionSpec,
    pub object_modes: HashMap<String, ObjectTransferMode>,
    /// Pre-resolved snapshot when `selection` is `Explicit`; if `AllMatching`, the engine
    /// queries `list_objects` at startup to snapshot matching tables and views.
    pub resolved_objects: Vec<ResolvedTransferObject>,
}

#[derive(Clone, Debug)]
pub enum TransferEvent {
    Progress {
        objects_done: usize,
        objects_total: usize,
        current_object: String,
        processed_rows: u64,
        transferred_rows: u64,
        errors: u64,
        elapsed_ms: u64,
    },
    LogLine(String),
    Warning(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferReport {
    pub objects_done: usize,
    pub objects_total: usize,
    pub processed_rows: u64,
    pub transferred_rows: u64,
    pub errors: u64,
    pub elapsed_ms: u64,
    pub warnings: Vec<String>,
    pub output_path: Option<PathBuf>,
    pub cancelled: bool,
    pub outcome_unknown: bool,
    pub fatal_error: Option<String>,
}

/// Checks whether a connection transfer would destroy its own source tables via
/// `drop_before_create` or `empty_target_before_insert` in the same `(connection, db, schema)`.
///
/// Returns the list of colliding table names; callers must hard-block starting when non-empty.
pub fn find_self_destruction_collisions(
    source_scope: &Scope,
    target_scope: &Scope,
    adv: &TransferAdvancedOptions,
    objects: &[ResolvedTransferObject],
) -> Vec<String> {
    if !(adv.drop_before_create || adv.empty_target_before_insert) {
        return Vec::new();
    }
    if source_scope != target_scope {
        return Vec::new();
    }
    let source_names: BTreeSet<String> = objects
        .iter()
        .map(|o| o.source_name.to_ascii_lowercase())
        .collect();
    let mut hits = Vec::new();
    for obj in objects {
        let target_name = convert_target_name(
            &obj.source_name,
            adv,
            obj.mode.target_name_overridden,
            &obj.mode.target_name,
        );
        if target_name.eq_ignore_ascii_case(&obj.source_name)
            || source_names.contains(&target_name.to_ascii_lowercase())
        {
            hits.push(target_name);
        }
    }
    hits
}

/// Resolves the ordered list of source objects for execution.
async fn resolve_job_objects(
    source_rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    selection: &SelectionSpec,
    modes: &HashMap<String, ObjectTransferMode>,
    pre_resolved: &[ResolvedTransferObject],
) -> Result<Vec<ResolvedTransferObject>, TransferError> {
    match selection {
        SelectionSpec::Explicit { .. } => Ok(pre_resolved.to_vec()),
        SelectionSpec::AllMatching => {
            let mut out = Vec::new();
            for kind in [ObjectKind::Table, ObjectKind::View] {
                if !dialect.object_kinds().contains(&kind) {
                    continue;
                }
                let list = source_rel
                    .list_objects(scope, kind)
                    .await
                    .map_err(|e| TransferError::InvalidOption(e.to_string()))?;
                for info in list {
                    if dialect.is_system_object(&info.name) {
                        continue;
                    }
                    let mode = modes.get(&info.name).cloned().unwrap_or_default();
                    out.push(ResolvedTransferObject {
                        kind,
                        source_name: info.name,
                        mode,
                    });
                }
            }
            Ok(out)
        }
    }
}

struct SourceMetaSnapshot {
    columns: Vec<ColumnInfo>,
    fk_parents: Vec<String>,
    design: Option<TableDesign>,
    raw_ddl: Option<String>,
}

async fn load_source_meta(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    obj: &ResolvedTransferObject,
    same_family: bool,
    adv: &TransferAdvancedOptions,
) -> Result<SourceMetaSnapshot, TransferError> {
    let columns = rel
        .table_columns(scope, &obj.source_name)
        .await
        .map_err(|e| TransferError::InvalidOption(e.to_string()))?;
    if obj.kind == ObjectKind::View {
        let raw_ddl = if !obj.mode.transfer_as_table {
            rel.object_ddl(scope, ObjectKind::View, &obj.source_name)
                .await
                .ok()
        } else {
            None
        };
        return Ok(SourceMetaSnapshot {
            columns,
            fk_parents: Vec::new(),
            design: None,
            raw_ddl,
        });
    }

    let fks = rel
        .foreign_keys(scope, &obj.source_name)
        .await
        .unwrap_or_default();
    let fk_parents = fks.into_iter().map(|fk| fk.table).collect();

    let mut design = None;
    let mut raw_ddl = None;
    if adv.create_tables && same_family {
        if adv.use_show_create_ddl {
            raw_ddl = rel
                .object_ddl(scope, ObjectKind::Table, &obj.source_name)
                .await
                .ok();
        } else if dialect.features().table_designer
            && let Ok(snap) = table_design::load(rel, scope, &obj.source_name).await
        {
            design = Some(snap.design);
        }
    }
    Ok(SourceMetaSnapshot {
        columns,
        fk_parents,
        design,
        raw_ddl,
    })
}

/// Runs Data Transfer (`F-XFER-001`) against either a live `Connection` or an atomic `SqlFile`.
pub async fn run_data_transfer<F>(
    config: TransferJobConfig,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause: Arc<PauseController>,
    mut on_event: F,
) -> TransferReport
where
    F: FnMut(TransferEvent) + Send + 'static,
{
    let started = std::time::Instant::now();
    let mut report = TransferReport::default();

    let src_session = config.source_session.clone();
    let src_dialect = config.source_dialect.clone();
    let src_scope = config.source_scope.clone();
    let adv = config.advanced.clone();

    if let Some(handle) = sessions::session_cancel_handle(&src_session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    // Prepare source session & resolve snapshot objects + source metadata.
    let selection = config.selection.clone();
    let object_modes = config.object_modes.clone();
    let pre_resolved = config.resolved_objects.clone();

    let target_dialect = match &config.target {
        TransferTarget::Connection { dialect, .. } => dialect.clone(),
        TransferTarget::SqlFile { dialect, .. } => dialect.clone(),
    };
    let same_family = src_dialect.structure_sync_compatible(target_dialect.as_ref())
        && target_dialect.features().table_designer;

    let adv_prep = adv.clone();
    let src_scope_prep = src_scope.clone();
    let src_dialect_prep = src_dialect.clone();
    let prep_res = sessions::run_on(src_session.clone(), move |rel| {
        async move {
            sessions::prepare_database(rel, src_dialect_prep.as_ref(), &src_scope_prep.database)
                .await?;
            if let Some(schema) = src_scope_prep.schema.as_deref()
                && let Some(sql) = src_dialect_prep.set_search_path_sql(schema)
            {
                let _ = rel.execute(&sql).await?;
            }
            let objects = resolve_job_objects(
                rel,
                src_dialect_prep.as_ref(),
                &src_scope_prep,
                &selection,
                &object_modes,
                &pre_resolved,
            )
            .await
            .map_err(|e| naviduck_db::DbError::msg(e.to_string()))?;

            let mut metas = HashMap::new();
            for obj in &objects {
                let meta = load_source_meta(
                    rel,
                    src_dialect_prep.as_ref(),
                    &src_scope_prep,
                    obj,
                    same_family,
                    &adv_prep,
                )
                .await
                .map_err(|e| naviduck_db::DbError::msg(e.to_string()))?;
                metas.insert(obj.source_name.clone(), meta);
            }

            if adv_prep.lock_source_tables {
                let table_names: Vec<String> = objects
                    .iter()
                    .filter(|o| o.kind == ObjectKind::Table)
                    .map(|o| src_dialect_prep.qualified(&src_scope_prep, &o.source_name))
                    .collect();
                let refs: Vec<(&str, bool)> =
                    table_names.iter().map(|s| (s.as_str(), false)).collect();
                if let Some(lock_sql) = src_dialect_prep.lock_tables_sql(&refs) {
                    rel.execute(&lock_sql).await?;
                }
            }
            Ok((objects, metas))
        }
        .boxed()
    })
    .await;

    let (objects, metas) = match prep_res {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => {
            report.outcome_unknown = err.is_outcome_unknown();
            report.fatal_error = Some(err.to_string());
            cleanup_sessions(
                &src_session,
                src_dialect.as_ref(),
                adv.lock_source_tables,
                None,
                None,
                false,
                &cancel_slot,
            )
            .await;
            return report;
        }
        Err(join_err) => {
            report.fatal_error = Some(join_err.to_string());
            cleanup_sessions(
                &src_session,
                src_dialect.as_ref(),
                false,
                None,
                None,
                false,
                &cancel_slot,
            )
            .await;
            return report;
        }
    };

    report.objects_total = objects.len();
    if objects.is_empty() {
        cleanup_sessions(
            &src_session,
            src_dialect.as_ref(),
            adv.lock_source_tables,
            None,
            None,
            false,
            &cancel_slot,
        )
        .await;
        return report;
    }

    // Order tables by FK topological order; views follow tables.
    let table_names: Vec<String> = objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Table)
        .map(|o| o.source_name.clone())
        .collect();
    let deps: HashMap<String, Vec<String>> = metas
        .iter()
        .map(|(name, m)| (name.clone(), m.fk_parents.clone()))
        .collect();
    let (ordered_table_names, _cycles) = topo_sort_tables(&table_names, &deps);

    let mut ordered_objects = Vec::with_capacity(objects.len());
    for tname in &ordered_table_names {
        if let Some(o) = objects
            .iter()
            .find(|o| o.kind == ObjectKind::Table && o.source_name == *tname)
        {
            ordered_objects.push(o.clone());
        }
    }
    for o in &objects {
        if o.kind == ObjectKind::View {
            ordered_objects.push(o.clone());
        }
    }

    match config.target {
        TransferTarget::Connection {
            session: dst_session,
            dialect: dst_dialect,
            scope: dst_scope,
            admin_session,
        } => {
            let collisions =
                find_self_destruction_collisions(&src_scope, &dst_scope, &adv, &ordered_objects);
            if !collisions.is_empty() {
                report.fatal_error = Some(format!(
                    "Refusing same-scope destructive transfer on: {}",
                    collisions.join(", ")
                ));
                cleanup_sessions(
                    &src_session,
                    src_dialect.as_ref(),
                    adv.lock_source_tables,
                    Some(&dst_session),
                    admin_session.as_ref(),
                    false,
                    &cancel_slot,
                )
                .await;
                return report;
            }

            if adv.create_target_db_schema
                && let Err(err) = ensure_target_db_and_schema(
                    admin_session.as_ref().unwrap_or(&dst_session),
                    &dst_session,
                    &dst_dialect,
                    &dst_scope,
                )
                .await
            {
                report.outcome_unknown = err.is_outcome_unknown();
                report.fatal_error = Some(err.to_string());
                cleanup_sessions(
                    &src_session,
                    src_dialect.as_ref(),
                    adv.lock_source_tables,
                    Some(&dst_session),
                    admin_session.as_ref(),
                    false,
                    &cancel_slot,
                )
                .await;
                return report;
            }

            run_connection_transfer(
                &src_session,
                src_dialect.as_ref(),
                &src_scope,
                &dst_session,
                &dst_dialect,
                &dst_scope,
                &adv,
                &ordered_objects,
                &metas,
                &cancel,
                &pause,
                started,
                &mut report,
                &mut on_event,
            )
            .await;

            cleanup_sessions(
                &src_session,
                src_dialect.as_ref(),
                adv.lock_source_tables && !report.outcome_unknown,
                Some(&dst_session),
                admin_session.as_ref(),
                adv.lock_target_tables && !report.outcome_unknown,
                &cancel_slot,
            )
            .await;
        }
        TransferTarget::SqlFile {
            path,
            encoding,
            dialect: file_dialect,
            target_scope,
        } => {
            run_file_transfer(
                &src_session,
                src_dialect.as_ref(),
                &src_scope,
                &path,
                encoding,
                file_dialect.as_ref(),
                &target_scope,
                &adv,
                &ordered_objects,
                &metas,
                &cancel,
                &pause,
                started,
                &mut report,
                &mut on_event,
            )
            .await;

            cleanup_sessions(
                &src_session,
                src_dialect.as_ref(),
                adv.lock_source_tables && !report.outcome_unknown,
                None,
                None,
                false,
                &cancel_slot,
            )
            .await;
        }
    }

    report.elapsed_ms = started.elapsed().as_millis() as u64;
    report
}

async fn ensure_target_db_and_schema(
    admin_session: &SharedSession,
    dst_session: &SharedSession,
    dialect: &Arc<dyn Dialect>,
    scope: &Scope,
) -> naviduck_db::DbResult<()> {
    let Some(_family) = dialect.definition_family() else {
        return Ok(());
    };
    if !scope.database.trim().is_empty() && !dialect.features().has_schemas {
        let dbs = sessions::run_on(admin_session.clone(), |rel| {
            async move { rel.list_databases().await }.boxed()
        })
        .await
        .map_err(|e| naviduck_db::DbError::msg(e.to_string()))??;
        if !dbs.iter().any(|d| d.eq_ignore_ascii_case(&scope.database)) {
            let mut draft = DefinitionDraft::new(DefinitionKind::Database);
            draft.name = scope.database.clone();
            if let Ok(stmts) = plan_object_ddl(dialect.as_ref(), scope, &draft) {
                sessions::run_on(admin_session.clone(), move |rel| {
                    async move {
                        for sql in stmts {
                            rel.execute(&sql).await?;
                        }
                        Ok(())
                    }
                    .boxed()
                })
                .await
                .map_err(|e| naviduck_db::DbError::msg(e.to_string()))??;
            }
        }
    }

    if dialect.features().has_schemas
        && let Some(schema) = scope.schema.as_deref().filter(|s| !s.is_empty())
    {
        let schema_owned = schema.to_string();
        let db_owned = scope.database.clone();
        let scope_owned = scope.clone();
        let dialect_owned = Arc::clone(dialect);
        sessions::run_on(dst_session.clone(), move |rel| {
            async move {
                sessions::prepare_database(rel, dialect_owned.as_ref(), &db_owned).await?;
                let schemas = rel.list_schemas().await?;
                if !schemas
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&schema_owned))
                {
                    let mut draft = DefinitionDraft::new(DefinitionKind::Schema);
                    draft.name = schema_owned;
                    if let Ok(stmts) = plan_object_ddl(dialect_owned.as_ref(), &scope_owned, &draft)
                    {
                        for sql in stmts {
                            rel.execute(&sql).await?;
                        }
                    }
                }
                Ok(())
            }
            .boxed()
        })
        .await
        .map_err(|e| naviduck_db::DbError::msg(e.to_string()))??;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_connection_transfer(
    src_session: &SharedSession,
    src_dialect: &dyn Dialect,
    src_scope: &Scope,
    dst_session: &SharedSession,
    dst_dialect: &Arc<dyn Dialect>,
    dst_scope: &Scope,
    adv: &TransferAdvancedOptions,
    objects: &[ResolvedTransferObject],
    metas: &HashMap<String, SourceMetaSnapshot>,
    cancel: &Arc<AtomicBool>,
    pause: &Arc<PauseController>,
    started: std::time::Instant,
    report: &mut TransferReport,
    on_event: &mut (dyn FnMut(TransferEvent) + Send),
) {
    // Prepare destination session context.
    let dst_db = dst_scope.database.clone();
    let dst_schema = dst_scope.schema.clone();
    let dst_dialect_init = Arc::clone(dst_dialect);
    let init_res = sessions::run_on(dst_session.clone(), move |rel| {
        async move {
            sessions::prepare_database(rel, dst_dialect_init.as_ref(), &dst_db).await?;
            if let Some(s) = dst_schema.as_deref()
                && let Some(sql) = dst_dialect_init.set_search_path_sql(s)
            {
                let _ = rel.execute(&sql).await?;
            }
            Ok(())
        }
        .boxed()
    })
    .await;
    let init_res = init_res
        .map_err(|e| naviduck_db::DbError::msg(e.to_string()))
        .and_then(|r| r);
    if let Err(err) = init_res {
        report.fatal_error = Some(err.to_string());
        return;
    }

    let dst_dialect_ref = dst_dialect.as_ref();

    // Disable FK checks on target session outside single-transaction if supported.
    let fk_pair = if adv.include_foreign_keys {
        dst_dialect.import_fk_check_sql()
    } else {
        None
    };
    if let Some((disable_fk, _)) = fk_pair {
        let _ = sessions::run_on(dst_session.clone(), move |rel| {
            async move { rel.execute(disable_fk).await }.boxed()
        })
        .await;
    }

    let mut post_data_constraints: Vec<String> = Vec::new();
    let mut post_data_triggers: Vec<String> = Vec::new();
    let mut dropped_targets: BTreeSet<String> = BTreeSet::new();

    // Step 1: Drop target views and tables in reverse FK topological order.
    if adv.drop_before_create {
        for obj in objects.iter().rev() {
            if cancel.load(Ordering::Relaxed) {
                report.cancelled = true;
                break;
            }
            let target_name = convert_target_name(
                &obj.source_name,
                adv,
                obj.mode.target_name_overridden,
                &obj.mode.target_name,
            );
            let drop_kind = if obj.kind == ObjectKind::View && !obj.mode.transfer_as_table {
                ObjectKind::View
            } else {
                ObjectKind::Table
            };
            if let Some(drop_sql) = dst_dialect.drop_object_sql(
                dst_scope,
                drop_kind,
                &target_name,
                true,
                adv.drop_cascade,
            ) {
                on_event(TransferEvent::LogLine(format!("DROP: {drop_sql}")));
                let res = sessions::run_on(dst_session.clone(), move |rel| {
                    async move { rel.execute(&drop_sql).await }.boxed()
                })
                .await;
                match res {
                    Ok(Ok(_)) => {
                        dropped_targets.insert(target_name.to_ascii_lowercase());
                    }
                    Ok(Err(err)) => {
                        report.errors += 1;
                        on_event(TransferEvent::LogLine(format!(
                            "ERROR dropping {target_name}: {err}"
                        )));
                        if err.is_session_lost()
                            || err.is_outcome_unknown()
                            || !adv.continue_on_error
                        {
                            report.outcome_unknown = err.is_outcome_unknown();
                            report.fatal_error = Some(err.to_string());
                            break;
                        }
                    }
                    Err(join_err) => {
                        report.fatal_error = Some(join_err.to_string());
                        break;
                    }
                }
            }
        }
    }

    if report.cancelled || report.fatal_error.is_some() {
        restore_fk_checks(dst_session, fk_pair, report.outcome_unknown).await;
        return;
    }

    // Lock target tables if requested.
    if adv.lock_target_tables {
        let names: Vec<String> = objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Table || o.mode.transfer_as_table)
            .map(|o| {
                let tn = convert_target_name(
                    &o.source_name,
                    adv,
                    o.mode.target_name_overridden,
                    &o.mode.target_name,
                );
                dst_dialect.qualified(dst_scope, &tn)
            })
            .collect();
        let refs: Vec<(&str, bool)> = names.iter().map(|s| (s.as_str(), true)).collect();
        if let Some(lock_sql) = dst_dialect.lock_tables_sql(&refs) {
            let res = sessions::run_on(dst_session.clone(), move |rel| {
                async move { rel.execute(&lock_sql).await }.boxed()
            })
            .await;
            if let Ok(Err(err)) = res {
                report.fatal_error = Some(err.to_string());
                restore_fk_checks(dst_session, fk_pair, report.outcome_unknown).await;
                return;
            }
        }
    }

    let single_tx = adv.use_single_transaction && adv.use_transaction && !adv.lock_target_tables;
    let mut single_tx_open = false;
    if single_tx {
        let begin = dst_dialect.begin_transaction();
        let res = sessions::run_on(dst_session.clone(), move |rel| {
            async move { rel.execute(begin).await }.boxed()
        })
        .await;
        match res {
            Ok(Ok(_)) => single_tx_open = true,
            Ok(Err(err)) => {
                report.outcome_unknown = err.is_outcome_unknown();
                report.fatal_error = Some(err.to_string());
                restore_fk_checks(dst_session, fk_pair, report.outcome_unknown).await;
                return;
            }
            Err(join_err) => {
                report.fatal_error = Some(join_err.to_string());
                restore_fk_checks(dst_session, fk_pair, report.outcome_unknown).await;
                return;
            }
        }
    }

    let mut sp_seq = 0u64;
    for (idx, obj) in objects.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        if let Err(TransferError::Cancelled) = pause.wait_if_paused(cancel).await {
            report.cancelled = true;
            break;
        }

        let target_name = convert_target_name(
            &obj.source_name,
            adv,
            obj.mode.target_name_overridden,
            &obj.mode.target_name,
        );
        let Some(meta) = metas.get(&obj.source_name) else {
            continue;
        };

        let src_col_names: Vec<String> = meta.columns.iter().map(|c| c.name.clone()).collect();
        let src_col_types: Vec<String> = meta.columns.iter().map(|c| c.type_name.clone()).collect();
        let active_fields =
            resolve_active_field_map(&src_col_names, &src_col_types, &obj.mode, adv.ignore_lob);

        // Step 2: Create target table or view if requested.
        let mut ddl_failed = false;
        if adv.create_tables {
            let prep = if obj.kind == ObjectKind::View {
                build_view_transfer_ddl(
                    src_dialect,
                    dst_dialect_ref,
                    dst_scope,
                    &target_name,
                    &meta.columns,
                    meta.raw_ddl.as_deref(),
                    obj.mode.transfer_as_table,
                    adv,
                )
            } else {
                build_table_transfer_ddl(
                    src_dialect,
                    dst_dialect_ref,
                    dst_scope,
                    &obj.source_name,
                    &target_name,
                    &meta.columns,
                    &active_fields,
                    meta.design.as_ref(),
                    meta.raw_ddl.as_deref(),
                    !meta.fk_parents.is_empty(),
                    adv,
                )
            };
            for w in prep.warnings {
                report.warnings.push(w.clone());
                on_event(TransferEvent::Warning(w));
            }
            post_data_constraints.extend(prep.post_data_constraints);
            post_data_triggers.extend(prep.post_data);

            for ddl_sql in prep.pre_data {
                let res = sessions::run_on(dst_session.clone(), move |rel| {
                    async move { rel.execute(&ddl_sql).await }.boxed()
                })
                .await;
                if let Ok(Err(err)) = res {
                    ddl_failed = true;
                    report.errors += 1;
                    on_event(TransferEvent::LogLine(format!(
                        "ERROR creating {target_name}: {err}"
                    )));
                    if single_tx
                        || err.is_session_lost()
                        || err.is_outcome_unknown()
                        || !adv.continue_on_error
                    {
                        report.outcome_unknown = err.is_outcome_unknown();
                        report.fatal_error = Some(err.to_string());
                        break;
                    }
                }
            }
        }

        if report.fatal_error.is_some() {
            break;
        }
        if ddl_failed {
            report.objects_done = idx + 1;
            continue;
        }

        // Step 3: Transfer records when enabled and object is a table or materialized view.
        let transfers_rows =
            adv.create_records && (obj.kind == ObjectKind::Table || obj.mode.transfer_as_table);
        if transfers_rows && !active_fields.is_empty() {
            let empty_before = adv.empty_target_before_insert
                && !dropped_targets.contains(&target_name.to_ascii_lowercase());
            if empty_before {
                let del_sql = format!(
                    "DELETE FROM {}",
                    dst_dialect.qualified(dst_scope, &target_name)
                );
                let res = sessions::run_on(dst_session.clone(), move |rel| {
                    async move { rel.execute(&del_sql).await }.boxed()
                })
                .await;
                if let Ok(Err(err)) = res {
                    report.errors += 1;
                    on_event(TransferEvent::LogLine(format!(
                        "ERROR emptying {target_name}: {err}"
                    )));
                    if single_tx
                        || err.is_session_lost()
                        || err.is_outcome_unknown()
                        || !adv.continue_on_error
                    {
                        report.outcome_unknown = err.is_outcome_unknown();
                        report.fatal_error = Some(err.to_string());
                        break;
                    }
                }
            }

            let target_col_names: Vec<String> = active_fields
                .iter()
                .map(|f| f.target_name.clone())
                .collect();
            let key_cols: Vec<String> = active_fields
                .iter()
                .filter(|f| {
                    meta.columns
                        .iter()
                        .any(|c| c.name.eq_ignore_ascii_case(&f.source_name) && c.primary_key)
                })
                .map(|f| f.target_name.clone())
                .collect();
            let src_proj: Vec<String> = active_fields
                .iter()
                .map(|f| f.source_name.clone())
                .collect();
            let order_by_cols: Vec<String> = {
                let mut pk: Vec<String> = meta
                    .columns
                    .iter()
                    .filter(|c| c.primary_key)
                    .map(|c| c.name.clone())
                    .collect();
                if pk.is_empty()
                    && let Some(first) = src_proj.first()
                {
                    pk.push(first.clone());
                }
                pk
            };

            let (filters, tx_per_recordset, batch_rows) = match &obj.mode.range {
                RecordRangeMode::CustomRecordsets {
                    filters,
                    use_transaction_per_recordset,
                } if obj.mode.is_advanced && !filters.is_empty() => (
                    filters.iter().map(|f| Some(f.clone())).collect(),
                    *use_transaction_per_recordset,
                    1_000u64,
                ),
                RecordRangeMode::BatchRows { rows } if obj.mode.is_advanced => {
                    (vec![None], false, (*rows).max(1))
                }
                _ => (vec![None], false, 1_000u64),
            };

            let per_batch_tx = !single_tx
                && adv.use_transaction
                && !adv.lock_target_tables
                && matches!(obj.mode.range, RecordRangeMode::BatchRows { .. })
                && obj.mode.is_advanced;
            let per_recordset_tx =
                !single_tx && adv.use_transaction && !adv.lock_target_tables && tx_per_recordset;
            let per_table_tx = !single_tx
                && adv.use_transaction
                && !adv.lock_target_tables
                && !per_batch_tx
                && !per_recordset_tx;

            let insert_mode = if adv.use_ignore_insert {
                RowInsertMode::Ignore
            } else if adv.use_replace_insert {
                RowInsertMode::Replace
            } else {
                RowInsertMode::Normal
            };
            let max_stmt_bytes = adv.max_statement_kb.max(16) * 1024;
            let use_extended =
                adv.use_extended_insert && dst_dialect.features().supports_extended_insert;

            let mut table_tx_open = false;
            if per_table_tx {
                let begin = dst_dialect.begin_transaction();
                if let Ok(Err(err)) = sessions::run_on(dst_session.clone(), move |rel| {
                    async move { rel.execute(begin).await }.boxed()
                })
                .await
                {
                    report.outcome_unknown = err.is_outcome_unknown();
                    report.fatal_error = Some(err.to_string());
                    break;
                }
                table_tx_open = true;
            }

            'filters: for filter_opt in filters {
                let mut rs_tx_open = false;
                if per_recordset_tx {
                    let begin = dst_dialect.begin_transaction();
                    if let Ok(Err(err)) = sessions::run_on(dst_session.clone(), move |rel| {
                        async move { rel.execute(begin).await }.boxed()
                    })
                    .await
                    {
                        report.outcome_unknown = err.is_outcome_unknown();
                        report.fatal_error = Some(err.to_string());
                        break;
                    }
                    rs_tx_open = true;
                }

                let mut offset = 0u64;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        report.cancelled = true;
                        break;
                    }
                    if let Err(TransferError::Cancelled) = pause.wait_if_paused(cancel).await {
                        report.cancelled = true;
                        break;
                    }

                    let select_sql = build_select_page_sql(
                        src_dialect,
                        src_scope,
                        &obj.source_name,
                        &src_proj,
                        filter_opt.as_deref(),
                        &order_by_cols,
                        Some(batch_rows),
                        offset,
                    );
                    let page = match sessions::run_on(src_session.clone(), move |rel| {
                        async move { rel.read_export_query(&select_sql).await }.boxed()
                    })
                    .await
                    {
                        Ok(Ok(p)) => p,
                        Ok(Err(err)) => {
                            report.errors += 1;
                            on_event(TransferEvent::LogLine(format!(
                                "ERROR reading {}: {err}",
                                obj.source_name
                            )));
                            if single_tx || !adv.continue_on_error || err.is_session_lost() {
                                report.outcome_unknown = err.is_outcome_unknown();
                                report.fatal_error = Some(err.to_string());
                            }
                            break;
                        }
                        Err(join_err) => {
                            report.fatal_error = Some(join_err.to_string());
                            break;
                        }
                    };

                    let row_count = page.rows.len();
                    if row_count == 0 {
                        break;
                    }
                    report.processed_rows += row_count as u64;

                    let mut formatted_rows = Vec::with_capacity(row_count);
                    for row in &page.rows {
                        let mut tuple = Vec::with_capacity(active_fields.len());
                        let mut row_bad = false;
                        for (ci, _) in active_fields.iter().enumerate() {
                            let val = row.get(ci).unwrap_or(&ExportValue::Null);
                            match format_dump_value(val, dst_dialect_ref) {
                                Ok(lit) => tuple.push(lit),
                                Err(err) => {
                                    report.errors += 1;
                                    row_bad = true;
                                    on_event(TransferEvent::LogLine(format!(
                                        "ERROR formatting {}: {err}",
                                        obj.source_name
                                    )));
                                    if single_tx || !adv.continue_on_error {
                                        report.fatal_error = Some(err.to_string());
                                        break;
                                    }
                                    break;
                                }
                            }
                        }
                        if report.fatal_error.is_some() {
                            break;
                        }
                        if !row_bad {
                            formatted_rows.push(tuple);
                        }
                    }

                    if report.fatal_error.is_some() {
                        break;
                    }

                    let mut batch_tx_open = false;
                    if per_batch_tx {
                        let begin = dst_dialect.begin_transaction();
                        if let Ok(Err(err)) = sessions::run_on(dst_session.clone(), move |rel| {
                            async move { rel.execute(begin).await }.boxed()
                        })
                        .await
                        {
                            report.outcome_unknown = err.is_outcome_unknown();
                            report.fatal_error = Some(err.to_string());
                            break;
                        }
                        batch_tx_open = true;
                    }

                    let use_savepoints = !single_tx
                        && (table_tx_open || rs_tx_open || batch_tx_open)
                        && adv.continue_on_error
                        && dst_dialect.features().errors_abort_transaction;

                    let write_res = write_chunk_to_connection(
                        dst_session,
                        Arc::clone(dst_dialect),
                        dst_scope,
                        &target_name,
                        &target_col_names,
                        &key_cols,
                        &formatted_rows,
                        insert_mode,
                        adv.use_complete_insert,
                        use_extended && !adv.continue_on_error,
                        max_stmt_bytes,
                        use_savepoints,
                        &mut sp_seq,
                        adv.continue_on_error && !single_tx,
                    )
                    .await;

                    match write_res {
                        Ok((ok_rows, err_rows, msgs)) => {
                            report.transferred_rows += ok_rows;
                            report.errors += err_rows;
                            for m in msgs {
                                on_event(TransferEvent::LogLine(m));
                            }
                        }
                        Err((err_rows, msg, unknown)) => {
                            report.errors += err_rows.max(1);
                            report.outcome_unknown = unknown;
                            report.fatal_error = Some(msg.clone());
                            on_event(TransferEvent::LogLine(format!(
                                "ERROR writing {target_name}: {msg}"
                            )));
                        }
                    }

                    if batch_tx_open && !report.outcome_unknown {
                        let cmd = if report.cancelled || report.fatal_error.is_some() {
                            "ROLLBACK"
                        } else {
                            "COMMIT"
                        };
                        let _ = sessions::run_on(dst_session.clone(), move |rel| {
                            async move { rel.execute(cmd).await }.boxed()
                        })
                        .await;
                    }

                    report.elapsed_ms = started.elapsed().as_millis() as u64;
                    on_event(TransferEvent::Progress {
                        objects_done: idx,
                        objects_total: report.objects_total,
                        current_object: obj.source_name.clone(),
                        processed_rows: report.processed_rows,
                        transferred_rows: report.transferred_rows,
                        errors: report.errors,
                        elapsed_ms: report.elapsed_ms,
                    });

                    if report.cancelled || report.fatal_error.is_some() {
                        break;
                    }
                    if (row_count as u64) < batch_rows {
                        break;
                    }
                    offset += row_count as u64;
                }

                if rs_tx_open && !report.outcome_unknown {
                    let cmd = if report.cancelled || report.fatal_error.is_some() {
                        "ROLLBACK"
                    } else {
                        "COMMIT"
                    };
                    let _ = sessions::run_on(dst_session.clone(), move |rel| {
                        async move { rel.execute(cmd).await }.boxed()
                    })
                    .await;
                }

                if report.cancelled || report.fatal_error.is_some() {
                    break 'filters;
                }
            }

            if table_tx_open && !report.outcome_unknown {
                let cmd = if report.cancelled || report.fatal_error.is_some() {
                    "ROLLBACK"
                } else {
                    "COMMIT"
                };
                let _ = sessions::run_on(dst_session.clone(), move |rel| {
                    async move { rel.execute(cmd).await }.boxed()
                })
                .await;
            }
        }

        if report.cancelled || report.fatal_error.is_some() {
            break;
        }
        report.objects_done = idx + 1;
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        on_event(TransferEvent::Progress {
            objects_done: report.objects_done,
            objects_total: report.objects_total,
            current_object: String::new(),
            processed_rows: report.processed_rows,
            transferred_rows: report.transferred_rows,
            errors: report.errors,
            elapsed_ms: report.elapsed_ms,
        });
    }

    // Step 4: Post-data foreign key constraints and triggers.
    if !report.cancelled && report.fatal_error.is_none() {
        for fk_sql in post_data_constraints {
            let res = sessions::run_on(dst_session.clone(), move |rel| {
                async move { rel.execute(&fk_sql).await }.boxed()
            })
            .await;
            if let Ok(Err(err)) = res {
                report.errors += 1;
                on_event(TransferEvent::LogLine(format!(
                    "ERROR adding foreign key: {err}"
                )));
                if single_tx
                    || err.is_session_lost()
                    || err.is_outcome_unknown()
                    || !adv.continue_on_error
                {
                    report.outcome_unknown = err.is_outcome_unknown();
                    report.fatal_error = Some(err.to_string());
                    break;
                }
            }
        }
    }

    if !report.cancelled && report.fatal_error.is_none() {
        for trig_sql in post_data_triggers {
            let res = sessions::run_on(dst_session.clone(), move |rel| {
                async move { rel.execute(&trig_sql).await }.boxed()
            })
            .await;
            if let Ok(Err(err)) = res {
                report.errors += 1;
                on_event(TransferEvent::LogLine(format!(
                    "ERROR creating trigger: {err}"
                )));
                if single_tx
                    || err.is_session_lost()
                    || err.is_outcome_unknown()
                    || !adv.continue_on_error
                {
                    report.outcome_unknown = err.is_outcome_unknown();
                    report.fatal_error = Some(err.to_string());
                    break;
                }
            }
        }
    }

    if single_tx_open && !report.outcome_unknown {
        let cmd = if report.cancelled || report.fatal_error.is_some() {
            "ROLLBACK"
        } else {
            "COMMIT"
        };
        if let Ok(Err(err)) = sessions::run_on(dst_session.clone(), move |rel| {
            async move { rel.execute(cmd).await }.boxed()
        })
        .await
        {
            report.outcome_unknown = err.is_outcome_unknown();
            if report.fatal_error.is_none() {
                report.fatal_error = Some(err.to_string());
            }
        }
    }

    restore_fk_checks(dst_session, fk_pair, report.outcome_unknown).await;
}

#[allow(clippy::too_many_arguments)]
async fn write_chunk_to_connection(
    dst_session: &SharedSession,
    dst_dialect: Arc<dyn Dialect>,
    dst_scope: &Scope,
    table: &str,
    col_names: &[String],
    key_cols: &[String],
    formatted_rows: &[Vec<String>],
    mode: RowInsertMode,
    complete_insert: bool,
    extended: bool,
    max_stmt_bytes: usize,
    use_savepoints: bool,
    sp_seq: &mut u64,
    continue_on_error: bool,
) -> Result<(u64, u64, Vec<String>), (u64, String, bool)> {
    let mut seq = *sp_seq;
    let built = build_transfer_write_sql(
        dst_dialect.as_ref(),
        dst_scope,
        table,
        col_names,
        key_cols,
        formatted_rows,
        mode,
        complete_insert,
        extended,
        max_stmt_bytes,
        None,
    );
    let table_owned = table.to_string();
    let scope_owned = dst_scope.clone();
    let cols_owned = col_names.to_vec();
    let keys_owned = key_cols.to_vec();
    let rows_owned = formatted_rows.to_vec();

    let res = sessions::run_on(dst_session.clone(), move |rel| {
        async move {
            let mut ok_rows = 0u64;
            let mut err_rows = 0u64;
            let mut logs = Vec::new();
            match built {
                Ok(batches) => {
                    for (sql, batch_count) in batches {
                        match exec_with_guard(
                            rel,
                            dst_dialect.as_ref(),
                            &sql,
                            use_savepoints,
                            &mut seq,
                        )
                        .await
                        {
                            SqlOutcome::Ok(affected) => {
                                if mode == RowInsertMode::Ignore {
                                    ok_rows += affected;
                                } else {
                                    ok_rows += batch_count as u64;
                                }
                            }
                            SqlOutcome::RowError(msg) => {
                                err_rows += batch_count as u64;
                                logs.push(format!("ERROR [{table_owned}]: {msg}"));
                                if !continue_on_error {
                                    return Ok(Err((err_rows, msg, false)));
                                }
                            }
                            SqlOutcome::Fatal(msg, unknown) => {
                                return Ok(Err((batch_count as u64, msg, unknown)));
                            }
                        }
                    }
                }
                Err(()) => {
                    let replace = mode == RowInsertMode::Replace;
                    for tuple in &rows_owned {
                        match exec_key_probe_row(
                            rel,
                            dst_dialect.as_ref(),
                            &scope_owned,
                            &table_owned,
                            &cols_owned,
                            &keys_owned,
                            tuple,
                            replace,
                            None,
                            use_savepoints,
                            &mut seq,
                        )
                        .await
                        {
                            SqlOutcome::Ok(n) => ok_rows += n.max(u64::from(replace)),
                            SqlOutcome::RowError(msg) => {
                                err_rows += 1;
                                logs.push(format!("ERROR [{table_owned}]: {msg}"));
                                if !continue_on_error {
                                    return Ok(Err((err_rows, msg, false)));
                                }
                            }
                            SqlOutcome::Fatal(msg, unknown) => {
                                return Ok(Err((1, msg, unknown)));
                            }
                        }
                    }
                }
            }
            Ok(Ok((ok_rows, err_rows, logs, seq)))
        }
        .boxed()
    })
    .await;

    match res {
        Ok(Ok(Ok((ok, err, logs, next_seq)))) => {
            *sp_seq = next_seq;
            Ok((ok, err, logs))
        }
        Ok(Ok(Err((err, msg, unknown)))) => Err((err, msg, unknown)),
        Ok(Err(db_err)) => Err((1, db_err.to_string(), db_err.is_outcome_unknown())),
        Err(join_err) => Err((1, join_err.to_string(), false)),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_file_transfer(
    src_session: &SharedSession,
    src_dialect: &dyn Dialect,
    src_scope: &Scope,
    path: &std::path::Path,
    encoding: TextEncoding,
    file_dialect: &dyn Dialect,
    target_scope: &Scope,
    adv: &TransferAdvancedOptions,
    objects: &[ResolvedTransferObject],
    metas: &HashMap<String, SourceMetaSnapshot>,
    cancel: &Arc<AtomicBool>,
    pause: &Arc<PauseController>,
    started: std::time::Instant,
    report: &mut TransferReport,
    on_event: &mut (dyn FnMut(TransferEvent) + Send),
) {
    let atomic = match AtomicFileWriter::create(path) {
        Ok(w) => w,
        Err(err) => {
            report.fatal_error = Some(err.to_string());
            return;
        }
    };
    let mut writer = SendSqlWriter {
        atomic,
        encoding,
        wrote_bom: false,
    };

    if let Err(err) = writer.write_str("-- naviduck Data Transfer SQL Script\n") {
        report.fatal_error = Some(err.to_string());
        return;
    }
    for pro in file_dialect.dump_prologue_sql(false) {
        let _ = writer.write_str(&format!("{pro};\n"));
    }
    if let Some(prep) = file_dialect.prepare_database_sql(&target_scope.database) {
        let _ = writer.write_str(&format!("{prep};\n"));
    }
    if adv.use_transaction {
        let _ = writer.write_str(&format!("{};\n", file_dialect.begin_transaction()));
    }

    let mut post_data_constraints: Vec<String> = Vec::new();
    let mut post_data_triggers: Vec<String> = Vec::new();

    if adv.drop_before_create {
        for obj in objects.iter().rev() {
            let target_name = convert_target_name(
                &obj.source_name,
                adv,
                obj.mode.target_name_overridden,
                &obj.mode.target_name,
            );
            let drop_kind = if obj.kind == ObjectKind::View && !obj.mode.transfer_as_table {
                ObjectKind::View
            } else {
                ObjectKind::Table
            };
            if let Some(drop_sql) =
                file_dialect.drop_if_exists_sql(target_scope, drop_kind, &target_name)
                && let Err(err) = writer.write_str(&format!("{drop_sql};\n"))
            {
                report.fatal_error = Some(err.to_string());
                return;
            }
        }
    }

    for (idx, obj) in objects.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        if let Err(TransferError::Cancelled) = pause.wait_if_paused(cancel).await {
            report.cancelled = true;
            break;
        }

        let target_name = convert_target_name(
            &obj.source_name,
            adv,
            obj.mode.target_name_overridden,
            &obj.mode.target_name,
        );
        let Some(meta) = metas.get(&obj.source_name) else {
            continue;
        };
        let src_col_names: Vec<String> = meta.columns.iter().map(|c| c.name.clone()).collect();
        let src_col_types: Vec<String> = meta.columns.iter().map(|c| c.type_name.clone()).collect();
        let active_fields =
            resolve_active_field_map(&src_col_names, &src_col_types, &obj.mode, adv.ignore_lob);

        if adv.create_tables {
            let prep = if obj.kind == ObjectKind::View {
                build_view_transfer_ddl(
                    src_dialect,
                    file_dialect,
                    target_scope,
                    &target_name,
                    &meta.columns,
                    meta.raw_ddl.as_deref(),
                    obj.mode.transfer_as_table,
                    adv,
                )
            } else {
                build_table_transfer_ddl(
                    src_dialect,
                    file_dialect,
                    target_scope,
                    &obj.source_name,
                    &target_name,
                    &meta.columns,
                    &active_fields,
                    meta.design.as_ref(),
                    meta.raw_ddl.as_deref(),
                    !meta.fk_parents.is_empty(),
                    adv,
                )
            };
            for w in prep.warnings {
                report.warnings.push(w.clone());
                on_event(TransferEvent::Warning(w));
            }
            for ddl in prep.pre_data {
                let block = format_ddl_block(&ddl, obj.kind, file_dialect);
                if let Err(err) = writer.write_str(&block) {
                    report.fatal_error = Some(err.to_string());
                    return;
                }
            }
            post_data_constraints.extend(prep.post_data_constraints);
            post_data_triggers.extend(prep.post_data);
        }

        let transfers_rows =
            adv.create_records && (obj.kind == ObjectKind::Table || obj.mode.transfer_as_table);
        if transfers_rows && !active_fields.is_empty() {
            let target_col_names: Vec<String> = active_fields
                .iter()
                .map(|f| f.target_name.clone())
                .collect();
            let key_cols: Vec<String> = active_fields
                .iter()
                .filter(|f| {
                    meta.columns
                        .iter()
                        .any(|c| c.name.eq_ignore_ascii_case(&f.source_name) && c.primary_key)
                })
                .map(|f| f.target_name.clone())
                .collect();
            let src_proj: Vec<String> = active_fields
                .iter()
                .map(|f| f.source_name.clone())
                .collect();
            let order_by_cols: Vec<String> = {
                let mut pk: Vec<String> = meta
                    .columns
                    .iter()
                    .filter(|c| c.primary_key)
                    .map(|c| c.name.clone())
                    .collect();
                if pk.is_empty()
                    && let Some(first) = src_proj.first()
                {
                    pk.push(first.clone());
                }
                pk
            };
            let (filters, batch_rows) = match &obj.mode.range {
                RecordRangeMode::CustomRecordsets { filters, .. }
                    if obj.mode.is_advanced && !filters.is_empty() =>
                {
                    (filters.iter().map(|f| Some(f.clone())).collect(), 1_000u64)
                }
                RecordRangeMode::BatchRows { rows } if obj.mode.is_advanced => {
                    (vec![None], (*rows).max(1))
                }
                _ => (vec![None], 1_000u64),
            };
            let insert_mode = if adv.use_ignore_insert {
                RowInsertMode::Ignore
            } else if adv.use_replace_insert {
                RowInsertMode::Replace
            } else {
                RowInsertMode::Normal
            };
            let max_stmt_bytes = adv.max_statement_kb.max(16) * 1024;
            let use_extended =
                adv.use_extended_insert && file_dialect.features().supports_extended_insert;

            for filter_opt in filters {
                let mut offset = 0u64;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        report.cancelled = true;
                        break;
                    }
                    if let Err(TransferError::Cancelled) = pause.wait_if_paused(cancel).await {
                        report.cancelled = true;
                        break;
                    }
                    let select_sql = build_select_page_sql(
                        src_dialect,
                        src_scope,
                        &obj.source_name,
                        &src_proj,
                        filter_opt.as_deref(),
                        &order_by_cols,
                        Some(batch_rows),
                        offset,
                    );
                    let page = match sessions::run_on(src_session.clone(), move |rel| {
                        async move { rel.read_export_query(&select_sql).await }.boxed()
                    })
                    .await
                    {
                        Ok(Ok(p)) => p,
                        Ok(Err(err)) => {
                            report.fatal_error = Some(err.to_string());
                            return;
                        }
                        Err(join_err) => {
                            report.fatal_error = Some(join_err.to_string());
                            return;
                        }
                    };
                    let row_count = page.rows.len();
                    if row_count == 0 {
                        break;
                    }
                    report.processed_rows += row_count as u64;

                    let mut formatted_rows = Vec::with_capacity(row_count);
                    for row in &page.rows {
                        let mut tuple = Vec::with_capacity(active_fields.len());
                        for (ci, _) in active_fields.iter().enumerate() {
                            let val = row.get(ci).unwrap_or(&ExportValue::Null);
                            match format_dump_value(val, file_dialect) {
                                Ok(lit) => tuple.push(lit),
                                Err(err) => {
                                    report.fatal_error = Some(err.to_string());
                                    return;
                                }
                            }
                        }
                        formatted_rows.push(tuple);
                    }

                    let built = build_transfer_write_sql(
                        file_dialect,
                        target_scope,
                        &target_name,
                        &target_col_names,
                        &key_cols,
                        &formatted_rows,
                        insert_mode,
                        adv.use_complete_insert,
                        use_extended,
                        max_stmt_bytes,
                        None,
                    )
                    .unwrap_or_else(|()| {
                        // In SQL file mode without native ignore/replace, fall back to standard INSERT.
                        build_transfer_write_sql(
                            file_dialect,
                            target_scope,
                            &target_name,
                            &target_col_names,
                            &key_cols,
                            &formatted_rows,
                            RowInsertMode::Normal,
                            adv.use_complete_insert,
                            use_extended,
                            max_stmt_bytes,
                            None,
                        )
                        .unwrap_or_default()
                    });

                    for (sql, count) in built {
                        if let Err(err) = writer.write_str(&format!("{sql};\n")) {
                            report.fatal_error = Some(err.to_string());
                            return;
                        }
                        report.transferred_rows += count as u64;
                    }

                    report.elapsed_ms = started.elapsed().as_millis() as u64;
                    on_event(TransferEvent::Progress {
                        objects_done: idx,
                        objects_total: report.objects_total,
                        current_object: obj.source_name.clone(),
                        processed_rows: report.processed_rows,
                        transferred_rows: report.transferred_rows,
                        errors: report.errors,
                        elapsed_ms: report.elapsed_ms,
                    });

                    if (row_count as u64) < batch_rows {
                        break;
                    }
                    offset += row_count as u64;
                }
                if report.cancelled || report.fatal_error.is_some() {
                    break;
                }
            }
        }

        if report.cancelled || report.fatal_error.is_some() {
            break;
        }
        report.objects_done = idx + 1;
    }

    if !report.cancelled && report.fatal_error.is_none() {
        for fk_sql in post_data_constraints {
            let block = format_ddl_block(&fk_sql, ObjectKind::Table, file_dialect);
            if let Err(err) = writer.write_str(&block) {
                report.fatal_error = Some(err.to_string());
                return;
            }
        }
        for trig_sql in post_data_triggers {
            let block = format_ddl_block(&trig_sql, ObjectKind::Trigger, file_dialect);
            if let Err(err) = writer.write_str(&block) {
                report.fatal_error = Some(err.to_string());
                return;
            }
        }
        if adv.use_transaction {
            let _ = writer.write_str("COMMIT;\n");
        }
        if let Err(err) = writer.atomic.commit() {
            report.fatal_error = Some(err.to_string());
            return;
        }
        report.output_path = Some(path.to_path_buf());
    }
}

struct SendSqlWriter {
    atomic: AtomicFileWriter,
    encoding: TextEncoding,
    wrote_bom: bool,
}

impl SendSqlWriter {
    fn write_str(&mut self, text: &str) -> Result<(), TransferError> {
        let mut enc = EncodedWriter::new(self.encoding, &mut self.atomic, false);
        if self.wrote_bom {
            enc = enc.without_bom();
        }
        enc.write_str(text)?;
        let _ = enc.finish()?;
        self.wrote_bom = true;
        Ok(())
    }
}

async fn restore_fk_checks(
    dst_session: &SharedSession,
    fk_pair: Option<(&'static str, &'static str)>,
    outcome_unknown: bool,
) {
    if !outcome_unknown && let Some((_, enable_fk)) = fk_pair {
        let _ = sessions::run_on(dst_session.clone(), move |rel| {
            async move { rel.execute(enable_fk).await }.boxed()
        })
        .await;
    }
}

async fn cleanup_sessions(
    src_session: &SharedSession,
    src_dialect: &dyn Dialect,
    unlock_source: bool,
    dst_session: Option<&SharedSession>,
    admin_session: Option<&SharedSession>,
    unlock_target: bool,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
) {
    *cancel_slot.lock().expect("cancel mutex") = None;
    if unlock_source && let Some(unlock_sql) = src_dialect.unlock_tables_sql() {
        let _ = sessions::run_on(src_session.clone(), move |rel| {
            async move { rel.execute(unlock_sql).await }.boxed()
        })
        .await;
    }
    if let Some(dst) = dst_session {
        if unlock_target {
            let _ = sessions::run_on(dst.clone(), |rel| {
                async move {
                    if let Some(unlock_sql) = rel.dialect().unlock_tables_sql() {
                        let _ = rel.execute(unlock_sql).await;
                    }
                    Ok(())
                }
                .boxed()
            })
            .await;
        }
        if let Some(raw) = dst.lock().await.take() {
            let _ = raw.close().await;
        }
    }
    if let Some(adm) = admin_session
        && let Some(raw) = adm.lock().await.take()
    {
        let _ = raw.close().await;
    }
    if let Some(raw) = src_session.lock().await.take() {
        let _ = raw.close().await;
    }
}

/// Helper keeping `ExportColumn` imported cleanly for callers that inspect resolved columns.
pub fn _assert_export_column(_: &ExportColumn) {}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_db::{ConnectParams, connect};
    use naviduck_model::transfer::FieldMapItem;
    use naviduck_sqlite::{SqliteDialect, SqliteDriver};

    #[test]
    fn self_destruction_guard_detects_same_scope_collisions() {
        let s1 = Scope::new("c1", "app", Some("public".into()));
        let s2 = Scope::new("c1", "app", Some("other".into()));
        let mut adv = TransferAdvancedOptions::default();
        let objs = vec![ResolvedTransferObject {
            kind: ObjectKind::Table,
            source_name: "orders".into(),
            mode: ObjectTransferMode::default(),
        }];
        assert!(find_self_destruction_collisions(&s1, &s1, &adv, &objs).is_empty());

        adv.drop_before_create = true;
        assert_eq!(
            find_self_destruction_collisions(&s1, &s1, &adv, &objs),
            vec!["orders"]
        );
        assert!(find_self_destruction_collisions(&s1, &s2, &adv, &objs).is_empty());

        let renamed = vec![ResolvedTransferObject {
            kind: ObjectKind::Table,
            source_name: "orders".into(),
            mode: ObjectTransferMode {
                is_advanced: true,
                target_name: "orders_bak".into(),
                target_name_overridden: true,
                ..ObjectTransferMode::default()
            },
        }];
        assert!(find_self_destruction_collisions(&s1, &s1, &adv, &renamed).is_empty());
    }

    #[test]
    fn sqlite_connection_and_sql_file_transfer_preserve_blobs_and_filtered_fields() {
        naviduck_db::runtime::runtime().block_on(async {
            let dir = std::env::temp_dir().join(format!("naviduck-xfer-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let src_path = dir.join("src.db");
            let dst_path = dir.join("dst.db");
            std::fs::write(&src_path, b"").unwrap();
            std::fs::write(&dst_path, b"").unwrap();
            let sql_path = dir.join("out.sql");

            let drv = Arc::new(SqliteDriver::default());
            let src_sess = connect(
                drv.clone(),
                ConnectParams {
                    file: Some(src_path.clone()),
                    ..ConnectParams::default()
                },
            )
            .await
            .unwrap();
            let src_shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(src_sess)));
            sessions::run_on(src_shared.clone(), |rel| {
                async move {
                    rel.execute(
                        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, raw BLOB, secret TEXT);
                         INSERT INTO users VALUES (1, 'Alice', X'00FF', 's1');
                         INSERT INTO users VALUES (2, 'Bob', X'CAFE', 's2');",
                    )
                    .await
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();

            let dst_sess = connect(
                drv.clone(),
                ConnectParams {
                    file: Some(dst_path.clone()),
                    ..ConnectParams::default()
                },
            )
            .await
            .unwrap();
            let dst_shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(dst_sess)));

            let objs = vec![ResolvedTransferObject {
                kind: ObjectKind::Table,
                source_name: "users".into(),
                mode: ObjectTransferMode {
                    is_advanced: true,
                    target_name: "users_copy".into(),
                    target_name_overridden: true,
                    custom_fields: Some(vec![
                        FieldMapItem {
                            source_name: "id".into(),
                            target_name: "id".into(),
                            type_name: "INTEGER".into(),
                            included: true,
                        },
                        FieldMapItem {
                            source_name: "name".into(),
                            target_name: "display_name".into(),
                            type_name: "TEXT".into(),
                            included: true,
                        },
                        FieldMapItem {
                            source_name: "raw".into(),
                            target_name: "raw".into(),
                            type_name: "BLOB".into(),
                            included: true,
                        },
                    ]),
                    range: RecordRangeMode::CustomRecordsets {
                        filters: vec!["id = 2".into()],
                        use_transaction_per_recordset: true,
                    },
                    transfer_as_table: false,
                },
            }];

            let report = run_data_transfer(
                TransferJobConfig {
                    source_session: src_shared,
                    source_dialect: Arc::new(SqliteDialect),
                    source_scope: Scope::new("c1", "main", None),
                    target: TransferTarget::Connection {
                        session: dst_shared,
                        dialect: Arc::new(SqliteDialect),
                        scope: Scope::new("c2", "main", None),
                        admin_session: None,
                    },
                    advanced: TransferAdvancedOptions::default(),
                    selection: SelectionSpec::Explicit {
                        selected: ["users".to_string()].into_iter().collect(),
                    },
                    object_modes: HashMap::new(),
                    resolved_objects: objs.clone(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                PauseController::new(),
                |_| {},
            )
            .await;

            assert!(report.fatal_error.is_none(), "{:?}", report.fatal_error);
            assert_eq!(report.objects_done, 1);
            assert_eq!(report.processed_rows, 1);
            assert_eq!(report.transferred_rows, 1);

            let check_sess = connect(
                drv.clone(),
                ConnectParams {
                    file: Some(dst_path.clone()),
                    ..ConnectParams::default()
                },
            )
            .await
            .unwrap();
            let check_shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(check_sess)));
            let page = sessions::run_on(check_shared.clone(), |rel| {
                async move {
                    rel.read_export_query("SELECT id, display_name, raw FROM users_copy")
                        .await
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();
            let row = &page.rows[0];
            assert_eq!(row[0], ExportValue::Int(2));
            assert_eq!(row[1], ExportValue::Text("Bob".into()));
            assert_eq!(row[2], ExportValue::Bytes(vec![0xCA, 0xFE]));
            if let Some(raw) = check_shared.lock().await.take() {
                let _ = raw.close().await;
            }

            // File target test
            let src_sess2 = connect(
                drv,
                ConnectParams {
                    file: Some(src_path),
                    ..ConnectParams::default()
                },
            )
            .await
            .unwrap();
            let file_report = run_data_transfer(
                TransferJobConfig {
                    source_session: Arc::new(tokio::sync::Mutex::new(Some(src_sess2))),
                    source_dialect: Arc::new(SqliteDialect),
                    source_scope: Scope::new("c1", "main", None),
                    target: TransferTarget::SqlFile {
                        path: sql_path.clone(),
                        encoding: TextEncoding::Utf8,
                        dialect: Arc::new(SqliteDialect),
                        target_scope: Scope::new("c2", "main", None),
                    },
                    advanced: TransferAdvancedOptions::default(),
                    selection: SelectionSpec::Explicit {
                        selected: ["users".to_string()].into_iter().collect(),
                    },
                    object_modes: HashMap::new(),
                    resolved_objects: objs,
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                PauseController::new(),
                |_| {},
            )
            .await;
            assert!(file_report.fatal_error.is_none());
            assert_eq!(file_report.output_path.as_ref(), Some(&sql_path));
            let sql_text = std::fs::read_to_string(&sql_path).unwrap();
            assert!(sql_text.contains("users_copy"));
            assert!(sql_text.contains("X'CAFE'"));

            let _ = std::fs::remove_dir_all(&dir);
        });
    }
}
