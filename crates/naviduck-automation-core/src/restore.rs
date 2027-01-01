//! Built-in `.ndbak` v1 restore engine (`F-AUTO-002`, `90-backup-automation.md` §3.4).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, Relational};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::splitter::ScriptSplitter;
use naviduck_transfer_core::dump::dump_table_target;

use crate::ndbak::{BackupPhase, BackupSqlSection, NdbakArchiveReader};

/// All 17 restore options matching `RestoreAdvancedModule` (`90-backup-automation.md` §3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreOptions {
    pub continue_on_error: bool,
    pub create_tables: bool,
    pub overwrite_tables: bool,
    pub create_indexes: bool,
    pub overwrite_indexes: bool,
    pub create_triggers: bool,
    pub overwrite_triggers: bool,
    pub create_records: bool,
    pub lock_tables_for_write: bool,
    pub use_transaction: bool,
    pub empty_table: bool,
    pub extended_insert: bool,
    pub overwrite_views: bool,
    pub overwrite_functions: bool,
    pub overwrite_events: bool,
    pub overwrite_sequences: bool,
    pub overwrite_types: bool,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            continue_on_error: false,
            create_tables: true,
            overwrite_tables: true,
            create_indexes: true,
            overwrite_indexes: false,
            create_triggers: true,
            overwrite_triggers: false,
            create_records: true,
            lock_tables_for_write: false,
            use_transaction: true,
            empty_table: false,
            extended_insert: true,
            overwrite_views: true,
            overwrite_functions: true,
            overwrite_events: true,
            overwrite_sequences: true,
            overwrite_types: true,
        }
    }
}

impl RestoreOptions {
    /// Returns true when running restore with these options will drop or clear existing data/objects.
    pub fn has_destructive_overwrite(&self) -> bool {
        (self.create_tables && self.overwrite_tables) || self.empty_table
    }
}

#[derive(Clone, Debug)]
pub struct RestoreConfig {
    pub archive_path: PathBuf,
    pub password: Option<String>,
    pub target_scope: Scope,
    /// When `None`, restores every object in the backup manifest.
    pub selected_objects: Option<HashSet<(ObjectKind, String)>>,
    pub options: RestoreOptions,
}

#[derive(Clone, Debug)]
pub enum RestoreEvent {
    Progress {
        objects_done: usize,
        objects_total: usize,
        statements_executed: u64,
        errors: u64,
        current_object: String,
    },
    StatementError {
        object: String,
        code: Option<String>,
        message: String,
    },
    LogLine(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    pub objects_restored: usize,
    pub statements_executed: u64,
    pub error_count: u64,
    pub cancelled: bool,
    pub outcome_unknown: bool,
    pub session_lost: bool,
    pub fatal_error: Option<String>,
}

/// Runs a `.ndbak` restore on a dedicated [`SharedSession`].
pub async fn run_restore<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    config: RestoreConfig,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> RestoreReport
where
    F: FnMut(RestoreEvent) + Send + 'static,
{
    if config.options.use_transaction && config.options.lock_tables_for_write {
        return RestoreReport {
            fatal_error: Some(
                "use_transaction and lock_tables_for_write cannot both be enabled".into(),
            ),
            ..Default::default()
        };
    }

    let reader = match NdbakArchiveReader::open(&config.archive_path, config.password.as_deref()) {
        Ok(r) => r,
        Err(err) => {
            return RestoreReport {
                fatal_error: Some(err.to_string()),
                ..Default::default()
            };
        }
    };

    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
    }

    let res = sessions::run_on(session, move |rel| {
        async move {
            let r = restore_on_relational(
                rel,
                dialect.as_ref(),
                &reader,
                &config,
                &cancel,
                &mut on_event,
            )
            .await;
            Ok(r)
        }
        .boxed()
    })
    .await;

    match res {
        Ok(Ok(report)) => report,
        Ok(Err(err)) => RestoreReport {
            fatal_error: Some(err.to_string()),
            session_lost: err.is_session_lost(),
            outcome_unknown: err.is_outcome_unknown(),
            ..Default::default()
        },
        Err(join_err) => RestoreReport {
            fatal_error: Some(format!("restore task failed: {join_err}")),
            ..Default::default()
        },
    }
}

async fn restore_on_relational(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    reader: &NdbakArchiveReader,
    config: &RestoreConfig,
    cancel: &AtomicBool,
    on_event: &mut (dyn FnMut(RestoreEvent) + Send),
) -> RestoreReport {
    let mut report = RestoreReport::default();
    let manifest = match reader.read_manifest() {
        Ok(m) => m,
        Err(err) => {
            report.fatal_error = Some(err.to_string());
            return report;
        }
    };
    let selected: HashSet<(ObjectKind, String)> = match &config.selected_objects {
        Some(sel) => sel.clone(),
        None => manifest.iter().map(|e| (e.kind, e.name.clone())).collect(),
    };
    let mut sections: Vec<BackupSqlSection> = Vec::new();
    if let Err(err) = reader.for_each_section(|sec| {
        if selected.contains(&(sec.kind, sec.name.clone())) {
            sections.push(sec);
        }
        Ok(())
    }) {
        report.fatal_error = Some(err.to_string());
        return report;
    }

    let scope = &config.target_scope;
    let opts = &config.options;

    if let Err(err) = sessions::prepare_database(rel, dialect, &scope.database).await {
        report.fatal_error = Some(err.to_string());
        return report;
    }

    if let Some(schema) = scope.schema.as_deref().filter(|s| !s.is_empty())
        && let Some(sql) = dialect.set_search_path_sql(schema)
        && let Err(err) = rel.execute(&sql).await
    {
        report.fatal_error = Some(err.to_string());
        return report;
    }

    for stmt in dialect.dump_prologue_sql(true) {
        if let Err(err) = rel.execute(&stmt).await {
            on_event(RestoreEvent::LogLine(format!(
                "Warning running prologue `{stmt}`: {err}"
            )));
        }
    }

    let mut in_tx = false;
    if opts.use_transaction && !opts.lock_tables_for_write {
        match rel.execute(dialect.begin_transaction()).await {
            Ok(_) => {
                in_tx = true;
                on_event(RestoreEvent::LogLine(format!(
                    "Started restore transaction ({}).",
                    dialect.begin_transaction()
                )));
            }
            Err(err) => {
                report.fatal_error = Some(format!("failed to begin transaction: {err}"));
                return report;
            }
        }
    }

    let mut write_locked = false;
    if opts.lock_tables_for_write && dialect.features().supports_lock_tables && !opts.create_tables
    {
        let mut table_names: Vec<String> = selected
            .iter()
            .filter(|(k, _)| *k == ObjectKind::Table)
            .map(|(_, n)| dump_table_target(scope, n, dialect))
            .collect();
        table_names.sort();
        let pairs: Vec<(&str, bool)> = table_names.iter().map(|s| (s.as_str(), true)).collect();
        if let Some(lock_sql) = dialect.lock_tables_sql(&pairs) {
            if let Err(err) = rel.execute(&lock_sql).await {
                report.fatal_error = Some(format!("failed to lock tables for write: {err}"));
                return report;
            }
            write_locked = true;
        }
    }

    let total_objects = selected.len().max(1);
    let mut restored_objects: HashSet<(ObjectKind, String)> = HashSet::new();
    let mut emptied_tables: HashSet<String> = HashSet::new();
    let mut dropped_before: HashSet<(ObjectKind, String)> = HashSet::new();

    for section in sections {
        if cancel.load(Ordering::Acquire) {
            report.cancelled = true;
            break;
        }

        if !should_apply_section(&section, opts) {
            continue;
        }

        let needs_drop = section.phase == BackupPhase::Ddl
            && dropped_before.insert((section.kind, section.name.clone()))
            && should_drop_before(section.kind, opts);
        if needs_drop
            && let Some(drop_sql) = dialect.drop_if_exists_sql(scope, section.kind, &section.name)
            && let Err(err) = execute_checked(
                rel,
                dialect,
                &drop_sql,
                opts.continue_on_error,
                in_tx,
                &section.name,
                &mut report,
                on_event,
            )
            .await
        {
            if err.is_outcome_unknown() {
                report.outcome_unknown = true;
            }
            if err.is_session_lost() {
                report.session_lost = true;
            }
            report.fatal_error = Some(err.to_string());
            break;
        }

        if section.phase == BackupPhase::Data
            && !opts.create_tables
            && opts.empty_table
            && emptied_tables.insert(section.name.clone())
        {
            let empty_sql = dialect.empty_table_sql(scope, &section.name);
            if let Err(err) = execute_checked(
                rel,
                dialect,
                &empty_sql,
                opts.continue_on_error,
                in_tx,
                &section.name,
                &mut report,
                on_event,
            )
            .await
            {
                if err.is_outcome_unknown() {
                    report.outcome_unknown = true;
                }
                if err.is_session_lost() {
                    report.session_lost = true;
                }
                report.fatal_error = Some(err.to_string());
                break;
            }
        }

        for raw_block in &section.sql_statements {
            if cancel.load(Ordering::Acquire) {
                report.cancelled = true;
                break;
            }
            let stmts =
                split_restore_statements(raw_block, section.phase, dialect, opts.extended_insert);
            for stmt in stmts {
                if cancel.load(Ordering::Acquire) {
                    report.cancelled = true;
                    break;
                }
                if let Err(err) = execute_checked(
                    rel,
                    dialect,
                    &stmt,
                    opts.continue_on_error,
                    in_tx,
                    &section.name,
                    &mut report,
                    on_event,
                )
                .await
                {
                    if err.is_outcome_unknown() {
                        report.outcome_unknown = true;
                    }
                    if err.is_session_lost() {
                        report.session_lost = true;
                    }
                    report.fatal_error = Some(err.to_string());
                    break;
                }
            }
            if report.cancelled || report.fatal_error.is_some() {
                break;
            }
        }
        if report.cancelled || report.fatal_error.is_some() {
            break;
        }
        restored_objects.insert((section.kind, section.name.clone()));
        report.objects_restored = restored_objects.len();
        on_event(RestoreEvent::Progress {
            objects_done: report.objects_restored.min(total_objects),
            objects_total: total_objects,
            statements_executed: report.statements_executed,
            errors: report.error_count,
            current_object: section.name,
        });
    }

    if in_tx && !report.session_lost {
        if report.cancelled || report.fatal_error.is_some() {
            let _ = rel.execute("ROLLBACK").await;
            on_event(RestoreEvent::LogLine(
                "Rolled back restore transaction.".into(),
            ));
        } else if let Err(err) = rel.execute("COMMIT").await {
            report.fatal_error = Some(format!("commit failed: {err}"));
        } else {
            on_event(RestoreEvent::LogLine(
                "Committed restore transaction.".into(),
            ));
        }
    }

    if write_locked
        && !report.session_lost
        && let Some(unlock_sql) = dialect.unlock_tables_sql()
    {
        let _ = rel.execute(unlock_sql).await;
    }

    if !report.session_lost {
        for stmt in dialect.dump_epilogue_sql(true) {
            let _ = rel.execute(&stmt).await;
        }
    }

    if report.fatal_error.is_none() && !report.cancelled {
        on_event(RestoreEvent::LogLine(format!(
            "Restore completed: {} objects, {} statements, {} errors.",
            report.objects_restored, report.statements_executed, report.error_count
        )));
    }

    report
}

fn should_apply_section(section: &BackupSqlSection, opts: &RestoreOptions) -> bool {
    match (section.kind, section.phase) {
        (ObjectKind::Table, BackupPhase::Ddl | BackupPhase::AfterData) => opts.create_tables,
        (ObjectKind::Table, BackupPhase::Data) => opts.create_records,
        (ObjectKind::Index, _) => opts.create_indexes,
        (ObjectKind::Trigger, _) => opts.create_triggers,
        _ => true,
    }
}

fn should_drop_before(kind: ObjectKind, opts: &RestoreOptions) -> bool {
    match kind {
        ObjectKind::Table => opts.create_tables && opts.overwrite_tables,
        ObjectKind::Index => opts.create_indexes && opts.overwrite_indexes,
        ObjectKind::Trigger => opts.create_triggers && opts.overwrite_triggers,
        ObjectKind::View | ObjectKind::MaterializedView => opts.overwrite_views,
        ObjectKind::Function => opts.overwrite_functions,
        ObjectKind::Event => opts.overwrite_events,
        ObjectKind::Sequence => opts.overwrite_sequences,
        ObjectKind::Type | ObjectKind::Domain => opts.overwrite_types,
        _ => false,
    }
}

fn split_restore_statements(
    raw_block: &str,
    phase: BackupPhase,
    dialect: &dyn Dialect,
    extended_insert: bool,
) -> Vec<String> {
    let mut splitter = ScriptSplitter::new(dialect.lex());
    let mut stmts: Vec<String> = splitter
        .push_chunk(raw_block)
        .into_iter()
        .chain(splitter.finish())
        .map(|s| s.text.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if phase == BackupPhase::Data && !extended_insert {
        let mut expanded = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            if let Some(split) = split_multi_row_insert(&stmt, dialect.lex()) {
                expanded.extend(split);
            } else {
                expanded.push(stmt);
            }
        }
        stmts = expanded;
    }
    stmts
}

/// Splits an extended `INSERT INTO ... VALUES (...), (...)` statement into one statement per
/// value tuple when `RestoreOptions::extended_insert == false`, using `naviduck_sql::span::spans`.
fn split_multi_row_insert(sql: &str, lex: naviduck_sql::span::Lex) -> Option<Vec<String>> {
    use naviduck_sql::span::{SpanKind, spans};

    let all_spans = spans(sql, lex);
    let values_idx = all_spans.iter().position(|sp| {
        sp.kind == SpanKind::Word && sp.depth == 0 && sp.text(sql).eq_ignore_ascii_case("VALUES")
    })?;
    let prefix_end = all_spans[values_idx].range.end;
    let prefix = sql[..prefix_end].trim_end();
    let tail = sql[prefix_end..].trim().trim_end_matches(';').trim();
    if tail.is_empty() {
        return None;
    }

    let tail_spans = spans(tail, lex);
    let mut tuples = Vec::new();
    let mut start = 0usize;
    for sp in &tail_spans {
        if sp.kind == SpanKind::Other && sp.depth == 0 && sp.text(tail) == "," {
            let part = tail[start..sp.range.start].trim();
            if !part.is_empty() {
                tuples.push(format!("{prefix} {part}"));
            }
            start = sp.range.end;
        }
    }
    let last = tail[start..].trim();
    if !last.is_empty() {
        tuples.push(format!("{prefix} {last}"));
    }
    (tuples.len() > 1).then_some(tuples)
}

#[allow(clippy::too_many_arguments)]
async fn execute_checked(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    sql: &str,
    continue_on_error: bool,
    in_tx: bool,
    object_name: &str,
    report: &mut RestoreReport,
    on_event: &mut (dyn FnMut(RestoreEvent) + Send),
) -> Result<(), naviduck_db::DbError> {
    let use_savepoint = in_tx && continue_on_error && dialect.features().errors_abort_transaction;
    if use_savepoint {
        rel.execute("SAVEPOINT nd_restore_stmt").await?;
    }
    match rel.execute(sql).await {
        Ok(_) => {
            if use_savepoint {
                let _ = rel.execute("RELEASE SAVEPOINT nd_restore_stmt").await;
            }
            report.statements_executed += 1;
            Ok(())
        }
        Err(err) => {
            if err.is_outcome_unknown() || err.is_session_lost() {
                on_event(RestoreEvent::StatementError {
                    object: object_name.to_string(),
                    code: err.code.clone(),
                    message: err.message.clone(),
                });
                report.error_count += 1;
                return Err(err);
            }
            if use_savepoint {
                let _ = rel.execute("ROLLBACK TO SAVEPOINT nd_restore_stmt").await;
                let _ = rel.execute("RELEASE SAVEPOINT nd_restore_stmt").await;
            }
            report.error_count += 1;
            on_event(RestoreEvent::StatementError {
                object: object_name.to_string(),
                code: err.code.clone(),
                message: err.message.clone(),
            });
            on_event(RestoreEvent::LogLine(format!(
                "Error restoring `{object_name}`: {err}"
            )));
            if continue_on_error { Ok(()) } else { Err(err) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::{BackupConfig, run_backup};
    use crate::extract_sql::{ExtractSqlConfig, extract_sql_file};
    use naviduck_db::{ConnectParams, Driver, Secrets};
    use naviduck_model::connection::Connection;
    use naviduck_sqlite::SqliteDriver;

    #[test]
    fn backup_restore_partial_and_extract_sql_round_trip_sqlite() {
        naviduck_db::runtime::runtime().block_on(async {
            let dir = std::env::temp_dir().join(format!(
                "naviduck-auto-core-rt-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let src_db = dir.join("src.db");
            let dst_db = dir.join("dst.db");
            let ndbak = dir.join("backup.ndbak");
            let sql_path = dir.join("extracted.sql");
            std::fs::File::create(&src_db).unwrap();
            std::fs::File::create(&dst_db).unwrap();

            let open = |db_path: &std::path::Path| {
                let mut conn = Connection::new("sqlite");
                conn.name = "test".into();
                conn.general.file = Some(db_path.to_string_lossy().into());
                conn.general.database = Some("main".into());
                let driver = SqliteDriver::default();
                let dialect = driver.info().dialect.clone().unwrap();
                let params = ConnectParams::from_connection(&conn, Secrets::default(), driver.info());
                (driver, dialect, params)
            };

            let (drv1, dialect1, p1) = open(&src_db);
            let s1 = Arc::new(tokio::sync::Mutex::new(Some(drv1.connect(p1).await.unwrap())));
            let scope1 = Scope::new("c1", "main", None);
            sessions::run_on(s1.clone(), |rel| {
                async move {
                    rel.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, bio BLOB)")
                        .await?;
                    rel.execute("CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users(id), note TEXT)")
                        .await?;
                    rel.execute("CREATE VIEW v_users AS SELECT id, name FROM users")
                        .await?;
                    rel.execute("INSERT INTO users VALUES (1, '张伟', X'DEADBEEF')")
                        .await?;
                    rel.execute("INSERT INTO users VALUES (2, 'Alice', X'CAFE')")
                        .await?;
                    rel.execute("INSERT INTO orders VALUES (10, 1, 'hello')")
                        .await?;
                    Ok(())
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();

            let mut bcfg = BackupConfig::new(scope1.clone(), ndbak.clone());
            bcfg.driver = "sqlite".into();
            bcfg.comment = "sqlite backup".into();
            bcfg.compress = true;
            bcfg.password = Some("pass123".into());
            let breport = run_backup(
                s1,
                dialect1.clone(),
                bcfg,
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert_eq!(breport.fatal_error, None);
            assert!(!breport.cancelled);
            assert_eq!(breport.tables_backed_up, 2);
            assert_eq!(breport.rows_written, 3);

            // Partial restore of only `users` into fresh dst_db with extended_insert = false
            let (drv2, dialect2, p2) = open(&dst_db);
            let s2 = Arc::new(tokio::sync::Mutex::new(Some(drv2.connect(p2).await.unwrap())));
            let mut only_users = HashSet::new();
            only_users.insert((ObjectKind::Table, "users".into()));
            let rcfg = RestoreConfig {
                archive_path: ndbak.clone(),
                password: Some("pass123".into()),
                target_scope: Scope::new("c2", "main", None),
                selected_objects: Some(only_users.clone()),
                options: RestoreOptions {
                    extended_insert: false,
                    ..RestoreOptions::default()
                },
            };
            let rreport = run_restore(
                s2.clone(),
                dialect2,
                rcfg,
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert_eq!(rreport.fatal_error, None);
            assert_eq!(rreport.objects_restored, 1);

            let sets = sessions::run_on(s2, |rel| {
                async move {
                    let tables = rel.list_objects(&Scope::new("c2", "main", None), ObjectKind::Table).await?;
                    assert_eq!(tables.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["users"]);
                    rel.execute("SELECT id, name, hex(bio) FROM users ORDER BY id").await
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();
            let rows = &sets[0];
            assert_eq!(rows.rows.len(), 2);
            assert_eq!(rows.rows[0][1].as_deref(), Some("张伟"));
            assert_eq!(rows.rows[0][2].as_deref(), Some("DEADBEEF"));

            // Offline extract SQL of `v_users` view
            let mut only_view = HashSet::new();
            only_view.insert((ObjectKind::View, "v_users".into()));
            let erep = extract_sql_file(
                &ExtractSqlConfig {
                    archive_path: ndbak.clone(),
                    output_path: sql_path.clone(),
                    password: Some("pass123".into()),
                    encoding: naviduck_transfer_core::encoding::TextEncoding::Utf8,
                    selected_objects: Some(only_view),
                    dialect: Some(dialect1),
                },
                &AtomicBool::new(false),
                |_| {},
            )
            .unwrap();
            assert_eq!(erep.objects_extracted, 1);
            let sql_text = std::fs::read_to_string(&sql_path).unwrap();
            assert!(sql_text.contains("CREATE VIEW v_users"));
            assert!(!sql_text.contains("CREATE TABLE users"));

            let _ = std::fs::remove_dir_all(&dir);
        });
    }
}
