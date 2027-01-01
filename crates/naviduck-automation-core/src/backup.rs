//! Built-in `.ndbak` v1 backup engine (`F-AUTO-001`, `90-backup-automation.md` §3.3).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, Relational};
use naviduck_model::backups::{NdbakCompression, NdbakEncryptedField, NdbakHeader, NdbakStats};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{BackupObjectKey, BackupSelectionMode};
use naviduck_sql::dialect::Dialect;
use naviduck_transfer_core::dump::{
    dump_table_target, format_ddl_block, generate_table_inserts, topo_sort_tables,
};

use crate::error::AutomationError;
use crate::ndbak::{BackupObjectEntry, BackupPhase, BackupSqlSection, NdbakArchiveWriter};

const SECTION_STMT_CHUNK: usize = 256;

#[derive(Clone, Debug)]
pub struct BackupConfig {
    pub scope: Scope,
    pub connection_name: String,
    pub driver: String,
    pub server_version: String,
    pub comment: String,
    pub output_path: PathBuf,
    pub selection: BackupSelectionMode,
    pub lock_all_tables: bool,
    pub single_transaction: bool,
    pub compress: bool,
    pub password: Option<String>,
    pub batch_rows: u64,
    pub max_insert_bytes: usize,
}

impl BackupConfig {
    pub fn new(scope: Scope, output_path: PathBuf) -> Self {
        Self {
            scope,
            connection_name: String::new(),
            driver: String::new(),
            server_version: String::new(),
            comment: String::new(),
            output_path,
            selection: BackupSelectionMode::All,
            lock_all_tables: false,
            single_transaction: false,
            compress: true,
            password: None,
            batch_rows: 1_000,
            max_insert_bytes: 256 * 1024,
        }
    }
}

#[derive(Clone, Debug)]
pub enum BackupEvent {
    Progress {
        objects_done: usize,
        objects_total: usize,
        rows_written: u64,
        current_object: String,
    },
    LogLine(String),
    SkippedObject {
        kind: ObjectKind,
        name: String,
        reason: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupReport {
    pub header: Option<NdbakHeader>,
    pub objects_backed_up: usize,
    pub tables_backed_up: usize,
    pub rows_written: u64,
    pub skipped: Vec<(ObjectKind, String, String)>,
    pub cancelled: bool,
    pub fatal_error: Option<String>,
}

/// Lists all backupable non-system database objects in `scope` for the Object Selection tree.
pub fn backupable_kinds(rel: &dyn Relational, dialect: &dyn Dialect) -> Vec<ObjectKind> {
    let supported = rel.object_kinds();
    let ordered = [
        ObjectKind::Table,
        ObjectKind::View,
        ObjectKind::MaterializedView,
        ObjectKind::Function,
        ObjectKind::Event,
        ObjectKind::Sequence,
        ObjectKind::Type,
        ObjectKind::Domain,
        ObjectKind::Trigger,
        ObjectKind::Index,
    ];
    let _ = dialect;
    ordered
        .into_iter()
        .filter(|k| supported.contains(k))
        .collect()
}

/// Runs a built-in `.ndbak` backup on a dedicated [`SharedSession`].
pub async fn run_backup<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    config: BackupConfig,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> BackupReport
where
    F: FnMut(BackupEvent) + Send + 'static,
{
    if config.lock_all_tables && config.single_transaction {
        return BackupReport {
            fatal_error: Some(
                "lock_all_tables and single_transaction are mutually exclusive".into(),
            ),
            ..Default::default()
        };
    }

    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
    }

    let res = sessions::run_on(session, move |rel| {
        async move {
            let report =
                backup_on_relational(rel, dialect.as_ref(), &config, &cancel, &mut on_event).await;
            Ok(report)
        }
        .boxed()
    })
    .await;

    match res {
        Ok(Ok(report)) => report,
        Ok(Err(err)) => BackupReport {
            fatal_error: Some(err.to_string()),
            ..Default::default()
        },
        Err(join_err) => BackupReport {
            fatal_error: Some(format!("backup task failed: {join_err}")),
            ..Default::default()
        },
    }
}

const PRE_TABLE_KINDS: &[ObjectKind] =
    &[ObjectKind::Type, ObjectKind::Domain, ObjectKind::Sequence];
const VIEW_KINDS: &[ObjectKind] = &[ObjectKind::View, ObjectKind::MaterializedView];
const ROUTINE_KINDS: &[ObjectKind] = &[ObjectKind::Function, ObjectKind::Event];

fn selected_set(selection: &BackupSelectionMode) -> Option<HashSet<(ObjectKind, String)>> {
    match selection {
        BackupSelectionMode::All => None,
        BackupSelectionMode::Explicit { objects } => Some(
            objects
                .iter()
                .map(|BackupObjectKey { kind, name }| (*kind, name.clone()))
                .collect(),
        ),
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), AutomationError> {
    if cancel.load(Ordering::Acquire) {
        Err(AutomationError::Cancelled)
    } else {
        Ok(())
    }
}

fn record_skip(
    report: &mut BackupReport,
    on_event: &mut (dyn FnMut(BackupEvent) + Send),
    kind: ObjectKind,
    name: &str,
    reason: String,
) {
    on_event(BackupEvent::LogLine(format!(
        "Skipped {} `{name}`: {reason}",
        kind.key()
    )));
    on_event(BackupEvent::SkippedObject {
        kind,
        name: name.to_string(),
        reason: reason.clone(),
    });
    report.skipped.push((kind, name.to_string(), reason));
}

async fn backup_on_relational(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    config: &BackupConfig,
    cancel: &AtomicBool,
    on_event: &mut (dyn FnMut(BackupEvent) + Send),
) -> BackupReport {
    let mut report = BackupReport::default();
    let started_at = jiff::Timestamp::now().to_string();
    let header = NdbakHeader {
        version: 1,
        backup_id: uuid::Uuid::new_v4().to_string(),
        connection_id: config.scope.connection.clone(),
        connection_name: config.connection_name.clone(),
        driver: config.driver.clone(),
        database: config.scope.database.clone(),
        schema: config.scope.schema.clone(),
        server_version: config.server_version.clone(),
        started_at,
        finished_at: String::new(),
        comment: config.comment.clone(),
        compression: if config.compress {
            NdbakCompression::Gzip
        } else {
            NdbakCompression::None
        },
        encrypted: NdbakEncryptedField::None,
        stats: NdbakStats::default(),
    };

    let mut archive = match NdbakArchiveWriter::new(
        &config.output_path,
        header,
        if config.compress {
            NdbakCompression::Gzip
        } else {
            NdbakCompression::None
        },
        config.password.clone(),
    ) {
        Ok(w) => w,
        Err(err) => {
            report.fatal_error = Some(err.to_string());
            return report;
        }
    };

    if let Err(err) = sessions::prepare_database(rel, dialect, &config.scope.database).await {
        report.fatal_error = Some(err.to_string());
        return report;
    }

    if let Some(schema) = config.scope.schema.as_deref().filter(|s| !s.is_empty())
        && let Some(sql) = dialect.set_search_path_sql(schema)
        && let Err(err) = rel.execute(&sql).await
    {
        report.fatal_error = Some(err.to_string());
        return report;
    }

    let explicit = selected_set(&config.selection);
    let supported_kinds = rel.object_kinds();
    let scope = &config.scope;

    let raw_tables =
        match collect_kind_names(rel, dialect, scope, ObjectKind::Table, &explicit).await {
            Ok(t) => t,
            Err(err) => {
                report.fatal_error = Some(err.to_string());
                return report;
            }
        };

    let mut lock_active = false;
    let mut tx_active = false;
    if config.lock_all_tables && dialect.features().supports_lock_tables {
        let qualified: Vec<String> = raw_tables
            .iter()
            .map(|t| dump_table_target(scope, t, dialect))
            .collect();
        let refs: Vec<(&str, bool)> = qualified.iter().map(|q| (q.as_str(), false)).collect();
        if let Some(lock_sql) = dialect.lock_tables_sql(&refs) {
            match rel.execute(&lock_sql).await {
                Ok(_) => {
                    lock_active = true;
                    on_event(BackupEvent::LogLine(format!(
                        "Locked {} tables for read backup.",
                        raw_tables.len()
                    )));
                }
                Err(err) => {
                    report.fatal_error = Some(format!("failed to lock tables: {err}"));
                    return report;
                }
            }
        }
    } else if config.single_transaction && dialect.features().supports_single_tx_snapshot {
        if let Some(begin_sql) = dialect.consistent_dump_begin_sql() {
            match rel.execute(begin_sql).await {
                Ok(_) => {
                    tx_active = true;
                    on_event(BackupEvent::LogLine(format!(
                        "Started consistent snapshot: {begin_sql}"
                    )));
                }
                Err(err) => {
                    report.fatal_error = Some(format!("consistent snapshot failed: {err}"));
                    return report;
                }
            }
        }
    } else if (explicit.is_none() || !raw_tables.is_empty())
        && let Some(begin_sql) = dialect.consistent_dump_begin_sql()
        && rel.execute(begin_sql).await.is_ok()
    {
        tx_active = true;
    }

    let outcome = execute_backup_phases(
        rel,
        dialect,
        config,
        &raw_tables,
        &explicit,
        supported_kinds,
        cancel,
        &mut archive,
        &mut report,
        on_event,
    )
    .await;

    if lock_active && let Some(unlock_sql) = dialect.unlock_tables_sql() {
        let _ = rel.execute(unlock_sql).await;
    }
    if tx_active {
        let _ = rel.execute(dialect.consistent_dump_end_sql()).await;
    }

    match outcome {
        Ok(()) => {
            if cancel.load(Ordering::Acquire) {
                report.cancelled = true;
                on_event(BackupEvent::LogLine(
                    "Backup cancelled; partial archive discarded.".into(),
                ));
                return report;
            }
            let finished_at = jiff::Timestamp::now().to_string();
            match archive.finish(finished_at, config.comment.clone()) {
                Ok(hdr) => {
                    on_event(BackupEvent::LogLine(format!(
                        "Backup completed: {} objects ({} tables), {} rows.",
                        report.objects_backed_up, report.tables_backed_up, report.rows_written
                    )));
                    report.header = Some(hdr);
                }
                Err(err) => {
                    report.fatal_error = Some(err.to_string());
                }
            }
        }
        Err(err) if err.is_cancelled() => {
            report.cancelled = true;
            on_event(BackupEvent::LogLine(
                "Backup cancelled; partial archive discarded.".into(),
            ));
        }
        Err(err) => {
            report.fatal_error = Some(err.to_string());
            on_event(BackupEvent::LogLine(format!("Backup failed: {err}")));
        }
    }

    report
}

async fn collect_kind_names(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    kind: ObjectKind,
    explicit: &Option<HashSet<(ObjectKind, String)>>,
) -> Result<Vec<String>, AutomationError> {
    let objs = rel.list_objects(scope, kind).await?;
    Ok(objs
        .into_iter()
        .map(|o| o.name)
        .filter(|name| !dialect.is_system_object(name))
        .filter(|name| {
            explicit
                .as_ref()
                .is_none_or(|set| set.contains(&(kind, name.clone())))
        })
        .collect())
}

#[allow(clippy::too_many_arguments)]
async fn execute_backup_phases(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    config: &BackupConfig,
    raw_tables: &[String],
    explicit: &Option<HashSet<(ObjectKind, String)>>,
    supported_kinds: &[ObjectKind],
    cancel: &AtomicBool,
    archive: &mut NdbakArchiveWriter,
    report: &mut BackupReport,
    on_event: &mut (dyn FnMut(BackupEvent) + Send),
) -> Result<(), AutomationError> {
    let scope = &config.scope;
    let mut fk_deps: HashMap<String, Vec<String>> = HashMap::new();
    for table in raw_tables {
        check_cancel(cancel)?;
        if let Ok(fks) = rel.foreign_keys(scope, table).await {
            fk_deps.insert(table.clone(), fks.into_iter().map(|fk| fk.table).collect());
        }
    }
    let (ordered_tables, _) = topo_sort_tables(raw_tables, &fk_deps);
    let selected_table_set: HashSet<&str> = ordered_tables.iter().map(String::as_str).collect();

    let mut pre_objects = Vec::new();
    for &kind in PRE_TABLE_KINDS {
        if supported_kinds.contains(&kind) {
            match collect_kind_names(rel, dialect, scope, kind, explicit).await {
                Ok(names) => {
                    for n in names {
                        pre_objects.push((kind, n));
                    }
                }
                Err(err) => record_skip(report, on_event, kind, "*", err.to_string()),
            }
        }
    }

    let mut indexes = Vec::new();
    if supported_kinds.contains(&ObjectKind::Index) {
        match rel.list_objects(scope, ObjectKind::Index).await {
            Ok(objs) => {
                for obj in objs {
                    if dialect.is_system_object(&obj.name) {
                        continue;
                    }
                    let include = match explicit {
                        Some(set) => {
                            set.contains(&(ObjectKind::Index, obj.name.clone()))
                                || obj
                                    .properties
                                    .iter()
                                    .find(|(k, _)| k == "table")
                                    .is_some_and(|(_, t)| selected_table_set.contains(t.as_str()))
                        }
                        None => true,
                    };
                    if include {
                        indexes.push(obj.name);
                    }
                }
            }
            Err(err) => record_skip(report, on_event, ObjectKind::Index, "*", err.to_string()),
        }
    }

    let mut post_views = Vec::new();
    for &kind in VIEW_KINDS {
        if supported_kinds.contains(&kind) {
            match collect_kind_names(rel, dialect, scope, kind, explicit).await {
                Ok(names) => {
                    for n in names {
                        post_views.push((kind, n));
                    }
                }
                Err(err) => record_skip(report, on_event, kind, "*", err.to_string()),
            }
        }
    }

    let mut routines = Vec::new();
    for &kind in ROUTINE_KINDS {
        if supported_kinds.contains(&kind) {
            match collect_kind_names(rel, dialect, scope, kind, explicit).await {
                Ok(names) => {
                    for n in names {
                        routines.push((kind, n));
                    }
                }
                Err(err) => record_skip(report, on_event, kind, "*", err.to_string()),
            }
        }
    }

    let mut triggers = Vec::new();
    if supported_kinds.contains(&ObjectKind::Trigger) {
        match rel.list_objects(scope, ObjectKind::Trigger).await {
            Ok(objs) => {
                for obj in objs {
                    if dialect.is_system_object(&obj.name) {
                        continue;
                    }
                    let include = match explicit {
                        Some(set) => {
                            set.contains(&(ObjectKind::Trigger, obj.name.clone()))
                                || obj
                                    .properties
                                    .iter()
                                    .find(|(k, _)| k == "table")
                                    .is_some_and(|(_, t)| selected_table_set.contains(t.as_str()))
                        }
                        None => true,
                    };
                    if include {
                        triggers.push(obj.name);
                    }
                }
            }
            Err(err) => record_skip(report, on_event, ObjectKind::Trigger, "*", err.to_string()),
        }
    } else {
        let mut seen = BTreeSet::new();
        for table in &ordered_tables {
            check_cancel(cancel)?;
            if let Ok(children) = rel.table_children(scope, table).await {
                for trig in children.triggers {
                    if !dialect.is_system_object(&trig) && seen.insert(trig.clone()) {
                        triggers.push(trig);
                    }
                }
            }
        }
    }

    let objects_total = pre_objects.len()
        + ordered_tables.len()
        + indexes.len()
        + post_views.len()
        + routines.len()
        + triggers.len();
    let mut objects_done = 0usize;

    for (kind, name) in &pre_objects {
        check_cancel(cancel)?;
        backup_ddl_object(rel, dialect, scope, *kind, name, archive, report, on_event).await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report.rows_written,
            name,
        );
    }

    let mut deferred_after_data: Vec<(String, Vec<String>)> = Vec::new();
    for table in &ordered_tables {
        check_cancel(cancel)?;
        match rel.dump_table_ddl(scope, table).await {
            Ok(ddl) => {
                let formatted = format_ddl_block(&ddl.create, ObjectKind::Table, dialect);
                if formatted.is_empty() {
                    record_skip(
                        report,
                        on_event,
                        ObjectKind::Table,
                        table,
                        "empty DDL returned by server".into(),
                    );
                } else {
                    archive.push_section(&BackupSqlSection {
                        kind: ObjectKind::Table,
                        name: table.clone(),
                        phase: BackupPhase::Ddl,
                        sql_statements: vec![formatted],
                    })?;

                    let override_identity = ddl
                        .create
                        .to_ascii_uppercase()
                        .contains("GENERATED ALWAYS AS IDENTITY");
                    let mut stmts_written = 1usize;
                    let mut chunk = Vec::with_capacity(SECTION_STMT_CHUNK);
                    let table_rows = generate_table_inserts(
                        rel,
                        dialect,
                        scope,
                        table,
                        config.batch_rows,
                        true,
                        config.max_insert_bytes,
                        override_identity,
                        cancel,
                        |stmt| {
                            chunk.push(stmt);
                            stmts_written += 1;
                            if chunk.len() >= SECTION_STMT_CHUNK {
                                let flush = std::mem::replace(
                                    &mut chunk,
                                    Vec::with_capacity(SECTION_STMT_CHUNK),
                                );
                                archive
                                    .push_section(&BackupSqlSection {
                                        kind: ObjectKind::Table,
                                        name: table.clone(),
                                        phase: BackupPhase::Data,
                                        sql_statements: flush,
                                    })
                                    .map_err(|e| {
                                        naviduck_model::transfer::TransferError::Io(
                                            std::io::Error::other(e.to_string()),
                                        )
                                    })?;
                            }
                            Ok(())
                        },
                    )
                    .await?;
                    if !chunk.is_empty() {
                        archive.push_section(&BackupSqlSection {
                            kind: ObjectKind::Table,
                            name: table.clone(),
                            phase: BackupPhase::Data,
                            sql_statements: chunk,
                        })?;
                    }
                    if !ddl.after_data.is_empty() {
                        stmts_written += ddl.after_data.len();
                        deferred_after_data.push((table.clone(), ddl.after_data));
                    }
                    archive.push_object_entry(BackupObjectEntry {
                        kind: ObjectKind::Table,
                        name: table.clone(),
                        row_count: table_rows,
                        has_ddl: true,
                        has_data: table_rows > 0,
                        statements_count: stmts_written,
                    });
                    report.objects_backed_up += 1;
                    report.tables_backed_up += 1;
                    report.rows_written += table_rows;
                    on_event(BackupEvent::LogLine(format!(
                        "Backed up table `{table}` ({table_rows} rows)."
                    )));
                }
            }
            Err(err) => record_skip(report, on_event, ObjectKind::Table, table, err.to_string()),
        }
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report.rows_written,
            table,
        );
    }

    for idx in &indexes {
        check_cancel(cancel)?;
        backup_ddl_object(
            rel,
            dialect,
            scope,
            ObjectKind::Index,
            idx,
            archive,
            report,
            on_event,
        )
        .await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report.rows_written,
            idx,
        );
    }

    for (table, stmts) in deferred_after_data {
        check_cancel(cancel)?;
        archive.push_section(&BackupSqlSection {
            kind: ObjectKind::Table,
            name: table,
            phase: BackupPhase::AfterData,
            sql_statements: stmts,
        })?;
    }

    for (kind, name) in &post_views {
        check_cancel(cancel)?;
        backup_ddl_object(rel, dialect, scope, *kind, name, archive, report, on_event).await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report.rows_written,
            name,
        );
    }

    for (kind, name) in &routines {
        check_cancel(cancel)?;
        backup_ddl_object(rel, dialect, scope, *kind, name, archive, report, on_event).await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report.rows_written,
            name,
        );
    }

    for trig in &triggers {
        check_cancel(cancel)?;
        backup_ddl_object(
            rel,
            dialect,
            scope,
            ObjectKind::Trigger,
            trig,
            archive,
            report,
            on_event,
        )
        .await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report.rows_written,
            trig,
        );
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn backup_ddl_object(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    kind: ObjectKind,
    name: &str,
    archive: &mut NdbakArchiveWriter,
    report: &mut BackupReport,
    on_event: &mut (dyn FnMut(BackupEvent) + Send),
) -> Result<(), AutomationError> {
    let raw = match rel.object_ddl(scope, kind, name).await {
        Ok(ddl) => ddl,
        Err(err) => {
            record_skip(
                report,
                on_event,
                kind,
                name,
                format!("DDL unavailable: {err}"),
            );
            return Ok(());
        }
    };
    let formatted = format_ddl_block(&raw, kind, dialect);
    if formatted.is_empty() {
        record_skip(report, on_event, kind, name, "empty DDL returned".into());
        return Ok(());
    }
    archive.push_section(&BackupSqlSection {
        kind,
        name: name.to_string(),
        phase: BackupPhase::Ddl,
        sql_statements: vec![formatted],
    })?;
    archive.push_object_entry(BackupObjectEntry {
        kind,
        name: name.to_string(),
        row_count: 0,
        has_ddl: true,
        has_data: false,
        statements_count: 1,
    });
    report.objects_backed_up += 1;
    Ok(())
}

fn emit_progress(
    on_event: &mut (dyn FnMut(BackupEvent) + Send),
    objects_done: usize,
    objects_total: usize,
    rows_written: u64,
    current_object: &str,
) {
    on_event(BackupEvent::Progress {
        objects_done,
        objects_total,
        rows_written,
        current_object: current_object.to_string(),
    });
}
