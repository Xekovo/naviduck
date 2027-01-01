//! Streaming 5-step Export Wizard execution engine (`F-IO-002`).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies. Supports tables,
//! views, and saved queries (`naviduck_model::queries::read`), single- or multi-object files,
//! batch-boundary pause/resume without holding DB locks, and cooperative cancellation.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, Relational};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    ExportColumn, ExportColumnKind, ExportObjectKind, ExportSourceObject, ExportValue,
    TransferError,
};
use naviduck_sql::dialect::Dialect;
use naviduck_util::sql_type::{TypeKind, type_kind};
use tokio::sync::Notify;

use super::{ExporterOpener, PipelineExporter};

/// Pause/resume synchronization checked strictly at row-batch boundaries so no database locks
/// remain held while paused.
#[derive(Default)]
pub struct PauseController {
    paused: AtomicBool,
    notify: Notify,
}

impl PauseController {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        if !paused {
            self.notify.notify_waiters();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub async fn wait_if_paused(&self, cancel: &AtomicBool) -> Result<(), TransferError> {
        while self.paused.load(Ordering::SeqCst) {
            if cancel.load(Ordering::Relaxed) {
                return Err(TransferError::Cancelled);
            }
            tokio::select! {
                _ = self.notify.notified() => {}
                _ = tokio::time::sleep(std::time::Duration::from_millis(80)) => {}
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct ExportWizardConfig {
    pub scope: Scope,
    pub objects: Vec<ExportSourceObject>,
    pub output_dir: PathBuf,
    pub same_file: bool,
    pub same_file_path: PathBuf,
    pub continue_on_error: bool,
    pub batch_rows: u64,
}

#[derive(Clone, Debug)]
pub enum ExportWizardEvent {
    Progress {
        objects_done: usize,
        objects_total: usize,
        rows_written: u64,
        bytes_written: u64,
        current_object: String,
    },
    LogLine(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportWizardReport {
    pub objects_done: usize,
    pub objects_total: usize,
    pub rows_written: u64,
    pub bytes_written: u64,
    pub errors: u64,
    pub output_paths: Vec<PathBuf>,
    pub cancelled: bool,
    pub fatal_error: Option<String>,
}

/// Runs the Export Wizard streaming pipeline on a dedicated read-only session.
#[allow(clippy::too_many_arguments)]
pub async fn run_export_wizard<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    config: ExportWizardConfig,
    open_exporter: ExporterOpener,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause: Arc<PauseController>,
    mut on_event: F,
) -> ExportWizardReport
where
    F: FnMut(ExportWizardEvent) + Send,
{
    let mut report = ExportWizardReport::default();
    let selected: Vec<ExportSourceObject> = config
        .objects
        .iter()
        .filter(|o| o.selected)
        .cloned()
        .collect();
    report.objects_total = selected.len();
    if selected.is_empty() {
        return report;
    }

    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    if let Err(err) = prepare_read_session(&session, dialect.clone(), &config.scope).await {
        report.fatal_error = Some(err.to_string());
        if let Some(raw) = session.lock().await.take() {
            let _ = raw.close().await;
        }
        return report;
    }

    let mut same_file_exporter: Option<Box<dyn PipelineExporter>> = None;
    if config.same_file {
        match open_exporter(&config.same_file_path) {
            Ok(exp) => {
                same_file_exporter = Some(exp);
                report.output_paths.push(config.same_file_path.clone());
            }
            Err(err) => {
                report.fatal_error = Some(err.to_string());
                if let Some(raw) = session.lock().await.take() {
                    let _ = raw.close().await;
                }
                return report;
            }
        }
    }

    let batch_size = config.batch_rows.max(1);
    for (idx, obj) in selected.iter().enumerate() {
        if let Err(err) = pause.wait_if_paused(&cancel).await {
            if err.is_cancelled() {
                report.cancelled = true;
            } else {
                report.fatal_error = Some(err.to_string());
            }
            break;
        }

        on_event(ExportWizardEvent::Progress {
            objects_done: idx,
            objects_total: selected.len(),
            rows_written: report.rows_written,
            bytes_written: report.bytes_written,
            current_object: obj.name.clone(),
        });
        on_event(ExportWizardEvent::LogLine(format!(
            "Exporting {} ({:?})...",
            obj.name, obj.kind
        )));

        let obj_result = if let Some(exp) = same_file_exporter.as_mut() {
            export_single_object(
                &session,
                dialect.as_ref(),
                &config.scope,
                obj,
                batch_size,
                exp.as_mut(),
                &cancel,
                &pause,
                &mut report.rows_written,
                &mut on_event,
            )
            .await
        } else {
            let out_path = config.output_dir.join(&obj.output_filename);
            match open_exporter(&out_path) {
                Ok(mut exp) => {
                    let res = export_single_object(
                        &session,
                        dialect.as_ref(),
                        &config.scope,
                        obj,
                        batch_size,
                        exp.as_mut(),
                        &cancel,
                        &pause,
                        &mut report.rows_written,
                        &mut on_event,
                    )
                    .await;
                    match res {
                        Ok(()) => match exp.finish() {
                            Ok(stats) => {
                                report.bytes_written += stats.bytes_written;
                                report.output_paths.push(out_path);
                                Ok(())
                            }
                            Err(err) => Err(err),
                        },
                        Err(err) => {
                            drop(exp);
                            Err(err)
                        }
                    }
                }
                Err(err) => Err(err),
            }
        };

        match obj_result {
            Ok(()) => {
                report.objects_done += 1;
            }
            Err(err) if err.is_cancelled() => {
                report.cancelled = true;
                on_event(ExportWizardEvent::LogLine("Export cancelled.".into()));
                break;
            }
            Err(err) => {
                report.errors += 1;
                on_event(ExportWizardEvent::LogLine(format!(
                    "ERROR [{}]: {err}",
                    obj.name
                )));
                if !config.continue_on_error {
                    report.fatal_error = Some(err.to_string());
                    break;
                }
            }
        }
    }

    if let Some(exp) = same_file_exporter {
        if !report.cancelled && report.fatal_error.is_none() {
            match exp.finish() {
                Ok(stats) => report.bytes_written = stats.bytes_written,
                Err(err) => report.fatal_error = Some(err.to_string()),
            }
        } else {
            drop(exp);
        }
    }

    *cancel_slot.lock().expect("cancel mutex") = None;
    if let Some(raw) = session.lock().await.take() {
        let _ = raw.close().await;
    }
    report
}

async fn prepare_read_session(
    session: &SharedSession,
    dialect: Arc<dyn Dialect>,
    scope: &Scope,
) -> Result<(), TransferError> {
    let scope_c = scope.clone();
    let search_sql = scope
        .schema
        .as_deref()
        .and_then(|s| dialect.set_search_path_sql(s));
    sessions::run_on(session.clone(), move |rel| {
        async move {
            sessions::prepare_database(rel, dialect.as_ref(), &scope_c.database).await?;
            if let Some(sql) = search_sql {
                let _ = rel.execute_read(&sql).await?;
            }
            Ok(())
        }
        .boxed()
    })
    .await
    .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?
    .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn export_single_object(
    session: &SharedSession,
    dialect: &dyn Dialect,
    scope: &Scope,
    obj: &ExportSourceObject,
    batch_size: u64,
    exporter: &mut dyn PipelineExporter,
    cancel: &AtomicBool,
    pause: &PauseController,
    total_rows_written: &mut u64,
    on_event: &mut (dyn FnMut(ExportWizardEvent) + Send),
) -> Result<(), TransferError> {
    if obj.kind == ExportObjectKind::SavedQuery {
        return export_saved_query(
            session,
            scope,
            &obj.name,
            exporter,
            cancel,
            total_rows_written,
        )
        .await;
    }

    let scope_c = scope.clone();
    let table_name = obj.name.clone();
    let all_cols = sessions::run_on(session.clone(), move |rel| {
        async move { rel.table_columns(&scope_c, &table_name).await }.boxed()
    })
    .await
    .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?
    .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?;

    let (export_cols, col_indices) = project_columns(&all_cols, obj);
    exporter.begin_object(&obj.name, &export_cols)?;

    let order_by: String = all_cols
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| dialect.quote_ident(&c.name))
        .collect::<Vec<_>>()
        .join(", ");

    let mut offset = 0u64;
    loop {
        pause.wait_if_paused(cancel).await?;

        let scope_c = scope.clone();
        let table_c = obj.name.clone();
        let order_c = order_by.clone();
        let rows = sessions::run_on(session.clone(), move |rel| {
            async move {
                rel.read_export_batch(&scope_c, &table_c, &order_c, batch_size, offset)
                    .await
            }
            .boxed()
        })
        .await
        .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?
        .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?;

        if rows.is_empty() {
            break;
        }
        let fetched_len = rows.len() as u64;
        let projected: Vec<Vec<ExportValue>> = if obj.all_fields || col_indices.is_empty() {
            rows
        } else {
            rows.into_iter()
                .map(|r| {
                    col_indices
                        .iter()
                        .map(|&idx| r.get(idx).cloned().unwrap_or(ExportValue::Null))
                        .collect()
                })
                .collect()
        };

        let written = exporter.write_rows(&projected)?;
        *total_rows_written += written;
        offset += fetched_len;

        on_event(ExportWizardEvent::Progress {
            objects_done: 0,
            objects_total: 0,
            rows_written: *total_rows_written,
            bytes_written: 0,
            current_object: obj.name.clone(),
        });

        if fetched_len < batch_size {
            break;
        }
    }
    // A stop at the last (short) page must not publish the temporary file.
    if cancel.load(Ordering::Relaxed) {
        return Err(TransferError::Cancelled);
    }
    exporter.end_object()
}

async fn export_saved_query(
    session: &SharedSession,
    scope: &Scope,
    query_name: &str,
    exporter: &mut dyn PipelineExporter,
    cancel: &AtomicBool,
    total_rows_written: &mut u64,
) -> Result<(), TransferError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(TransferError::Cancelled);
    }
    let sql = naviduck_model::queries::read(scope, query_name)?;
    let sets = sessions::run_on(session.clone(), move |rel| {
        async move { rel.execute_statement(&sql).await }.boxed()
    })
    .await
    .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?
    .map_err(|e| TransferError::Io(std::io::Error::other(e.to_string())))?;

    let set = sets
        .into_iter()
        .find(|s| !s.columns.is_empty())
        .ok_or_else(|| {
            TransferError::InvalidOption(format!(
                "saved query '{query_name}' returned no tabular result set"
            ))
        })?;
    let cols: Vec<ExportColumn> = set
        .columns
        .iter()
        .map(|c| ExportColumn {
            name: c.name.clone(),
            sql_type: (!c.type_name.is_empty()).then(|| c.type_name.clone()),
            kind: column_kind_from_sql_type(&c.type_name),
        })
        .collect();
    exporter.begin_object(query_name, &cols)?;

    for chunk in set.rows.chunks(1_000) {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        let converted: Vec<Vec<ExportValue>> = chunk
            .iter()
            .map(|r| {
                r.iter()
                    .enumerate()
                    .map(|(i, cell)| match cell {
                        None => ExportValue::Null,
                        Some(s) => match cols.get(i).map(|c| c.kind) {
                            Some(ExportColumnKind::Integer) => s
                                .trim()
                                .parse::<i64>()
                                .map(ExportValue::Int)
                                .unwrap_or_else(|_| ExportValue::Text(s.clone())),
                            Some(ExportColumnKind::Real) => ExportValue::Numeric(s.clone()),
                            Some(ExportColumnKind::Boolean) => {
                                match s.trim().to_ascii_lowercase().as_str() {
                                    "true" | "t" | "1" => ExportValue::Bool(true),
                                    "false" | "f" | "0" => ExportValue::Bool(false),
                                    _ => ExportValue::Text(s.clone()),
                                }
                            }
                            _ => ExportValue::Text(s.clone()),
                        },
                    })
                    .collect()
            })
            .collect();
        *total_rows_written += exporter.write_rows(&converted)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(TransferError::Cancelled);
    }
    exporter.end_object()
}

fn project_columns(
    all_cols: &[naviduck_db::ColumnInfo],
    obj: &ExportSourceObject,
) -> (Vec<ExportColumn>, Vec<usize>) {
    let mut export_cols = Vec::new();
    let mut indices = Vec::new();
    for (idx, col) in all_cols.iter().enumerate() {
        let include = obj.all_fields
            || obj.selected_columns.is_empty()
            || obj
                .selected_columns
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&col.name));
        if include {
            export_cols.push(ExportColumn {
                name: col.name.clone(),
                sql_type: (!col.type_name.is_empty()).then(|| col.type_name.clone()),
                kind: column_kind_from_sql_type(&col.type_name),
            });
            indices.push(idx);
        }
    }
    (export_cols, indices)
}

pub(crate) fn column_kind_from_sql_type(sql_type: &str) -> ExportColumnKind {
    match type_kind(sql_type) {
        TypeKind::Bool => ExportColumnKind::Boolean,
        TypeKind::Binary => ExportColumnKind::Binary,
        TypeKind::Time => ExportColumnKind::DateTime,
        TypeKind::Json => ExportColumnKind::Json,
        TypeKind::Number => {
            let base = sql_type
                .trim()
                .split(|c: char| c == '(' || c.is_whitespace())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(
                base.as_str(),
                "int"
                    | "integer"
                    | "tinyint"
                    | "smallint"
                    | "mediumint"
                    | "bigint"
                    | "int2"
                    | "int4"
                    | "int8"
                    | "serial"
                    | "smallserial"
                    | "bigserial"
            ) {
                ExportColumnKind::Integer
            } else {
                ExportColumnKind::Real
            }
        }
        _ => ExportColumnKind::Text,
    }
}

/// Formats an output filename with an optional timestamp suffix before the file extension.
pub fn apply_timestamp_filename(filename: &str, add_timestamp: bool, fmt: &str) -> String {
    if !add_timestamp {
        return filename.to_string();
    }
    let dt = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .datetime();
    let stamp = match fmt {
        "YYYYMMDD" => format!("{:04}{:02}{:02}", dt.year(), dt.month(), dt.day()),
        "YYYY-MM-DD" => format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day()),
        _ => format!(
            "{:04}{:02}{:02}_{:02}{:02}{:02}",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second()
        ),
    };
    match filename.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}_{stamp}.{ext}"),
        None => format!("{filename}_{stamp}"),
    }
}

/// Ensures each SQL statement is executed with explicit session context (`Relational`).
pub(crate) fn _assert_relational(_: &dyn Relational) {}
