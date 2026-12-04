//! Streaming 8-step Import Wizard execution engine (`F-IO-001`).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies. Implements:
//! - Automatic `CREATE TABLE` when `is_new` is set (halts that table cleanly on failure);
//! - All 6 Navicat import modes: `Append`, `Update`, `AppendOrUpdate`, `AppendWithoutUpdate`,
//!   `Delete`, and `Copy`;
//! - Dialect capability dispatch (native `ON DUPLICATE KEY` / `ON CONFLICT` / `KeyProbe`
//!   fallback, extended multi-row `INSERT` sizing, `SAVEPOINT` recovery under
//!   `errors_abort_transaction`, and safe FK checks);
//! - Never silently replays `outcome_unknown` or lost sessions.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::{CancelHandle, Relational};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    DataFormatOptions, FieldMapping, ImportAdvancedOptions, ImportMode, ImportStats, TableMapping,
    TransferError,
};
use naviduck_session::sessions::{self, SharedSession};
use naviduck_sql::dialect::{Dialect, ImportColumnDef, InsertIgnoreStrategy, UpsertStrategy};

use crate::codec::value_format::parse_import_cell;
use crate::dump::format_dump_value;

use super::PipelineImportSource;

pub struct ImportTableJob {
    pub mapping: TableMapping,
    pub fields: Vec<FieldMapping>,
    pub source: Box<dyn PipelineImportSource>,
}

pub struct ImportWizardConfig {
    pub scope: Scope,
    pub jobs: Vec<ImportTableJob>,
    pub mode: ImportMode,
    pub advanced: ImportAdvancedOptions,
    pub data_format: DataFormatOptions,
}

#[derive(Clone, Debug)]
pub enum ImportWizardEvent {
    Progress {
        stats: ImportStats,
        current_table: String,
    },
    LogLine(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportWizardReport {
    pub stats: ImportStats,
    pub cancelled: bool,
    pub outcome_unknown: bool,
    pub fatal_error: Option<String>,
    pub wrote_any_sql: bool,
}

enum SqlOutcome {
    Ok(u64),
    RowError(String),
    Fatal(String, bool), // (msg, outcome_unknown)
}

/// Executes the 8-step Import Wizard pipeline on a dedicated write session.
pub async fn run_import_wizard<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    config: ImportWizardConfig,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> ImportWizardReport
where
    F: FnMut(ImportWizardEvent) + Send + 'static,
{
    let started = std::time::Instant::now();
    let mut report = ImportWizardReport::default();
    let total_tables = config.jobs.len();
    report.stats.tables_total = total_tables;

    if total_tables == 0 {
        return report;
    }

    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    let mode = config.mode;
    let adv = config.advanced;
    let data_fmt = config.data_format;
    let scope = config.scope;
    let jobs = config.jobs;

    let cancel_c = cancel.clone();
    let exec_res = sessions::run_on(session.clone(), move |rel| {
        async move {
            let mut inner_report = ImportWizardReport::default();
            inner_report.stats.tables_total = jobs.len();

            sessions::prepare_database(rel, dialect.as_ref(), &scope.database).await?;
            if let Some(schema) = scope.schema.as_deref()
                && let Some(sql) = dialect.set_search_path_sql(schema)
            {
                let _ = rel.execute(&sql).await?;
            }

            let fk_pair = if adv.ignore_fk_checks {
                dialect.import_fk_check_sql()
            } else {
                None
            };
            if let Some((disable_fk, _)) = fk_pair {
                if let Err(err) = rel.execute(disable_fk).await {
                    on_event(ImportWizardEvent::LogLine(format!(
                        "WARNING: could not disable foreign keys: {err}"
                    )));
                } else {
                    inner_report.wrote_any_sql = true;
                }
            }

            for (idx, job) in jobs.into_iter().enumerate() {
                if cancel_c.load(Ordering::Relaxed) {
                    inner_report.cancelled = true;
                    break;
                }
                inner_report.stats.elapsed_ms = started.elapsed().as_millis() as u64;
                on_event(ImportWizardEvent::Progress {
                    stats: inner_report.stats.clone(),
                    current_table: job.mapping.target_table.clone(),
                });

                let res = import_single_table(
                    rel,
                    dialect.as_ref(),
                    &scope,
                    job,
                    mode,
                    &adv,
                    &data_fmt,
                    &cancel_c,
                    &mut inner_report,
                    &mut on_event,
                )
                .await;

                if let Err(fatal) = res {
                    if fatal.is_cancelled() {
                        inner_report.cancelled = true;
                    } else {
                        inner_report.fatal_error = Some(fatal.to_string());
                    }
                    break;
                }

                inner_report.stats.tables_done = idx + 1;
                inner_report.stats.elapsed_ms = started.elapsed().as_millis() as u64;
                on_event(ImportWizardEvent::Progress {
                    stats: inner_report.stats.clone(),
                    current_table: String::new(),
                });

                if inner_report.cancelled || inner_report.fatal_error.is_some() {
                    break;
                }
            }

            if let Some((_, enable_fk)) = fk_pair
                && !inner_report.outcome_unknown
            {
                let _ = rel.execute(enable_fk).await;
            }
            inner_report.stats.elapsed_ms = started.elapsed().as_millis() as u64;
            Ok(inner_report)
        }
        .boxed()
    })
    .await;

    match exec_res {
        Ok(Ok(r)) => report = r,
        Ok(Err(err)) => {
            report.outcome_unknown = err.is_outcome_unknown();
            report.fatal_error = Some(err.to_string());
        }
        Err(join_err) => {
            report.fatal_error = Some(join_err.to_string());
        }
    }

    *cancel_slot.lock().expect("cancel mutex") = None;
    if let Some(raw) = session.lock().await.take() {
        let _ = raw.close().await;
    }
    report
}

#[allow(clippy::too_many_arguments)]
async fn import_single_table(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    scope: &Scope,
    mut job: ImportTableJob,
    mode: ImportMode,
    adv: &ImportAdvancedOptions,
    data_fmt: &DataFormatOptions,
    cancel: &AtomicBool,
    report: &mut ImportWizardReport,
    on_event: &mut (dyn FnMut(ImportWizardEvent) + Send),
) -> Result<(), TransferError> {
    let table = job.mapping.target_table.trim().to_string();
    if table.is_empty() {
        return Err(TransferError::InvalidOption(
            "target table name cannot be empty".into(),
        ));
    }

    let active_fields: Vec<FieldMapping> = job
        .fields
        .iter()
        .filter(|f| f.included && !f.target_name.trim().is_empty())
        .cloned()
        .collect();
    if active_fields.is_empty() {
        return Err(TransferError::InvalidOption(format!(
            "no mapped columns selected for target table '{table}'"
        )));
    }
    let key_cols: Vec<String> = active_fields
        .iter()
        .filter(|f| f.primary_key)
        .map(|f| f.target_name.clone())
        .collect();
    if mode.requires_match_keys() && key_cols.is_empty() {
        return Err(TransferError::InvalidOption(format!(
            "import mode '{}' requires at least one primary/match key column on '{table}'",
            mode.key()
        )));
    }

    if job.mapping.is_new {
        let defs: Vec<ImportColumnDef> = active_fields
            .iter()
            .map(|f| ImportColumnDef {
                name: f.target_name.clone(),
                sql_type: f.target_type.clone(),
                length: f.length,
                scale: f.scale,
                nullable: f.nullable,
                primary_key: f.primary_key,
            })
            .collect();
        let ddl = dialect.create_table_sql(scope, &table, &defs);
        on_event(ImportWizardEvent::LogLine(format!(
            "Creating table {table}..."
        )));
        report.wrote_any_sql = true;
        if let Err(err) = rel.execute(&ddl).await {
            let msg = format!("CREATE TABLE '{table}' failed: {err}");
            on_event(ImportWizardEvent::LogLine(format!("ERROR: {msg}")));
            report.stats.errors += 1;
            if !adv.continue_on_error || err.is_session_lost() {
                report.outcome_unknown = err.is_outcome_unknown();
                return Err(TransferError::InvalidOption(msg));
            }
            return Ok(());
        }
    }

    // Stream all chunks from source into memory batches cleanly, stopping immediately on cancel.
    let mut chunks: Vec<Vec<Vec<Option<String>>>> = Vec::new();
    job.source.stream_rows(500, cancel, &mut |batch| {
        chunks.push(batch.to_vec());
        Ok(())
    })?;

    let target_qualified = dialect.qualified(scope, &table);
    let target_col_names: Vec<String> = active_fields
        .iter()
        .map(|f| f.target_name.clone())
        .collect();
    let quoted_col_list = target_col_names
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");

    let wrap_tx = !adv.continue_on_error || dialect.features().errors_abort_transaction;
    let use_savepoints = adv.continue_on_error && dialect.features().errors_abort_transaction;
    if wrap_tx {
        report.wrote_any_sql = true;
        if let Err(err) = rel.execute(dialect.begin_transaction()).await {
            report.outcome_unknown = err.is_outcome_unknown();
            return Err(TransferError::InvalidOption(format!(
                "failed to begin transaction for '{table}': {err}"
            )));
        }
    }

    if mode == ImportMode::Copy {
        report.wrote_any_sql = true;
        let del_sql = format!("DELETE FROM {target_qualified}");
        if let Err(err) = rel.execute(&del_sql).await {
            let unknown = err.is_outcome_unknown();
            if wrap_tx && !err.is_session_lost() {
                let _ = rel.execute("ROLLBACK").await;
            }
            report.outcome_unknown = unknown;
            return Err(TransferError::InvalidOption(format!(
                "failed to clear '{table}' for Copy mode: {err}"
            )));
        }
    }

    let max_stmt_bytes = adv.max_statement_kb.max(16) * 1024;
    let use_extended = adv.extended_insert
        && dialect.features().supports_extended_insert
        && !adv.continue_on_error;

    let mut sp_seq = 0u64;
    for chunk in chunks {
        if cancel.load(Ordering::Relaxed) {
            if wrap_tx {
                let _ = rel.execute("ROLLBACK").await;
            }
            return Err(TransferError::Cancelled);
        }

        // Convert raw strings to formatted SQL literals for each active mapped field.
        let mut formatted_rows: Vec<Vec<String>> = Vec::with_capacity(chunk.len());
        for row in &chunk {
            report.stats.processed += 1;
            let mut tuple = Vec::with_capacity(active_fields.len());
            let mut row_failed = false;
            for f in &active_fields {
                let raw = row.get(f.source_index).and_then(|c| c.as_deref());
                let val = match parse_import_cell(
                    raw,
                    &f.target_type,
                    data_fmt,
                    adv.null_for_empty_string,
                )
                .and_then(|ev| format_dump_value(&ev, dialect))
                {
                    Ok(lit) => lit,
                    Err(err) => {
                        report.stats.errors += 1;
                        on_event(ImportWizardEvent::LogLine(format!(
                            "ERROR [{table} / row {}]: {err}",
                            report.stats.processed
                        )));
                        row_failed = true;
                        if !adv.continue_on_error {
                            if wrap_tx {
                                let _ = rel.execute("ROLLBACK").await;
                            }
                            return Err(err);
                        }
                        break;
                    }
                };
                tuple.push(val);
            }
            if !row_failed {
                formatted_rows.push(tuple);
            }
        }
        if formatted_rows.is_empty() {
            continue;
        }

        match mode {
            ImportMode::Append | ImportMode::Copy => {
                if use_extended {
                    let mut idx = 0usize;
                    while idx < formatted_rows.len() {
                        let mut sql =
                            format!("INSERT INTO {target_qualified} ({quoted_col_list}) VALUES ");
                        let mut batch_count = 0usize;
                        while idx < formatted_rows.len() {
                            let tuple = format!("({})", formatted_rows[idx].join(", "));
                            if batch_count > 0 && sql.len() + tuple.len() + 2 > max_stmt_bytes {
                                break;
                            }
                            if batch_count > 0 {
                                sql.push_str(", ");
                            }
                            sql.push_str(&tuple);
                            batch_count += 1;
                            idx += 1;
                        }
                        report.wrote_any_sql = true;
                        match exec_with_guard(rel, dialect, &sql, use_savepoints, &mut sp_seq).await
                        {
                            SqlOutcome::Ok(_) => report.stats.added += batch_count as u64,
                            SqlOutcome::RowError(msg) => {
                                report.stats.errors += batch_count as u64;
                                on_event(ImportWizardEvent::LogLine(format!(
                                    "ERROR [{table}]: {msg}"
                                )));
                                if !adv.continue_on_error {
                                    if wrap_tx {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                            }
                            SqlOutcome::Fatal(msg, unknown) => {
                                report.stats.errors += 1;
                                report.outcome_unknown = unknown;
                                if wrap_tx && !unknown {
                                    let _ = rel.execute("ROLLBACK").await;
                                }
                                return Err(TransferError::InvalidOption(msg));
                            }
                        }
                    }
                } else {
                    for tuple in &formatted_rows {
                        let sql = format!(
                            "INSERT INTO {target_qualified} ({quoted_col_list}) VALUES ({})",
                            tuple.join(", ")
                        );
                        report.wrote_any_sql = true;
                        match exec_with_guard(rel, dialect, &sql, use_savepoints, &mut sp_seq).await
                        {
                            SqlOutcome::Ok(_) => report.stats.added += 1,
                            SqlOutcome::RowError(msg) => {
                                report.stats.errors += 1;
                                on_event(ImportWizardEvent::LogLine(format!(
                                    "ERROR [{table}]: {msg}"
                                )));
                                if !adv.continue_on_error {
                                    if wrap_tx {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                            }
                            SqlOutcome::Fatal(msg, unknown) => {
                                report.stats.errors += 1;
                                report.outcome_unknown = unknown;
                                if wrap_tx && !unknown {
                                    let _ = rel.execute("ROLLBACK").await;
                                }
                                return Err(TransferError::InvalidOption(msg));
                            }
                        }
                    }
                }
            }
            ImportMode::Update => {
                for tuple in &formatted_rows {
                    let Some(sql) = build_update_sql(
                        dialect,
                        &target_qualified,
                        &target_col_names,
                        &key_cols,
                        tuple,
                    ) else {
                        continue;
                    };
                    report.wrote_any_sql = true;
                    match exec_with_guard(rel, dialect, &sql, use_savepoints, &mut sp_seq).await {
                        SqlOutcome::Ok(affected) => report.stats.updated += affected,
                        SqlOutcome::RowError(msg) => {
                            report.stats.errors += 1;
                            on_event(ImportWizardEvent::LogLine(format!(
                                "ERROR [{table}]: {msg}"
                            )));
                            if !adv.continue_on_error {
                                if wrap_tx {
                                    let _ = rel.execute("ROLLBACK").await;
                                }
                                return Err(TransferError::InvalidOption(msg));
                            }
                        }
                        SqlOutcome::Fatal(msg, unknown) => {
                            report.stats.errors += 1;
                            report.outcome_unknown = unknown;
                            if wrap_tx && !unknown {
                                let _ = rel.execute("ROLLBACK").await;
                            }
                            return Err(TransferError::InvalidOption(msg));
                        }
                    }
                }
            }
            ImportMode::AppendOrUpdate => {
                if dialect.upsert_strategy() != UpsertStrategy::KeyProbe && use_extended {
                    let mut idx = 0usize;
                    while idx < formatted_rows.len() {
                        let mut chunk_tuples = Vec::new();
                        let mut approx_bytes = 128usize;
                        while idx < formatted_rows.len() {
                            let row_len: usize =
                                formatted_rows[idx].iter().map(|s| s.len() + 2).sum();
                            if !chunk_tuples.is_empty() && approx_bytes + row_len > max_stmt_bytes {
                                break;
                            }
                            approx_bytes += row_len;
                            chunk_tuples.push(formatted_rows[idx].clone());
                            idx += 1;
                        }
                        let sql = dialect
                            .upsert_batch_sql(
                                scope,
                                &table,
                                &target_col_names,
                                &key_cols,
                                &chunk_tuples,
                            )
                            .expect("non-KeyProbe dialect builds upsert SQL");
                        report.wrote_any_sql = true;
                        match exec_with_guard(rel, dialect, &sql, use_savepoints, &mut sp_seq).await
                        {
                            SqlOutcome::Ok(_) => report.stats.added += chunk_tuples.len() as u64,
                            SqlOutcome::RowError(msg) => {
                                report.stats.errors += chunk_tuples.len() as u64;
                                on_event(ImportWizardEvent::LogLine(format!(
                                    "ERROR [{table}]: {msg}"
                                )));
                                if !adv.continue_on_error {
                                    if wrap_tx {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                            }
                            SqlOutcome::Fatal(msg, unknown) => {
                                report.stats.errors += 1;
                                report.outcome_unknown = unknown;
                                if wrap_tx && !unknown {
                                    let _ = rel.execute("ROLLBACK").await;
                                }
                                return Err(TransferError::InvalidOption(msg));
                            }
                        }
                    }
                } else {
                    for tuple in &formatted_rows {
                        let where_clause =
                            build_where_clause(dialect, &target_col_names, &key_cols, tuple);
                        let probe_sql =
                            format!("SELECT 1 FROM {target_qualified} WHERE {where_clause}");
                        report.wrote_any_sql = true;
                        let exists = match probe_row_exists(
                            rel,
                            dialect,
                            &probe_sql,
                            use_savepoints,
                            &mut sp_seq,
                        )
                        .await
                        {
                            Ok(found) => found,
                            Err((msg, unknown)) => {
                                report.stats.errors += 1;
                                on_event(ImportWizardEvent::LogLine(format!(
                                    "ERROR [{table}]: {msg}"
                                )));
                                if unknown || !adv.continue_on_error {
                                    report.outcome_unknown = unknown;
                                    if wrap_tx && !unknown {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                                continue;
                            }
                        };
                        if exists {
                            if let Some(upd_sql) = build_update_sql(
                                dialect,
                                &target_qualified,
                                &target_col_names,
                                &key_cols,
                                tuple,
                            ) {
                                match exec_with_guard(
                                    rel,
                                    dialect,
                                    &upd_sql,
                                    use_savepoints,
                                    &mut sp_seq,
                                )
                                .await
                                {
                                    SqlOutcome::Ok(_) => report.stats.updated += 1,
                                    SqlOutcome::RowError(msg) => {
                                        report.stats.errors += 1;
                                        on_event(ImportWizardEvent::LogLine(format!(
                                            "ERROR [{table}]: {msg}"
                                        )));
                                        if !adv.continue_on_error {
                                            if wrap_tx {
                                                let _ = rel.execute("ROLLBACK").await;
                                            }
                                            return Err(TransferError::InvalidOption(msg));
                                        }
                                    }
                                    SqlOutcome::Fatal(msg, unknown) => {
                                        report.stats.errors += 1;
                                        report.outcome_unknown = unknown;
                                        if wrap_tx && !unknown {
                                            let _ = rel.execute("ROLLBACK").await;
                                        }
                                        return Err(TransferError::InvalidOption(msg));
                                    }
                                }
                            }
                        } else {
                            let ins_sql = format!(
                                "INSERT INTO {target_qualified} ({quoted_col_list}) VALUES ({})",
                                tuple.join(", ")
                            );
                            match exec_with_guard(
                                rel,
                                dialect,
                                &ins_sql,
                                use_savepoints,
                                &mut sp_seq,
                            )
                            .await
                            {
                                SqlOutcome::Ok(_) => report.stats.added += 1,
                                SqlOutcome::RowError(msg) => {
                                    report.stats.errors += 1;
                                    on_event(ImportWizardEvent::LogLine(format!(
                                        "ERROR [{table}]: {msg}"
                                    )));
                                    if !adv.continue_on_error {
                                        if wrap_tx {
                                            let _ = rel.execute("ROLLBACK").await;
                                        }
                                        return Err(TransferError::InvalidOption(msg));
                                    }
                                }
                                SqlOutcome::Fatal(msg, unknown) => {
                                    report.stats.errors += 1;
                                    report.outcome_unknown = unknown;
                                    if wrap_tx && !unknown {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                            }
                        }
                    }
                }
            }
            ImportMode::AppendWithoutUpdate => {
                if dialect.insert_ignore_strategy() != InsertIgnoreStrategy::KeyProbe
                    && use_extended
                {
                    let mut idx = 0usize;
                    while idx < formatted_rows.len() {
                        let mut chunk_tuples = Vec::new();
                        let mut approx_bytes = 128usize;
                        while idx < formatted_rows.len() {
                            let row_len: usize =
                                formatted_rows[idx].iter().map(|s| s.len() + 2).sum();
                            if !chunk_tuples.is_empty() && approx_bytes + row_len > max_stmt_bytes {
                                break;
                            }
                            approx_bytes += row_len;
                            chunk_tuples.push(formatted_rows[idx].clone());
                            idx += 1;
                        }
                        let sql = dialect
                            .insert_ignore_batch_sql(
                                scope,
                                &table,
                                &target_col_names,
                                &key_cols,
                                &chunk_tuples,
                            )
                            .expect("non-KeyProbe dialect builds insert-ignore SQL");
                        report.wrote_any_sql = true;
                        match exec_with_guard(rel, dialect, &sql, use_savepoints, &mut sp_seq).await
                        {
                            SqlOutcome::Ok(affected) => report.stats.added += affected,
                            SqlOutcome::RowError(msg) => {
                                report.stats.errors += chunk_tuples.len() as u64;
                                on_event(ImportWizardEvent::LogLine(format!(
                                    "ERROR [{table}]: {msg}"
                                )));
                                if !adv.continue_on_error {
                                    if wrap_tx {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                            }
                            SqlOutcome::Fatal(msg, unknown) => {
                                report.stats.errors += 1;
                                report.outcome_unknown = unknown;
                                if wrap_tx && !unknown {
                                    let _ = rel.execute("ROLLBACK").await;
                                }
                                return Err(TransferError::InvalidOption(msg));
                            }
                        }
                    }
                } else {
                    for tuple in &formatted_rows {
                        let where_clause =
                            build_where_clause(dialect, &target_col_names, &key_cols, tuple);
                        let probe_sql =
                            format!("SELECT 1 FROM {target_qualified} WHERE {where_clause}");
                        report.wrote_any_sql = true;
                        let exists = match probe_row_exists(
                            rel,
                            dialect,
                            &probe_sql,
                            use_savepoints,
                            &mut sp_seq,
                        )
                        .await
                        {
                            Ok(found) => found,
                            Err((msg, unknown)) => {
                                report.stats.errors += 1;
                                on_event(ImportWizardEvent::LogLine(format!(
                                    "ERROR [{table}]: {msg}"
                                )));
                                if unknown || !adv.continue_on_error {
                                    report.outcome_unknown = unknown;
                                    if wrap_tx && !unknown {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                                continue;
                            }
                        };
                        if !exists {
                            let ins_sql = format!(
                                "INSERT INTO {target_qualified} ({quoted_col_list}) VALUES ({})",
                                tuple.join(", ")
                            );
                            match exec_with_guard(
                                rel,
                                dialect,
                                &ins_sql,
                                use_savepoints,
                                &mut sp_seq,
                            )
                            .await
                            {
                                SqlOutcome::Ok(_) => report.stats.added += 1,
                                SqlOutcome::RowError(msg) => {
                                    report.stats.errors += 1;
                                    on_event(ImportWizardEvent::LogLine(format!(
                                        "ERROR [{table}]: {msg}"
                                    )));
                                    if !adv.continue_on_error {
                                        if wrap_tx {
                                            let _ = rel.execute("ROLLBACK").await;
                                        }
                                        return Err(TransferError::InvalidOption(msg));
                                    }
                                }
                                SqlOutcome::Fatal(msg, unknown) => {
                                    report.stats.errors += 1;
                                    report.outcome_unknown = unknown;
                                    if wrap_tx && !unknown {
                                        let _ = rel.execute("ROLLBACK").await;
                                    }
                                    return Err(TransferError::InvalidOption(msg));
                                }
                            }
                        }
                    }
                }
            }
            ImportMode::Delete => {
                for tuple in &formatted_rows {
                    let where_clause =
                        build_where_clause(dialect, &target_col_names, &key_cols, tuple);
                    let sql = format!("DELETE FROM {target_qualified} WHERE {where_clause}");
                    report.wrote_any_sql = true;
                    match exec_with_guard(rel, dialect, &sql, use_savepoints, &mut sp_seq).await {
                        SqlOutcome::Ok(affected) => report.stats.deleted += affected,
                        SqlOutcome::RowError(msg) => {
                            report.stats.errors += 1;
                            on_event(ImportWizardEvent::LogLine(format!(
                                "ERROR [{table}]: {msg}"
                            )));
                            if !adv.continue_on_error {
                                if wrap_tx {
                                    let _ = rel.execute("ROLLBACK").await;
                                }
                                return Err(TransferError::InvalidOption(msg));
                            }
                        }
                        SqlOutcome::Fatal(msg, unknown) => {
                            report.stats.errors += 1;
                            report.outcome_unknown = unknown;
                            if wrap_tx && !unknown {
                                let _ = rel.execute("ROLLBACK").await;
                            }
                            return Err(TransferError::InvalidOption(msg));
                        }
                    }
                }
            }
        }
    }

    if wrap_tx {
        rel.execute("COMMIT").await.map_err(|err| {
            report.outcome_unknown = err.is_outcome_unknown();
            TransferError::InvalidOption(format!("COMMIT failed on '{table}': {err}"))
        })?;
    }
    Ok(())
}

async fn exec_with_guard(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    sql: &str,
    use_savepoint: bool,
    sp_seq: &mut u64,
) -> SqlOutcome {
    let sp_name = if use_savepoint {
        *sp_seq += 1;
        let name = format!("nd_imp_sp_{}", *sp_seq);
        if let Err(err) = rel.execute(&dialect.savepoint_sql(&name)).await {
            return SqlOutcome::Fatal(err.to_string(), err.is_outcome_unknown());
        }
        Some(name)
    } else {
        None
    };

    match rel.execute(sql).await {
        Ok(sets) => {
            if let Some(name) = sp_name
                && let Some(rel_sql) = dialect.release_savepoint_sql(&name)
            {
                let _ = rel.execute(&rel_sql).await;
            }
            let affected: u64 = sets.iter().filter_map(|s| s.affected_rows).sum();
            SqlOutcome::Ok(affected)
        }
        Err(err) => {
            if err.is_session_lost() || err.is_outcome_unknown() {
                return SqlOutcome::Fatal(err.to_string(), err.is_outcome_unknown());
            }
            if let Some(name) = sp_name {
                let _ = rel.execute(&dialect.rollback_savepoint_sql(&name)).await;
                if let Some(rel_sql) = dialect.release_savepoint_sql(&name) {
                    let _ = rel.execute(&rel_sql).await;
                }
            }
            SqlOutcome::RowError(err.to_string())
        }
    }
}

async fn probe_row_exists(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    sql: &str,
    use_savepoint: bool,
    sp_seq: &mut u64,
) -> Result<bool, (String, bool)> {
    let sp_name = if use_savepoint {
        *sp_seq += 1;
        let name = format!("nd_imp_probe_{}", *sp_seq);
        if let Err(err) = rel.execute(&dialect.savepoint_sql(&name)).await {
            return Err((err.to_string(), err.is_outcome_unknown()));
        }
        Some(name)
    } else {
        None
    };

    match rel.execute(sql).await {
        Ok(sets) => {
            if let Some(name) = sp_name
                && let Some(rel_sql) = dialect.release_savepoint_sql(&name)
            {
                let _ = rel.execute(&rel_sql).await;
            }
            Ok(sets.first().is_some_and(|s| !s.rows.is_empty()))
        }
        Err(err) => {
            if err.is_session_lost() || err.is_outcome_unknown() {
                return Err((err.to_string(), err.is_outcome_unknown()));
            }
            if let Some(name) = sp_name {
                let _ = rel.execute(&dialect.rollback_savepoint_sql(&name)).await;
                if let Some(rel_sql) = dialect.release_savepoint_sql(&name) {
                    let _ = rel.execute(&rel_sql).await;
                }
            }
            Err((err.to_string(), false))
        }
    }
}

fn build_where_clause(
    dialect: &dyn Dialect,
    cols: &[String],
    keys: &[String],
    tuple: &[String],
) -> String {
    cols.iter()
        .enumerate()
        .filter(|(_, c)| keys.iter().any(|k| k == *c))
        .map(|(i, c)| {
            let lit = tuple.get(i).map_or("NULL", String::as_str);
            if lit == "NULL" {
                format!("{} IS NULL", dialect.quote_ident(c))
            } else {
                format!("{} = {lit}", dialect.quote_ident(c))
            }
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn build_update_sql(
    dialect: &dyn Dialect,
    target_qualified: &str,
    cols: &[String],
    keys: &[String],
    tuple: &[String],
) -> Option<String> {
    let sets: Vec<String> = cols
        .iter()
        .enumerate()
        .filter(|(_, c)| !keys.iter().any(|k| k == *c))
        .map(|(i, c)| {
            let lit = tuple.get(i).map_or("NULL", String::as_str);
            format!("{} = {lit}", dialect.quote_ident(c))
        })
        .collect();
    if sets.is_empty() {
        return None;
    }
    let where_clause = build_where_clause(dialect, cols, keys, tuple);
    Some(format!(
        "UPDATE {target_qualified} SET {} WHERE {where_clause}",
        sets.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::csv::{CsvFormat, DelimitedStreamExporter};
    use crate::encoding::TextEncoding;
    use crate::pipeline::export::{ExportWizardConfig, PauseController, run_export_wizard};
    use crate::pipeline::{ExporterOpener, PipelineExporter};
    use naviduck_app_state::registry::{StreamExporter, TransferFormat};
    use naviduck_db::{ConnectParams, connect};
    use naviduck_model::transfer::{
        CsvOptions, ExportColumn, ExportObjectKind, ExportSourceObject, ExportValue, FormatOptions,
        TransferStats,
    };
    use naviduck_sqlite::SqliteDriver;
    use std::path::Path;

    struct VecSource {
        rows: Vec<Vec<Option<String>>>,
    }

    impl PipelineImportSource for VecSource {
        fn stream_rows(
            &mut self,
            chunk_size: usize,
            cancel: &AtomicBool,
            on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
        ) -> Result<u64, TransferError> {
            let mut total = 0u64;
            for chunk in self.rows.chunks(chunk_size.max(1)) {
                if cancel.load(Ordering::Relaxed) {
                    return Err(TransferError::Cancelled);
                }
                on_chunk(chunk)?;
                total += chunk.len() as u64;
            }
            Ok(total)
        }
    }

    struct CsvPipelineAdapter {
        inner: DelimitedStreamExporter,
    }

    impl PipelineExporter for CsvPipelineAdapter {
        fn begin_object(
            &mut self,
            name: &str,
            columns: &[ExportColumn],
        ) -> Result<(), TransferError> {
            self.inner.begin_object(name, columns)
        }

        fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
            self.inner.write_rows(rows)
        }

        fn end_object(&mut self) -> Result<(), TransferError> {
            self.inner.end_object()
        }

        fn finish(self: Box<Self>) -> Result<TransferStats, TransferError> {
            Box::new(self.inner).finish()
        }
    }

    fn sqlite_fields() -> Vec<FieldMapping> {
        vec![
            FieldMapping {
                source_name: "id".into(),
                source_index: 0,
                target_name: "id".into(),
                target_type: "INTEGER".into(),
                length: None,
                scale: None,
                nullable: false,
                primary_key: true,
                included: true,
            },
            FieldMapping {
                source_name: "name".into(),
                source_index: 1,
                target_name: "name".into(),
                target_type: "TEXT".into(),
                length: None,
                scale: None,
                nullable: true,
                primary_key: false,
                included: true,
            },
        ]
    }

    #[test]
    fn sqlite_import_covers_new_table_all_six_modes_and_export_round_trip() {
        let dir = std::env::temp_dir().join(format!("naviduck-imp-pipe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");

        let drv = Arc::new(SqliteDriver::default());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let open_session = || {
                let drv = drv.clone();
                let db_path = db_path.clone();
                async move {
                    let s = connect(
                        drv,
                        ConnectParams {
                            file: Some(db_path),
                            create_new: true,
                            ..Default::default()
                        },
                    )
                    .await
                    .unwrap();
                    Arc::new(tokio::sync::Mutex::new(Some(s)))
                }
            };
            let scope = Scope::new("sqlite-test", "main", None);
            let dialect = open_session()
                .await
                .lock()
                .await
                .as_mut()
                .unwrap()
                .relational()
                .unwrap()
                .dialect();

            // 1. Append with is_new table creation
            let r1 = run_import_wizard(
                open_session().await,
                dialect.clone(),
                ImportWizardConfig {
                    scope: scope.clone(),
                    jobs: vec![ImportTableJob {
                        mapping: TableMapping {
                            target_table: "users".into(),
                            is_new: true,
                            selected: true,
                            ..Default::default()
                        },
                        fields: sqlite_fields(),
                        source: Box::new(VecSource {
                            rows: vec![
                                vec![Some("1".into()), Some("Alice".into())],
                                vec![Some("2".into()), Some("Bob".into())],
                            ],
                        }),
                    }],
                    mode: ImportMode::Append,
                    advanced: ImportAdvancedOptions::default(),
                    data_format: DataFormatOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert!(r1.fatal_error.is_none(), "{:?}", r1.fatal_error);
            assert_eq!(r1.stats.added, 2);

            // 2. AppendOrUpdate (Upsert): updates id=2, inserts id=3
            let r2 = run_import_wizard(
                open_session().await,
                dialect.clone(),
                ImportWizardConfig {
                    scope: scope.clone(),
                    jobs: vec![ImportTableJob {
                        mapping: TableMapping {
                            target_table: "users".into(),
                            is_new: false,
                            selected: true,
                            ..Default::default()
                        },
                        fields: sqlite_fields(),
                        source: Box::new(VecSource {
                            rows: vec![
                                vec![Some("2".into()), Some("Bobby".into())],
                                vec![Some("3".into()), Some("Carol".into())],
                            ],
                        }),
                    }],
                    mode: ImportMode::AppendOrUpdate,
                    advanced: ImportAdvancedOptions::default(),
                    data_format: DataFormatOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert!(r2.fatal_error.is_none(), "{:?}", r2.fatal_error);

            // 3. AppendWithoutUpdate: skips id=2 ("Ignored"), inserts id=4
            let r3 = run_import_wizard(
                open_session().await,
                dialect.clone(),
                ImportWizardConfig {
                    scope: scope.clone(),
                    jobs: vec![ImportTableJob {
                        mapping: TableMapping {
                            target_table: "users".into(),
                            is_new: false,
                            selected: true,
                            ..Default::default()
                        },
                        fields: sqlite_fields(),
                        source: Box::new(VecSource {
                            rows: vec![
                                vec![Some("2".into()), Some("SHOULD_NOT_OVERWRITE".into())],
                                vec![Some("4".into()), Some("Dave".into())],
                            ],
                        }),
                    }],
                    mode: ImportMode::AppendWithoutUpdate,
                    advanced: ImportAdvancedOptions::default(),
                    data_format: DataFormatOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert!(r3.fatal_error.is_none());

            // 4. Update only: updates id=1, ignores missing id=99
            let r4 = run_import_wizard(
                open_session().await,
                dialect.clone(),
                ImportWizardConfig {
                    scope: scope.clone(),
                    jobs: vec![ImportTableJob {
                        mapping: TableMapping {
                            target_table: "users".into(),
                            is_new: false,
                            selected: true,
                            ..Default::default()
                        },
                        fields: sqlite_fields(),
                        source: Box::new(VecSource {
                            rows: vec![
                                vec![Some("1".into()), Some("Alicia".into())],
                                vec![Some("99".into()), Some("Ghost".into())],
                            ],
                        }),
                    }],
                    mode: ImportMode::Update,
                    advanced: ImportAdvancedOptions::default(),
                    data_format: DataFormatOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert!(r4.fatal_error.is_none());

            // 5. Delete: removes id=3
            let r5 = run_import_wizard(
                open_session().await,
                dialect.clone(),
                ImportWizardConfig {
                    scope: scope.clone(),
                    jobs: vec![ImportTableJob {
                        mapping: TableMapping {
                            target_table: "users".into(),
                            is_new: false,
                            selected: true,
                            ..Default::default()
                        },
                        fields: sqlite_fields(),
                        source: Box::new(VecSource {
                            rows: vec![vec![Some("3".into()), Some("Carol".into())]],
                        }),
                    }],
                    mode: ImportMode::Delete,
                    advanced: ImportAdvancedOptions::default(),
                    data_format: DataFormatOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert!(r5.fatal_error.is_none());

            // Verify table contents before Copy & Export: (1, Alicia), (2, Bobby), (4, Dave)
            let check = open_session().await;
            let sets = sessions::run_on(check.clone(), |rel| {
                async move { rel.execute("SELECT id, name FROM users ORDER BY id").await }.boxed()
            })
            .await
            .unwrap()
            .unwrap();
            assert_eq!(
                sets[0].rows,
                vec![
                    vec![Some("1".into()), Some("Alicia".into())],
                    vec![Some("2".into()), Some("Bobby".into())],
                    vec![Some("4".into()), Some("Dave".into())],
                ]
            );
            let _ = check.lock().await.take();

            // 6. Export Wizard to CSV and verify file
            let export_dir = dir.join("out");
            let csv_opts = CsvOptions::default();
            let opener: ExporterOpener = Arc::new(move |p: &Path| {
                Ok(Box::new(CsvPipelineAdapter {
                    inner: DelimitedStreamExporter::open(
                        p,
                        csv_opts.clone(),
                        TextEncoding::Utf8,
                        false,
                    )?,
                }))
            });
            let exp_rep = run_export_wizard(
                open_session().await,
                dialect.clone(),
                ExportWizardConfig {
                    scope: scope.clone(),
                    objects: vec![ExportSourceObject {
                        kind: ExportObjectKind::Table,
                        name: "users".into(),
                        output_filename: "users.csv".into(),
                        selected: true,
                        all_fields: true,
                        selected_columns: Vec::new(),
                    }],
                    output_dir: export_dir.clone(),
                    same_file: false,
                    same_file_path: export_dir.join("all.csv"),
                    continue_on_error: false,
                    batch_rows: 2,
                },
                opener,
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                PauseController::new(),
                |_| {},
            )
            .await;
            assert!(exp_rep.fatal_error.is_none(), "{:?}", exp_rep.fatal_error);
            assert_eq!(exp_rep.rows_written, 3);
            let csv_text = std::fs::read_to_string(export_dir.join("users.csv")).unwrap();
            assert!(csv_text.contains("Alicia"));
            assert!(csv_text.contains("Bobby"));
            assert!(csv_text.contains("Dave"));

            // 7. Copy mode replaces table contents completely
            let r6 = run_import_wizard(
                open_session().await,
                dialect.clone(),
                ImportWizardConfig {
                    scope: scope.clone(),
                    jobs: vec![ImportTableJob {
                        mapping: TableMapping {
                            target_table: "users".into(),
                            is_new: false,
                            selected: true,
                            ..Default::default()
                        },
                        fields: sqlite_fields(),
                        source: Box::new(VecSource {
                            rows: vec![vec![Some("10".into()), Some("Fresh".into())]],
                        }),
                    }],
                    mode: ImportMode::Copy,
                    advanced: ImportAdvancedOptions::default(),
                    data_format: DataFormatOptions::default(),
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                |_| {},
            )
            .await;
            assert!(r6.fatal_error.is_none());

            // Read back CSV through CsvFormat inspect + Copy assertion
            let csv_fmt = CsvFormat::new();
            let insp = csv_fmt
                .inspect_import_path(
                    &export_dir.join("users.csv"),
                    &FormatOptions::Csv(CsvOptions::default()),
                    "UTF-8",
                )
                .unwrap();
            assert_eq!(insp.sources[0].sample_rows.len(), 3);

            let verify_copy = open_session().await;
            let sets_after = sessions::run_on(verify_copy.clone(), |rel| {
                async move { rel.execute("SELECT id, name FROM users ORDER BY id").await }.boxed()
            })
            .await
            .unwrap()
            .unwrap();
            assert_eq!(
                sets_after[0].rows,
                vec![vec![Some("10".into()), Some("Fresh".into())]]
            );
            let _ = verify_copy.lock().await.take();
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
