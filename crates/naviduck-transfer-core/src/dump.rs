//! Streaming SQL dump engine (`F-QRY-016`, 60-import-export.md §4.2).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.
//! All dialect differences are queried through [`Dialect`] and [`DialectFeatures`] capability
//! methods — never by comparing `Dialect::id()`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, Relational};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{ExportValue, TransferError};
use naviduck_sql::dialect::Dialect;

use crate::codec::sql::is_plain_sql_number;
use crate::encoding::{EncodedWriter, TextEncoding};
use crate::io::AtomicFileWriter;

/// Whether to dump schema DDL only or both schema DDL and table row data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DumpMode {
    StructureOnly,
    #[default]
    StructureAndData,
}

/// Configuration for dumping a database, schema, or selected tables to a `.sql` file.
#[derive(Clone, Debug)]
pub struct DumpSqlConfig {
    pub scope: Scope,
    /// When empty, dumps the entire database/schema scope; otherwise dumps only these tables
    /// together with their associated indexes and triggers.
    pub tables: Vec<String>,
    pub mode: DumpMode,
    pub path: PathBuf,
    pub encoding: TextEncoding,
    pub include_drop: bool,
    pub disable_fk_checks: bool,
    pub extended_insert: bool,
    pub max_insert_bytes: usize,
    pub batch_rows: u64,
    pub wrap_table_tx: bool,
    pub server_version: String,
}

impl DumpSqlConfig {
    pub fn new(scope: Scope, path: PathBuf, mode: DumpMode) -> Self {
        Self {
            scope,
            tables: Vec::new(),
            mode,
            path,
            encoding: TextEncoding::Utf8,
            include_drop: true,
            disable_fk_checks: true,
            extended_insert: true,
            max_insert_bytes: 256 * 1024,
            batch_rows: 1_000,
            wrap_table_tx: true,
            server_version: String::new(),
        }
    }
}

/// Streaming progress and diagnostic events emitted during SQL dump.
#[derive(Clone, Debug)]
pub enum DumpSqlEvent {
    Progress {
        objects_done: usize,
        objects_total: usize,
        rows_written: u64,
        bytes_written: u64,
        current_object: String,
    },
    LogLine(String),
    SkippedObject {
        kind: ObjectKind,
        name: String,
        reason: String,
    },
}

/// Final outcome of [`dump_sql_file`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DumpSqlReport {
    pub objects_dumped: usize,
    pub tables_dumped: usize,
    pub rows_written: u64,
    pub bytes_written: u64,
    pub skipped: Vec<(ObjectKind, String, String)>,
    pub cancelled: bool,
    pub fatal_error: Option<String>,
}

/// Topologically orders `tables` so referenced parent tables appear before referencing child tables.
///
/// `deps` maps each table name to the list of tables it references via foreign keys.
/// Self-references and references outside `tables` are ignored.
/// Returns `(ordered_tables, cyclic_tables)`. When cycles exist, cyclic tables are appended
/// in deterministic alphabetical order and listed in `cyclic_tables`.
pub fn topo_sort_tables(
    tables: &[String],
    deps: &HashMap<String, Vec<String>>,
) -> (Vec<String>, Vec<String>) {
    let table_set: HashSet<&str> = tables.iter().map(String::as_str).collect();
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    let mut dependents: HashMap<String, Vec<String>> = HashMap::new();

    for t in tables {
        in_degree.entry(t.clone()).or_insert(0);
    }

    for t in tables {
        let mut unique_parents = BTreeSet::new();
        if let Some(parents) = deps.get(t) {
            for p in parents {
                if p != t && table_set.contains(p.as_str()) {
                    unique_parents.insert(p.clone());
                }
            }
        }
        for p in unique_parents {
            *in_degree.entry(t.clone()).or_insert(0) += 1;
            dependents.entry(p).or_default().push(t.clone());
        }
    }

    let mut ready: BTreeSet<String> = in_degree
        .iter()
        .filter(|(_, deg)| **deg == 0)
        .map(|(name, _)| name.clone())
        .collect();

    let mut ordered = Vec::with_capacity(tables.len());
    while let Some(next) = ready.pop_first() {
        ordered.push(next.clone());
        if let Some(children) = dependents.get(&next) {
            for child in children {
                if let Some(deg) = in_degree.get_mut(child) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert(child.clone());
                    }
                }
            }
        }
    }

    let mut cyclic = Vec::new();
    if ordered.len() < in_degree.len() {
        let placed: HashSet<String> = ordered.iter().cloned().collect();
        for name in in_degree.keys() {
            if !placed.contains(name) {
                cyclic.push(name.clone());
                ordered.push(name.clone());
            }
        }
    }

    (ordered, cyclic)
}

/// Normalizes a DDL block for safe replay via `ScriptSplitter`, wrapping routines/triggers
/// with `DELIMITER ;;` or batch terminators according to dialect capabilities.
pub fn format_ddl_block(ddl: &str, kind: ObjectKind, dialect: &dyn Dialect) -> String {
    let trimmed = ddl.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let is_routine = matches!(
        kind,
        ObjectKind::Function | ObjectKind::Trigger | ObjectKind::Event
    );
    if is_routine {
        if dialect.features().needs_delimiter_for_routines {
            let body = trimmed.strip_suffix(';').unwrap_or(trimmed).trim_end();
            return format!("DELIMITER ;;\n{body};;\nDELIMITER ;\n");
        }
        if let Some(term) = dialect.dump_routine_terminator() {
            return format!("{trimmed}\n{term}\n");
        }
    }
    if trimmed.ends_with(';') {
        format!("{trimmed}\n")
    } else {
        format!("{trimmed};\n")
    }
}

/// Formats one lossless [`ExportValue`] as a dialect-safe SQL literal.
///
/// Rejects NUL bytes in text when [`DialectFeatures::text_rejects_nul`] is set and rejects
/// binary payloads exceeding [`DialectFeatures::max_blob_literal_bytes`].
pub fn format_dump_value(
    val: &ExportValue,
    dialect: &dyn Dialect,
) -> Result<String, TransferError> {
    let features = dialect.features();
    match val {
        ExportValue::Null => Ok("NULL".to_string()),
        ExportValue::Int(n) => Ok(n.to_string()),
        ExportValue::Numeric(s) if is_plain_sql_number(s) => Ok(s.trim().to_string()),
        ExportValue::Numeric(s) => {
            if features.text_rejects_nul && s.contains('\0') {
                return Err(TransferError::Encoding(
                    "value contains NUL byte (\\0), which is rejected by this dialect".into(),
                ));
            }
            Ok(dialect.string_literal(s))
        }
        ExportValue::Bool(b) => Ok(dialect.bool_literal(*b).to_string()),
        ExportValue::Text(s) => {
            if features.text_rejects_nul && s.contains('\0') {
                return Err(TransferError::Encoding(
                    "text value contains NUL byte (\\0), which is rejected by this dialect".into(),
                ));
            }
            Ok(dialect.string_literal(s))
        }
        ExportValue::Bytes(bytes) => {
            if let Some(max_bytes) = features.max_blob_literal_bytes
                && bytes.len() > max_bytes
            {
                return Err(TransferError::UnsupportedFeature(format!(
                    "binary value ({} bytes) exceeds dialect single-literal limit ({max_bytes} bytes)",
                    bytes.len()
                )));
            }
            Ok(dialect.blob_literal(bytes))
        }
    }
}

/// Runs a streaming SQL dump on a dedicated [`SharedSession`] via `naviduck-db` runtime.
pub async fn dump_sql_file<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    config: DumpSqlConfig,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> DumpSqlReport
where
    F: FnMut(DumpSqlEvent) + Send + 'static,
{
    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
    }

    let res = sessions::run_on(session, move |rel| {
        async move {
            let r =
                dump_on_relational(rel, dialect.as_ref(), &config, &cancel, &mut on_event).await;
            Ok(r)
        }
        .boxed()
    })
    .await;

    match res {
        Ok(Ok(report)) => report,
        Ok(Err(err)) => DumpSqlReport {
            fatal_error: Some(err.to_string()),
            ..Default::default()
        },
        Err(join_err) => DumpSqlReport {
            fatal_error: Some(format!("dump task failed: {join_err}")),
            ..Default::default()
        },
    }
}

/// Formats the table target name used in `INSERT INTO` statements so dumps from one database
/// can replay cleanly into a different target database.
pub fn dump_table_target(scope: &Scope, table: &str, dialect: &dyn Dialect) -> String {
    if dialect.features().has_schemas {
        dialect.qualified(scope, table)
    } else {
        dialect.quote_ident(table)
    }
}

const PRE_TABLE_KINDS: &[ObjectKind] =
    &[ObjectKind::Type, ObjectKind::Domain, ObjectKind::Sequence];
const POST_VIEW_KINDS: &[ObjectKind] = &[ObjectKind::View, ObjectKind::MaterializedView];
const ROUTINE_KINDS: &[ObjectKind] = &[ObjectKind::Function, ObjectKind::Event];

fn is_handled_dump_kind(kind: ObjectKind) -> bool {
    matches!(
        kind,
        ObjectKind::Table
            | ObjectKind::Index
            | ObjectKind::Trigger
            | ObjectKind::Type
            | ObjectKind::Domain
            | ObjectKind::Sequence
            | ObjectKind::View
            | ObjectKind::MaterializedView
            | ObjectKind::Function
            | ObjectKind::Event
            | ObjectKind::Query
            | ObjectKind::Backup
    )
}

async fn dump_on_relational(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    config: &DumpSqlConfig,
    cancel: &AtomicBool,
    on_event: &mut (dyn FnMut(DumpSqlEvent) + Send),
) -> DumpSqlReport {
    let mut report = DumpSqlReport::default();

    let mut atomic_writer = match AtomicFileWriter::create(&config.path) {
        Ok(w) => w,
        Err(err) => {
            report.fatal_error = Some(format!("cannot create output file: {err}"));
            return report;
        }
    };

    if let Some(schema) = config.scope.schema.as_deref().filter(|s| !s.is_empty())
        && let Some(sql) = dialect.set_search_path_sql(schema)
        && let Err(err) = rel.execute(&sql).await
    {
        report.fatal_error = Some(err.to_string());
        return report;
    }

    let mut snapshot_active = false;
    if config.mode == DumpMode::StructureAndData {
        if let Some(begin_sql) = dialect.consistent_dump_begin_sql() {
            match rel.execute(begin_sql).await {
                Ok(_) => {
                    snapshot_active = true;
                    on_event(DumpSqlEvent::LogLine(format!(
                        "Started consistent snapshot: {begin_sql}"
                    )));
                }
                Err(err) => {
                    on_event(DumpSqlEvent::LogLine(format!(
                        "Consistent snapshot unavailable ({err}); dumping table by table."
                    )));
                }
            }
        } else {
            on_event(DumpSqlEvent::LogLine(
                "Dialect has no multi-table snapshot statement; dumping table by table.".into(),
            ));
        }
    }

    let outcome = run_dump_pipeline(
        rel,
        dialect,
        config,
        cancel,
        &mut atomic_writer,
        &mut report,
        on_event,
    )
    .await;

    if snapshot_active {
        let _ = rel.execute(dialect.consistent_dump_end_sql()).await;
    }

    if let Err(err) = outcome {
        if err.is_cancelled() {
            report.cancelled = true;
            on_event(DumpSqlEvent::LogLine(
                "Dump cancelled; partial output discarded.".into(),
            ));
        } else {
            report.fatal_error = Some(err.to_string());
            on_event(DumpSqlEvent::LogLine(format!("Dump failed: {err}")));
        }
        return report;
    }

    if cancel.load(Ordering::Acquire) {
        report.cancelled = true;
        on_event(DumpSqlEvent::LogLine(
            "Dump cancelled; partial output discarded.".into(),
        ));
        return report;
    }

    if let Err(err) = atomic_writer.commit() {
        report.fatal_error = Some(format!("failed to finalize dump file: {err}"));
        return report;
    }

    report
}

struct DumpSink<'a> {
    encoding: TextEncoding,
    writer: &'a mut AtomicFileWriter,
    bytes_written: u64,
    bom_written: bool,
}

impl<'a> DumpSink<'a> {
    fn new(encoding: TextEncoding, writer: &'a mut AtomicFileWriter, write_bom: bool) -> Self {
        Self {
            encoding,
            writer,
            bytes_written: 0,
            bom_written: !write_bom,
        }
    }

    fn write_str(&mut self, text: &str) -> Result<(), TransferError> {
        let write_bom = !self.bom_written;
        let mut enc = EncodedWriter::new(self.encoding, self.writer, write_bom);
        enc.write_str(text)?;
        self.bytes_written += enc.finish()?;
        self.bom_written = true;
        Ok(())
    }

    fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    fn finish(self) -> Result<u64, TransferError> {
        Ok(self.bytes_written)
    }
}

async fn run_dump_pipeline(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    config: &DumpSqlConfig,
    cancel: &AtomicBool,
    writer: &mut AtomicFileWriter,
    report: &mut DumpSqlReport,
    on_event: &mut (dyn FnMut(DumpSqlEvent) + Send),
) -> Result<(), TransferError> {
    let write_bom = matches!(config.encoding, TextEncoding::Utf8Bom);
    let mut enc = DumpSink::new(config.encoding, writer, write_bom);
    let full_scope = config.tables.is_empty();
    let supported_kinds = rel.object_kinds();
    let scope = &config.scope;

    // 1. Header comments (sanitized: never include credentials)
    let mode_label = match config.mode {
        DumpMode::StructureOnly => "Structure Only",
        DumpMode::StructureAndData => "Structure + Data",
    };
    let timestamp = jiff::Timestamp::now().to_string();
    enc.write_str("-- Naviduck SQL Dump\n")?;
    if !config.server_version.is_empty() {
        enc.write_str(&format!(
            "-- Server Version: {}\n",
            config.server_version.replace('\n', " ")
        ))?;
    }
    enc.write_str(&format!("-- Database: {}\n", scope.database))?;
    if let Some(schema) = scope.schema.as_deref() {
        enc.write_str(&format!("-- Schema: {schema}\n"))?;
    }
    enc.write_str(&format!("-- Mode: {mode_label}\n"))?;
    enc.write_str(&format!("-- Encoding: {}\n", config.encoding.label()))?;
    enc.write_str(&format!("-- Generated: {timestamp}\n\n"))?;

    // 2. Prologue statements (e.g. SET NAMES / FOREIGN_KEY_CHECKS / PRAGMA foreign_keys)
    let prologue = dialect.dump_prologue_sql(config.disable_fk_checks);
    if !prologue.is_empty() {
        for stmt in &prologue {
            enc.write_str(stmt)?;
            enc.write_str(";\n")?;
        }
        enc.write_str("\n")?;
    }

    // 3. Collect tables to dump and resolve FK dependency order
    check_cancel(cancel)?;
    let raw_tables: Vec<String> = if full_scope {
        match rel.list_objects(scope, ObjectKind::Table).await {
            Ok(objs) => objs
                .into_iter()
                .map(|o| o.name)
                .filter(|name| !dialect.is_system_object(name))
                .collect(),
            Err(err) => {
                return Err(TransferError::Io(std::io::Error::other(format!(
                    "failed to list tables: {err}"
                ))));
            }
        }
    } else {
        config
            .tables
            .iter()
            .filter(|name| !dialect.is_system_object(name))
            .cloned()
            .collect()
    };

    let mut fk_deps: HashMap<String, Vec<String>> = HashMap::new();
    for table in &raw_tables {
        check_cancel(cancel)?;
        if let Ok(fks) = rel.foreign_keys(scope, table).await {
            let parents: Vec<String> = fks.into_iter().map(|fk| fk.table).collect();
            fk_deps.insert(table.clone(), parents);
        }
    }
    let (ordered_tables, cyclic_tables) = topo_sort_tables(&raw_tables, &fk_deps);
    if !cyclic_tables.is_empty() {
        on_event(DumpSqlEvent::LogLine(format!(
            "Foreign-key cycle detected among tables [{}]; relying on FK check deferral.",
            cyclic_tables.join(", ")
        )));
    }
    let selected_table_set: HashSet<&str> = ordered_tables.iter().map(String::as_str).collect();

    // Estimate total objects for progress reporting
    let mut objects_total = ordered_tables.len();
    let mut pre_objects: Vec<(ObjectKind, String)> = Vec::new();
    let mut post_views: Vec<(ObjectKind, String)> = Vec::new();
    let mut routines: Vec<(ObjectKind, String)> = Vec::new();
    let mut standalone_indexes: Vec<String> = Vec::new();
    let mut top_triggers: Vec<String> = Vec::new();

    if full_scope {
        for &kind in PRE_TABLE_KINDS {
            if supported_kinds.contains(&kind) {
                match rel.list_objects(scope, kind).await {
                    Ok(objs) => {
                        for obj in objs {
                            if !dialect.is_system_object(&obj.name) {
                                pre_objects.push((kind, obj.name));
                            }
                        }
                    }
                    Err(err) => {
                        record_skip(report, on_event, kind, "*", format!("list failed: {err}"));
                    }
                }
            }
        }
    }

    if supported_kinds.contains(&ObjectKind::Index) {
        match rel.list_objects(scope, ObjectKind::Index).await {
            Ok(objs) => {
                for obj in objs {
                    if dialect.is_system_object(&obj.name) {
                        continue;
                    }
                    if !full_scope {
                        let owner_table = obj
                            .properties
                            .iter()
                            .find(|(k, _)| k == "table")
                            .map(|(_, v)| v.as_str());
                        if !owner_table.is_some_and(|t| selected_table_set.contains(t)) {
                            continue;
                        }
                    }
                    standalone_indexes.push(obj.name);
                }
            }
            Err(err) => {
                record_skip(
                    report,
                    on_event,
                    ObjectKind::Index,
                    "*",
                    format!("list failed: {err}"),
                );
            }
        }
    }

    if full_scope {
        for &kind in POST_VIEW_KINDS {
            if supported_kinds.contains(&kind) {
                match rel.list_objects(scope, kind).await {
                    Ok(objs) => {
                        for obj in objs {
                            if !dialect.is_system_object(&obj.name) {
                                post_views.push((kind, obj.name));
                            }
                        }
                    }
                    Err(err) => {
                        record_skip(report, on_event, kind, "*", format!("list failed: {err}"));
                    }
                }
            }
        }
        for &kind in ROUTINE_KINDS {
            if supported_kinds.contains(&kind) {
                match rel.list_objects(scope, kind).await {
                    Ok(objs) => {
                        for obj in objs {
                            if !dialect.is_system_object(&obj.name) {
                                routines.push((kind, obj.name));
                            }
                        }
                    }
                    Err(err) => {
                        record_skip(report, on_event, kind, "*", format!("list failed: {err}"));
                    }
                }
            }
        }
    }

    if supported_kinds.contains(&ObjectKind::Trigger) {
        match rel.list_objects(scope, ObjectKind::Trigger).await {
            Ok(objs) => {
                for obj in objs {
                    if dialect.is_system_object(&obj.name) {
                        continue;
                    }
                    if !full_scope {
                        let owner_table = obj
                            .properties
                            .iter()
                            .find(|(k, _)| k == "table")
                            .map(|(_, v)| v.as_str());
                        if !owner_table.is_some_and(|t| selected_table_set.contains(t)) {
                            continue;
                        }
                    }
                    top_triggers.push(obj.name);
                }
            }
            Err(err) => {
                record_skip(
                    report,
                    on_event,
                    ObjectKind::Trigger,
                    "*",
                    format!("list failed: {err}"),
                );
            }
        }
    } else {
        // Dialects that store triggers under table_children rather than top-level object_kinds.
        let mut seen = BTreeSet::new();
        for table in &ordered_tables {
            check_cancel(cancel)?;
            if let Ok(children) = rel.table_children(scope, table).await {
                for trig in children.triggers {
                    if !dialect.is_system_object(&trig) && seen.insert(trig.clone()) {
                        top_triggers.push(trig);
                    }
                }
            }
        }
    }

    objects_total += pre_objects.len()
        + standalone_indexes.len()
        + post_views.len()
        + routines.len()
        + top_triggers.len();

    let mut objects_done = 0usize;

    // 4. Phase 1: Pre-table objects (types, domains, sequences)
    for (kind, name) in &pre_objects {
        check_cancel(cancel)?;
        dump_single_ddl(
            rel, dialect, scope, *kind, name, config, &mut enc, report, on_event,
        )
        .await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report,
            enc.bytes_written(),
            name,
        );
    }

    // 5. Phase 2: Tables (DDL + optional data)
    let mut after_data = Vec::new();
    for table in &ordered_tables {
        check_cancel(cancel)?;
        let dumped_ddl = dump_single_ddl(
            rel,
            dialect,
            scope,
            ObjectKind::Table,
            table,
            config,
            &mut enc,
            report,
            on_event,
        )
        .await?;
        if let Some(deferred) = dumped_ddl {
            after_data.extend(deferred);
            report.tables_dumped += 1;
            if config.mode == DumpMode::StructureAndData {
                dump_table_data(
                    rel, dialect, scope, table, config, cancel, &mut enc, report, on_event,
                )
                .await?;
            }
        }
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report,
            enc.bytes_written(),
            table,
        );
    }

    // 6. Phase 3: Standalone indexes
    for idx_name in &standalone_indexes {
        check_cancel(cancel)?;
        dump_single_ddl(
            rel,
            dialect,
            scope,
            ObjectKind::Index,
            idx_name,
            config,
            &mut enc,
            report,
            on_event,
        )
        .await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report,
            enc.bytes_written(),
            idx_name,
        );
    }

    for statement in after_data {
        check_cancel(cancel)?;
        enc.write_str(&statement)?;
        enc.write_str("\n")?;
    }

    // 7. Phase 4: Views and materialized views
    for (kind, name) in &post_views {
        check_cancel(cancel)?;
        dump_single_ddl(
            rel, dialect, scope, *kind, name, config, &mut enc, report, on_event,
        )
        .await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report,
            enc.bytes_written(),
            name,
        );
    }

    // 8. Phase 5: Functions, events, and triggers
    for (kind, name) in &routines {
        check_cancel(cancel)?;
        dump_single_ddl(
            rel, dialect, scope, *kind, name, config, &mut enc, report, on_event,
        )
        .await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report,
            enc.bytes_written(),
            name,
        );
    }
    for trig in &top_triggers {
        check_cancel(cancel)?;
        dump_single_ddl(
            rel,
            dialect,
            scope,
            ObjectKind::Trigger,
            trig,
            config,
            &mut enc,
            report,
            on_event,
        )
        .await?;
        objects_done += 1;
        emit_progress(
            on_event,
            objects_done,
            objects_total,
            report,
            enc.bytes_written(),
            trig,
        );
    }

    // 9. Phase 6: Explicitly report any remaining catalog object kinds that are not dumped
    if full_scope {
        for &kind in supported_kinds {
            if is_handled_dump_kind(kind) {
                continue;
            }
            if let Ok(objs) = rel.list_objects(scope, kind).await {
                for obj in objs {
                    if dialect.is_system_object(&obj.name) {
                        continue;
                    }
                    record_skip(
                        report,
                        on_event,
                        kind,
                        &obj.name,
                        "object kind is not exported in SQL dump".into(),
                    );
                }
            }
        }
    }

    // 10. Epilogue statements (restore FK checks, etc.)
    let epilogue = dialect.dump_epilogue_sql(config.disable_fk_checks);
    if !epilogue.is_empty() {
        enc.write_str("\n")?;
        for stmt in &epilogue {
            enc.write_str(stmt)?;
            enc.write_str(";\n")?;
        }
    }

    report.bytes_written = enc.finish()?;
    on_event(DumpSqlEvent::LogLine(format!(
        "Dump finished: {} objects ({} tables), {} rows, {} bytes, {} skipped.",
        report.objects_dumped,
        report.tables_dumped,
        report.rows_written,
        report.bytes_written,
        report.skipped.len()
    )));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn dump_single_ddl(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    kind: ObjectKind,
    name: &str,
    config: &DumpSqlConfig,
    enc: &mut DumpSink<'_>,
    report: &mut DumpSqlReport,
    on_event: &mut (dyn FnMut(DumpSqlEvent) + Send),
) -> Result<Option<Vec<String>>, TransferError> {
    let definition = if kind == ObjectKind::Table {
        rel.dump_table_ddl(scope, name)
            .await
            .map(|ddl| (ddl.create, ddl.after_data))
    } else {
        rel.object_ddl(scope, kind, name)
            .await
            .map(|ddl| (ddl, Vec::new()))
    };
    let (ddl, deferred) = match definition {
        Ok(ddl) => ddl,
        Err(err) => {
            record_skip(
                report,
                on_event,
                kind,
                name,
                format!("DDL unavailable: {err}"),
            );
            return Ok(None);
        }
    };
    let trimmed = ddl.trim();
    if trimmed.is_empty() || trimmed == ";" {
        record_skip(
            report,
            on_event,
            kind,
            name,
            "empty DDL returned by server".into(),
        );
        return Ok(None);
    }

    enc.write_str(&format!("-- {}: {name}\n", kind.key()))?;
    if config.include_drop
        && let Some(drop_sql) = dialect.drop_if_exists_sql(scope, kind, name)
    {
        enc.write_str(&drop_sql)?;
        enc.write_str(";\n")?;
    }
    let formatted = format_ddl_block(trimmed, kind, dialect);
    enc.write_str(&formatted)?;
    enc.write_str("\n")?;
    report.objects_dumped += 1;
    Ok(Some(deferred))
}

/// Streams batched `INSERT INTO` SQL statements for `table` via `on_statement`.
/// Returns the number of rows emitted.
#[allow(clippy::too_many_arguments)]
pub async fn generate_table_inserts<F>(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
    batch_rows: u64,
    extended_insert: bool,
    max_insert_bytes: usize,
    override_identity: bool,
    cancel: &AtomicBool,
    mut on_statement: F,
) -> Result<u64, TransferError>
where
    F: FnMut(String) -> Result<(), TransferError> + Send,
{
    let columns = rel.table_columns(scope, table).await.map_err(|err| {
        TransferError::Io(std::io::Error::other(format!(
            "failed to read columns for table {table}: {err}"
        )))
    })?;
    if columns.is_empty() {
        return Ok(0);
    }

    let pk_order: String = columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| dialect.quote_ident(&c.name))
        .collect::<Vec<_>>()
        .join(", ");
    let order_by = if pk_order.is_empty() {
        dialect.quote_ident(&columns[0].name)
    } else {
        pk_order
    };

    let target = dump_table_target(scope, table, dialect);
    let col_list = format!(
        " ({})",
        columns
            .iter()
            .map(|c| dialect.quote_ident(&c.name))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let override_clause = if override_identity {
        dialect
            .identity_values_override_sql()
            .map(|s| format!(" {s}"))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let use_extended = extended_insert && dialect.features().supports_extended_insert;
    let max_stmt_bytes = max_insert_bytes.max(1024);
    let page_limit = batch_rows.max(1);

    let mut offset = 0u64;
    let mut table_rows = 0u64;
    let mut stmt_buf = String::with_capacity(4096);
    let mut rows_in_stmt = 0usize;

    loop {
        check_cancel(cancel)?;
        let rows = rel
            .read_export_batch(scope, table, &order_by, page_limit, offset)
            .await
            .map_err(|err| {
                TransferError::Io(std::io::Error::other(format!(
                    "failed to read rows from table {table}: {err}"
                )))
            })?;
        if rows.is_empty() {
            break;
        }
        let fetched = rows.len() as u64;

        for row in rows {
            check_cancel(cancel)?;
            let mut tuple = String::with_capacity(128);
            tuple.push('(');
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    tuple.push_str(", ");
                }
                let lit = format_dump_value(cell, dialect)?;
                tuple.push_str(&lit);
            }
            tuple.push(')');

            let prefix_cols = if row.len() == columns.len() {
                col_list.as_str()
            } else {
                ""
            };
            let ov = if prefix_cols.is_empty() {
                ""
            } else {
                override_clause.as_str()
            };

            if !use_extended {
                on_statement(format!(
                    "INSERT INTO {target}{prefix_cols}{ov} VALUES {tuple};"
                ))?;
            } else {
                if rows_in_stmt > 0 && stmt_buf.len() + tuple.len() + 6 > max_stmt_bytes {
                    stmt_buf.push(';');
                    on_statement(std::mem::take(&mut stmt_buf))?;
                    rows_in_stmt = 0;
                }
                if rows_in_stmt == 0 {
                    stmt_buf.push_str("INSERT INTO ");
                    stmt_buf.push_str(&target);
                    stmt_buf.push_str(prefix_cols);
                    stmt_buf.push_str(ov);
                    stmt_buf.push_str(" VALUES ");
                } else {
                    stmt_buf.push_str(",\n  ");
                }
                stmt_buf.push_str(&tuple);
                rows_in_stmt += 1;
            }

            table_rows += 1;
        }

        if fetched < page_limit {
            break;
        }
        offset += fetched;
    }

    if rows_in_stmt > 0 {
        stmt_buf.push(';');
        on_statement(stmt_buf)?;
    }

    Ok(table_rows)
}

#[allow(clippy::too_many_arguments)]
async fn dump_table_data(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
    config: &DumpSqlConfig,
    cancel: &AtomicBool,
    enc: &mut DumpSink<'_>,
    report: &mut DumpSqlReport,
    on_event: &mut (dyn FnMut(DumpSqlEvent) + Send),
) -> Result<(), TransferError> {
    let mut tx_started = false;
    let table_rows = generate_table_inserts(
        rel,
        dialect,
        scope,
        table,
        config.batch_rows,
        config.extended_insert,
        config.max_insert_bytes,
        false,
        cancel,
        |stmt| {
            if !tx_started {
                enc.write_str(&format!("-- Data for table: {table}\n"))?;
                if config.wrap_table_tx {
                    enc.write_str(dialect.begin_transaction())?;
                    enc.write_str(";\n")?;
                    tx_started = true;
                }
            }
            enc.write_str(&stmt)?;
            enc.write_str("\n")
        },
    )
    .await?;

    report.rows_written += table_rows;

    if tx_started {
        enc.write_str("COMMIT;\n\n")?;
    } else if table_rows > 0 {
        enc.write_str("\n")?;
    }

    if table_rows > 0 {
        on_event(DumpSqlEvent::LogLine(format!(
            "Dumped {table_rows} rows from table {table}."
        )));
    }
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), TransferError> {
    if cancel.load(Ordering::Acquire) {
        Err(TransferError::Cancelled)
    } else {
        Ok(())
    }
}

fn record_skip(
    report: &mut DumpSqlReport,
    on_event: &mut (dyn FnMut(DumpSqlEvent) + Send),
    kind: ObjectKind,
    name: &str,
    reason: String,
) {
    on_event(DumpSqlEvent::LogLine(format!(
        "Skipped {} `{name}`: {reason}",
        kind.key()
    )));
    on_event(DumpSqlEvent::SkippedObject {
        kind,
        name: name.to_string(),
        reason: reason.clone(),
    });
    report.skipped.push((kind, name.to_string(), reason));
}

fn emit_progress(
    on_event: &mut (dyn FnMut(DumpSqlEvent) + Send),
    objects_done: usize,
    objects_total: usize,
    report: &DumpSqlReport,
    bytes_written: u64,
    current_object: &str,
) {
    on_event(DumpSqlEvent::Progress {
        objects_done,
        objects_total,
        rows_written: report.rows_written,
        bytes_written,
        current_object: current_object.to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{RunSqlConfig, execute_sql_file};
    use naviduck_db::{ConnectParams, Driver, Secrets};
    use naviduck_model::connection::Connection;
    use naviduck_mysql::MysqlDialect;
    use naviduck_oracle::OracleDialect;
    use naviduck_postgres::PostgresDialect;
    use naviduck_sqlite::SqliteDriver;
    use std::sync::atomic::AtomicU64;

    fn temp_path(name: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join("naviduck-dump-tests");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!(
            "{}-{}-{name}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }

    async fn open_sqlite(path: &std::path::Path) -> (SharedSession, Arc<dyn Dialect>) {
        if !path.exists() {
            std::fs::File::create(path).unwrap();
        }
        let mut conn = Connection::new("sqlite");
        conn.name = "dump-test".into();
        conn.general.file = Some(path.to_string_lossy().into());
        conn.general.database = Some("main".into());
        let driver = SqliteDriver::default();
        let dialect = driver.info().dialect.clone().unwrap();
        let params = ConnectParams::from_connection(&conn, Secrets::default(), driver.info());
        let session = driver.connect(params).await.unwrap();
        (Arc::new(tokio::sync::Mutex::new(Some(session))), dialect)
    }

    #[test]
    fn topo_sort_orders_parents_before_children_and_detects_cycles() {
        let tables = vec![
            "orders".into(),
            "order_items".into(),
            "customers".into(),
            "self_ref".into(),
        ];
        let mut deps = HashMap::new();
        deps.insert("orders".into(), vec!["customers".into()]);
        deps.insert("order_items".into(), vec!["orders".into()]);
        deps.insert("self_ref".into(), vec!["self_ref".into()]);

        let (ordered, cyclic) = topo_sort_tables(&tables, &deps);
        assert!(cyclic.is_empty());
        let pos = |name: &str| ordered.iter().position(|t| t == name).unwrap();
        assert!(pos("customers") < pos("orders"));
        assert!(pos("orders") < pos("order_items"));

        // Cyclic graph: a -> b -> a
        let cyc_tables = vec!["a".into(), "b".into(), "root".into()];
        let mut cyc_deps = HashMap::new();
        cyc_deps.insert("a".into(), vec!["b".into(), "root".into()]);
        cyc_deps.insert("b".into(), vec!["a".into()]);
        let (ordered2, cyclic2) = topo_sort_tables(&cyc_tables, &cyc_deps);
        assert_eq!(ordered2[0], "root");
        assert_eq!(cyclic2, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn format_dump_value_handles_blob_precision_nul_and_oracle_limit() {
        let pg = PostgresDialect;
        assert_eq!(
            format_dump_value(&ExportValue::Bytes(vec![0xDE, 0xAD]), &pg).unwrap(),
            "'\\xDEAD'::bytea"
        );
        assert_eq!(
            format_dump_value(
                &ExportValue::Numeric("12345678901234567890.123456".into()),
                &pg
            )
            .unwrap(),
            "12345678901234567890.123456"
        );
        assert_eq!(
            format_dump_value(&ExportValue::Numeric("1.5e-10".into()), &pg).unwrap(),
            "1.5e-10"
        );
        assert!(format_dump_value(&ExportValue::Text("a\0b".into()), &pg).is_err());

        let ora = OracleDialect;
        assert_eq!(
            format_dump_value(&ExportValue::Bytes(vec![0x01, 0x02]), &ora).unwrap(),
            "HEXTORAW('0102')"
        );
        assert!(format_dump_value(&ExportValue::Bytes(vec![0xAA; 2001]), &ora).is_err());
    }

    #[test]
    fn format_ddl_block_wraps_mysql_routines_with_delimiter() {
        let my = MysqlDialect;
        let out = format_ddl_block(
            "CREATE TRIGGER trg AFTER INSERT ON t FOR EACH ROW BEGIN INSERT INTO log VALUES (NEW.id); END;",
            ObjectKind::Trigger,
            &my,
        );
        assert!(out.starts_with("DELIMITER ;;\n"));
        assert!(out.contains("END;;\nDELIMITER ;\n"));
    }

    #[test]
    fn sqlite_dump_and_replay_round_trip_preserves_fk_views_triggers_blob_and_cjk() {
        let src_db = temp_path("src.db");
        let dst_db = temp_path("dst.db");
        let dump_file = temp_path("backup.sql");

        naviduck_db::runtime::runtime().block_on(async {
            let (src_session, dialect) = open_sqlite(&src_db).await;
            sessions::run_on(src_session.clone(), |rel| {
                async move {
                    rel.execute("PRAGMA foreign_keys = ON").await?;
                    rel.execute(
                        "CREATE TABLE z_users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, avatar BLOB, balance REAL)",
                    )
                    .await?;
                    rel.execute(
                        "CREATE TABLE a_orders (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES z_users(id), note TEXT)",
                    )
                    .await?;
                    rel.execute("CREATE INDEX idx_orders_user ON a_orders(user_id)")
                        .await?;
                    rel.execute(
                        "CREATE VIEW v_user_orders AS SELECT u.name, o.note FROM z_users u JOIN a_orders o ON o.user_id = u.id",
                    )
                    .await?;
                    rel.execute("CREATE TABLE audit_log (id INTEGER PRIMARY KEY AUTOINCREMENT, msg TEXT)")
                        .await?;
                    rel.execute(
                        "CREATE TRIGGER trg_orders_ins AFTER INSERT ON a_orders BEGIN INSERT INTO audit_log(msg) VALUES (NEW.note); END",
                    )
                    .await?;
                    rel.execute(
                        "INSERT INTO z_users (id, name, avatar, balance) VALUES (1, '张''三\n测试', X'00FFDEADBEAF', 12345.67)",
                    )
                    .await?;
                    rel.execute(
                        "INSERT INTO z_users (id, name, avatar, balance) VALUES (2, 'Alice', X'', NULL)",
                    )
                    .await?;
                    rel.execute("INSERT INTO a_orders (id, user_id, note) VALUES (10, 1, '首单')")
                        .await?;
                    Ok(())
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();

            let scope = Scope::new("c1", "main", None);
            let mut config = DumpSqlConfig::new(scope.clone(), dump_file.clone(), DumpMode::StructureAndData);
            config.server_version = "SQLite 3".into();
            let report = dump_sql_file(
                src_session.clone(),
                dialect.clone(),
                config,
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;

            assert!(report.fatal_error.is_none(), "dump failed: {:?}", report.fatal_error);
            assert!(!report.cancelled);
            assert_eq!(report.tables_dumped, 3);
            assert!(report.rows_written >= 4);

            // Verify z_users appears before a_orders in dumped SQL despite alphabetical order.
            let sql_text = std::fs::read_to_string(&dump_file).unwrap();
            let pos_users = sql_text.find("-- table: z_users").unwrap();
            let pos_orders = sql_text.find("-- table: a_orders").unwrap();
            assert!(pos_users < pos_orders, "parent table must precede child table");
            assert!(sql_text.contains("X'00FFDEADBEAF'"), "lossless BLOB hex literal expected");
            assert!(!sql_text.contains("sqlite_sequence"), "system tables must be excluded");

            // Replay into a brand-new empty SQLite database using F-QRY-015 runner!
            let (dst_session, dst_dialect) = open_sqlite(&dst_db).await;
            let run_report = execute_sql_file(
                dst_session.clone(),
                dst_dialect,
                RunSqlConfig {
                    path: dump_file.clone(),
                    ..Default::default()
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert_eq!(run_report.error_count, 0, "replay errors: {:?}", run_report.fatal_error);
            assert!(run_report.fatal_error.is_none());

            // Verify lossless BLOB, CJK text, NULLs, view, and trigger on replayed DB!
            let rows = sessions::run_on(dst_session.clone(), |rel| {
                async move {
                    let s = Scope::new("c2", "main", None);
                    let users = rel.read_export_batch(&s, "z_users", "\"id\"", 10, 0).await?;
                    let view_rows = rel.execute("SELECT name, note FROM v_user_orders").await?;
                    let triggers = rel.list_objects(&s, ObjectKind::Trigger).await?;
                    Ok((users, view_rows, triggers))
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();

            assert_eq!(rows.0.len(), 2);
            assert_eq!(
                rows.0[0],
                vec![
                    ExportValue::Int(1),
                    ExportValue::Text("张'三\n测试".into()),
                    ExportValue::Bytes(vec![0x00, 0xFF, 0xDE, 0xAD, 0xBE, 0xAF]),
                    ExportValue::Numeric("12345.67".into()),
                ]
            );
            assert_eq!(
                rows.0[1],
                vec![
                    ExportValue::Int(2),
                    ExportValue::Text("Alice".into()),
                    ExportValue::Bytes(vec![]),
                    ExportValue::Null,
                ]
            );
            assert_eq!(rows.1[0].rows.len(), 1);
            assert_eq!(rows.1[0].rows[0][1].as_deref(), Some("首单"));
            assert!(rows.2.iter().any(|t| t.name == "trg_orders_ins"));
        });

        let _ = std::fs::remove_file(&src_db);
        let _ = std::fs::remove_file(&dst_db);
        let _ = std::fs::remove_file(&dump_file);
    }
}
