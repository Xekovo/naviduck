//! Headless 9-task Batch Job execution orchestrator, credential unlock validation,
//! and SMTP notification dispatch (`F-AUTO-004`, `F-AUTO-005`, `90-backup-automation.md` §§2.2, 4).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, Family, Secrets};
use naviduck_drivers::open_shared_session;
use naviduck_model::automation::{
    AutomationJob, BatchTask, BatchTaskKind, JobRunRecord, JobRunStatus, JobRunSummary,
    TaskRunResult, reveal_smtp_password, save_job_in, save_run_record_in,
};
use naviduck_model::backups;
use naviduck_model::connection::{Connection, ConnectionsFile, SecretField, driver_defaults};
use naviduck_model::crypto::{self, CryptoMode, Key};
use naviduck_model::object::Scope;
use naviduck_model::queries;
use naviduck_model::transfer::{
    CancelFlag, ExportColumn, ExportValue, FormatOptions, SelectionSpec, TransferError,
    TransferStats, TransferTargetConfig,
};
use naviduck_schema::dictionary::{DataDictionaryConfig, DictionaryLabels};
use naviduck_sql::dialect::Dialect;
use naviduck_transfer_core::codec::{OwnedDialectSqlSyntax, TransferCodec, builtin_codec};
use naviduck_transfer_core::encoding::TextEncoding;
use naviduck_transfer_core::pipeline::data_sync::{
    DataSyncCompareJob, apply_profile_table_mappings, build_sync_deploy_plan,
    execute_sync_deploy_plan, load_table_metas, run_data_sync_compare,
};
use naviduck_transfer_core::pipeline::dictionary::{
    DictionaryErrorCopy, LiveConnectionHandle, LiveDictionaryJob, profile_to_wizard_items,
    run_live_dictionary,
};
use naviduck_transfer_core::pipeline::export::{
    ExportWizardConfig, PauseController, apply_timestamp_filename, run_export_wizard,
};
use naviduck_transfer_core::pipeline::import::{
    ImportTableJob, ImportWizardConfig, run_import_wizard,
};
use naviduck_transfer_core::pipeline::structure_sync::{
    StructureSyncCompareJob, build_structure_deploy_plan, execute_structure_deploy,
    run_structure_compare,
};
use naviduck_transfer_core::pipeline::transfer::{
    ResolvedTransferObject, TransferJobConfig, TransferTarget, run_data_transfer,
};
use naviduck_transfer_core::pipeline::{ExporterOpener, PipelineExporter, PipelineImportSource};
use naviduck_transfer_core::profile::{
    ProfileSubdir, load_backup_profile_in, load_data_dictionary_profile_from_path,
    load_data_generation_profile_in, load_data_sync_profile_from_path,
    load_data_transfer_profile_from_path, load_export_profile_in, load_import_profile_in,
    load_structure_sync_profile_from_path, profile_path_in,
};
use naviduck_transfer_core::runner::{RunSqlConfig, execute_sql_file};

use crate::backup::{BackupConfig, run_backup};
use crate::datagen::{
    DataGenerationConfig, TableGenerationSpec, compute_generation_order, load_table_columns_meta,
    run_data_generation,
};
use crate::error::AutomationError;
use crate::smtp::{
    DEFAULT_MAX_ATTACHMENT_BYTES, EmailPayload, LettreSmtpSender, SmtpCredentials, SmtpSender,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatchRunTrigger {
    #[default]
    Manual,
    Scheduled,
}

impl BatchRunTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Scheduled => "scheduled",
        }
    }
}

#[derive(Clone)]
pub struct BatchRunOptions {
    pub config_root: PathBuf,
    pub trigger: BatchRunTrigger,
    pub non_interactive: bool,
    pub key_override: Option<Key>,
    pub smtp_sender: Arc<dyn SmtpSender>,
}

impl BatchRunOptions {
    pub fn new(config_root: PathBuf) -> Self {
        Self {
            config_root,
            trigger: BatchRunTrigger::Manual,
            non_interactive: true,
            key_override: None,
            smtp_sender: Arc::new(LettreSmtpSender),
        }
    }
}

#[derive(Clone, Debug)]
pub enum BatchJobEvent {
    TaskStarted {
        index: usize,
        total: usize,
        task_id: String,
        kind_key: String,
        name: String,
    },
    TaskFinished {
        index: usize,
        result: TaskRunResult,
    },
    LogLine(String),
}

/// Checks whether a job can run non-interactively in the background (scheduled `launchd`).
/// Returns a list of human-readable problem codes/descriptions when blocked.
pub fn check_schedule_credentials(
    root: &Path,
    job: &AutomationJob,
) -> Vec<ScheduleCredentialIssue> {
    let mut issues = Vec::new();
    let conn_path = root.join("connections.json");
    let file = load_connections_file(&conn_path).unwrap_or_default();
    if matches!(file.crypto, CryptoMode::Master { .. }) {
        issues.push(ScheduleCredentialIssue::MasterPasswordEnabled);
    }

    let mut seen_conns = BTreeSet::new();
    for task in job.tasks.iter().filter(|t| t.enabled) {
        let cid = task.kind.connection_id();
        if !seen_conns.insert(cid.to_string()) {
            continue;
        }
        match file.get(cid) {
            Some(conn) => {
                if !conn.general.save_password
                    || (conn.ssh.enabled
                        && conn.ssh.auth.uses_password()
                        && !conn.ssh.save_password)
                {
                    issues.push(ScheduleCredentialIssue::UnsavedPassword {
                        connection_name: conn.name.clone(),
                    });
                }
            }
            None => {
                issues.push(ScheduleCredentialIssue::MissingConnection {
                    connection_id: cid.to_string(),
                });
            }
        }
    }
    issues
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleCredentialIssue {
    MasterPasswordEnabled,
    UnsavedPassword { connection_name: String },
    MissingConnection { connection_id: String },
}

fn load_connections_file(path: &Path) -> Result<ConnectionsFile, AutomationError> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ConnectionsFile::default());
        }
        Err(err) => return Err(AutomationError::Io(err)),
    };
    serde_json::from_slice(&bytes)
        .map_err(|e| AutomationError::InvalidOption(format!("invalid connections.json: {e}")))
}

enum KeySource {
    Fixed(Key),
    MachineLazy(PathBuf),
}

impl KeySource {
    fn resolve(&self) -> Result<Key, AutomationError> {
        match self {
            Self::Fixed(k) => Ok(k.clone()),
            Self::MachineLazy(root) => crypto::machine_key_in(root).map_err(|e| {
                AutomationError::CannotUnlockNonInteractively(format!(
                    "machine key unavailable: {e}"
                ))
            }),
        }
    }
}

fn resolve_key_source(
    file: &ConnectionsFile,
    opts: &BatchRunOptions,
) -> Result<KeySource, AutomationError> {
    if let Some(key) = &opts.key_override {
        return Ok(KeySource::Fixed(key.clone()));
    }
    match &file.crypto {
        CryptoMode::Machine => Ok(KeySource::MachineLazy(opts.config_root.clone())),
        CryptoMode::Master { .. } => Err(AutomationError::CannotUnlockNonInteractively(
            "master password is enabled; cannot unlock non-interactively".into(),
        )),
    }
}

fn reveal_opt_secret(
    conn: &Connection,
    field: SecretField,
    key_source: &KeySource,
) -> Result<Option<String>, AutomationError> {
    if field.slot(conn.active()).is_none() {
        return Ok(None);
    }
    let key = key_source.resolve()?;
    ConnectionsFile::reveal(conn, field, &key).map_err(|e| {
        AutomationError::CannotUnlockNonInteractively(format!(
            "failed to decrypt {} for '{}': {e}",
            field.key(),
            conn.name
        ))
    })
}

fn resolve_connection_and_secrets(
    file: &ConnectionsFile,
    connection_id: &str,
    key_source: &KeySource,
    non_interactive: bool,
) -> Result<(Connection, Secrets), AutomationError> {
    let conn = file.get(connection_id).cloned().ok_or_else(|| {
        AutomationError::MissingReference(format!("connection '{connection_id}'"))
    })?;

    if non_interactive && !conn.general.save_password {
        return Err(AutomationError::CannotUnlockNonInteractively(format!(
            "connection '{}' does not save its password",
            conn.name
        )));
    }
    if non_interactive
        && conn.ssh.enabled
        && conn.ssh.auth.uses_password()
        && !conn.ssh.save_password
    {
        return Err(AutomationError::CannotUnlockNonInteractively(format!(
            "connection '{}' does not save its SSH password",
            conn.name
        )));
    }

    let password = reveal_opt_secret(&conn, SecretField::Password, key_source)?;
    let ssh_password = reveal_opt_secret(&conn, SecretField::SshPassword, key_source)?;
    let ssh_passphrase = reveal_opt_secret(&conn, SecretField::SshPassphrase, key_source)?;

    let secrets = Secrets {
        password,
        ssh_password,
        ssh_passphrase,
    };
    Ok((conn, secrets))
}

fn default_database_for(conn: &Connection) -> String {
    if let Some(db) = conn.general.database.as_deref().filter(|d| !d.is_empty()) {
        return db.to_string();
    }
    if let Some(first) = conn.databases.items.first()
        && !first.name.is_empty()
    {
        return first.name.clone();
    }
    let defaults = driver_defaults(&conn.driver);
    if defaults.file_based {
        "main".to_string()
    } else {
        defaults.database.unwrap_or_default().to_string()
    }
}

async fn open_relational_session(
    file: &ConnectionsFile,
    connection_id: &str,
    database_override: Option<&str>,
    key_source: &KeySource,
    non_interactive: bool,
) -> Result<(Connection, Arc<dyn Dialect>, SharedSession), AutomationError> {
    let (conn, secrets) =
        resolve_connection_and_secrets(file, connection_id, key_source, non_interactive)?;
    let driver = naviduck_drivers::builtin_driver(&conn.driver).ok_or_else(|| {
        AutomationError::InvalidOption(format!("unknown driver '{}'", conn.driver))
    })?;
    if driver.info().family != Family::Relational {
        return Err(AutomationError::InvalidOption(format!(
            "batch automation supports only relational connections ('{}' is {:?})",
            conn.name,
            driver.info().family
        )));
    }
    let dialect = driver.info().dialect.clone().ok_or_else(|| {
        AutomationError::InvalidOption(format!("driver '{}' has no SQL dialect", conn.driver))
    })?;
    let (_, session) = open_shared_session(&conn, secrets, database_override).await?;
    Ok((conn, dialect, session))
}

async fn close_shared(session: &SharedSession) {
    if let Some(raw) = session.lock().await.take() {
        let _ = raw.close().await;
    }
}

/// Executes `job` sequentially over all enabled tasks, persists a [`JobRunRecord`],
/// updates `job.last_run` on disk (when the job file exists), and sends SMTP notification if enabled.
pub async fn run_batch_job<F>(
    mut job: AutomationJob,
    opts: BatchRunOptions,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> JobRunRecord
where
    F: FnMut(BatchJobEvent) + Send + 'static,
{
    let started_ts = jiff::Timestamp::now();
    let started_clock = Instant::now();
    let mut logs: Vec<String> = Vec::new();
    let mut task_results: Vec<TaskRunResult> = Vec::new();
    let mut email_attachments: Vec<PathBuf> = Vec::new();
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut fatal_summary: Option<String> = None;

    fn push_log(
        logs: &mut Vec<String>,
        on_event: &mut (dyn FnMut(BatchJobEvent) + Send),
        msg: String,
    ) {
        logs.push(msg.clone());
        on_event(BatchJobEvent::LogLine(msg));
    }

    push_log(
        &mut logs,
        &mut on_event,
        format!(
            "Starting batch job '{}' ({}) [trigger={}]",
            job.name,
            job.id,
            opts.trigger.as_str()
        ),
    );

    let conn_file = match load_connections_file(&opts.config_root.join("connections.json")) {
        Ok(f) => f,
        Err(err) => {
            let msg = err.to_string();
            push_log(&mut logs, &mut on_event, format!("ERROR: {msg}"));
            fatal_summary = Some(msg);
            ConnectionsFile::default()
        }
    };

    let key_source = if fatal_summary.is_none() {
        match resolve_key_source(&conn_file, &opts) {
            Ok(k) => Some(k),
            Err(err) => {
                let msg = err.to_string();
                push_log(&mut logs, &mut on_event, format!("ERROR: {msg}"));
                fatal_summary = Some(msg);
                None
            }
        }
    } else {
        None
    };

    let enabled_indices: Vec<usize> = job
        .tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.enabled)
        .map(|(i, _)| i)
        .collect();
    let total = enabled_indices.len();

    if let Some(key_source) = &key_source {
        for (pos, task_ix) in enabled_indices.iter().enumerate() {
            let task = &job.tasks[*task_ix];
            if cancel.load(Ordering::Relaxed) {
                push_log(
                    &mut logs,
                    &mut on_event,
                    "Batch job cancelled by user.".into(),
                );
                break;
            }
            let kind_key = task.kind.kind_key().to_string();
            let name = task.kind.display_name().to_string();
            on_event(BatchJobEvent::TaskStarted {
                index: pos,
                total,
                task_id: task.task_id.clone(),
                kind_key: kind_key.clone(),
                name: name.clone(),
            });
            push_log(
                &mut logs,
                &mut on_event,
                format!("[{}/{total}] Running {kind_key}: {name}", pos + 1),
            );

            let task_clock = Instant::now();
            let mut task_logs = Vec::new();
            let outcome = run_single_task(
                task,
                &conn_file,
                key_source,
                &opts,
                &cancel,
                &cancel_slot,
                &mut task_logs,
            )
            .await;

            for line in task_logs {
                push_log(&mut logs, &mut on_event, format!("  {line}"));
            }

            let elapsed_ms = task_clock.elapsed().as_millis() as u64;
            let result = match outcome {
                Ok(outputs) => {
                    succeeded += 1;
                    if task.attach_to_email {
                        email_attachments.extend(outputs.iter().cloned());
                    }
                    let msg = format!("Completed in {elapsed_ms} ms");
                    push_log(
                        &mut logs,
                        &mut on_event,
                        format!("[{}/{total}] OK: {name} ({elapsed_ms} ms)", pos + 1),
                    );
                    TaskRunResult {
                        task_id: task.task_id.clone(),
                        kind_key,
                        name,
                        status: "ok".into(),
                        elapsed_ms,
                        message: msg,
                        output_files: outputs
                            .into_iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect(),
                    }
                }
                Err(err) if err.is_cancelled() => {
                    push_log(
                        &mut logs,
                        &mut on_event,
                        format!("[{}/{total}] Cancelled: {name}", pos + 1),
                    );
                    let r = TaskRunResult {
                        task_id: task.task_id.clone(),
                        kind_key,
                        name,
                        status: "cancelled".into(),
                        elapsed_ms,
                        message: err.to_string(),
                        output_files: Vec::new(),
                    };
                    on_event(BatchJobEvent::TaskFinished {
                        index: pos,
                        result: r.clone(),
                    });
                    task_results.push(r);
                    break;
                }
                Err(err) => {
                    failed += 1;
                    let msg = err.to_string();
                    if fatal_summary.is_none() {
                        fatal_summary = Some(msg.clone());
                    }
                    push_log(
                        &mut logs,
                        &mut on_event,
                        format!("[{}/{total}] ERROR: {name}: {msg}", pos + 1),
                    );
                    let r = TaskRunResult {
                        task_id: task.task_id.clone(),
                        kind_key,
                        name,
                        status: "error".into(),
                        elapsed_ms,
                        message: msg,
                        output_files: Vec::new(),
                    };
                    on_event(BatchJobEvent::TaskFinished {
                        index: pos,
                        result: r.clone(),
                    });
                    task_results.push(r);
                    if !job.continue_on_error {
                        break;
                    }
                    continue;
                }
            };

            on_event(BatchJobEvent::TaskFinished {
                index: pos,
                result: result.clone(),
            });
            task_results.push(result);
        }
    } else {
        failed = total.max(1);
    }

    let cancelled = cancel.load(Ordering::Relaxed);
    let status = if cancelled {
        JobRunStatus::Cancelled
    } else if failed == 0 && fatal_summary.is_none() {
        JobRunStatus::Success
    } else if succeeded > 0 {
        JobRunStatus::PartialError
    } else {
        JobRunStatus::Failed
    };

    // Send email notification when configured (even if unlock failed when plaintext or warn).
    if job.email.enabled && (!job.email.only_on_error || status != JobRunStatus::Success) {
        let smtp_password = if job.email.password.is_some() {
            key_source
                .as_ref()
                .and_then(|ks| ks.resolve().ok())
                .and_then(|k| reveal_smtp_password(&job, &k).ok().flatten())
        } else {
            None
        };
        let creds = SmtpCredentials {
            host: job.email.smtp_host.clone(),
            port: job.email.smtp_port,
            security: job.email.security,
            username: job.email.username.clone(),
            password: smtp_password,
        };
        let subject = if job.email.subject.trim().is_empty() {
            format!("[Naviduck] {} ({})", job.name, status.key())
        } else {
            job.email.subject.clone()
        };
        let mut body = String::new();
        if !job.email.body_prefix.trim().is_empty() {
            body.push_str(job.email.body_prefix.trim());
            body.push_str("\n\n");
        }
        body.push_str(&format!(
            "Job: {}\nStatus: {}\nSucceeded: {succeeded}/{total}\nFailed: {failed}\n",
            job.name,
            status.key()
        ));
        if let Some(err) = &fatal_summary {
            body.push_str(&format!("Error: {err}\n"));
        }
        if job.email.include_log && !logs.is_empty() {
            body.push_str("\n--- Execution Log ---\n");
            for line in &logs {
                body.push_str(line);
                body.push('\n');
            }
        }
        let payload = EmailPayload {
            from: job.email.from.clone(),
            to: job.email.to.clone(),
            subject,
            body,
            attachments: email_attachments.clone(),
            max_attachment_bytes: DEFAULT_MAX_ATTACHMENT_BYTES,
        };
        match opts.smtp_sender.send(&creds, &payload).await {
            Ok(smtp_rep) => {
                push_log(
                    &mut logs,
                    &mut on_event,
                    format!(
                        "Notification email sent to {} recipient(s) ({} attachment(s)).",
                        payload.to.len(),
                        smtp_rep.attached_files.len()
                    ),
                );
                for (path, reason) in smtp_rep.skipped_attachments {
                    push_log(
                        &mut logs,
                        &mut on_event,
                        format!("Attachment skipped ({}): {reason}", path.display()),
                    );
                }
            }
            Err(err) => {
                push_log(
                    &mut logs,
                    &mut on_event,
                    format!("Email notification failed: {err}"),
                );
            }
        }
    }

    let finished_ts = jiff::Timestamp::now();
    let elapsed_ms = started_clock.elapsed().as_millis() as u64;
    let mut summary = JobRunSummary {
        started_at: started_ts.to_string(),
        finished_at: finished_ts.to_string(),
        trigger: opts.trigger.as_str().to_string(),
        status,
        elapsed_ms,
        tasks_total: total,
        tasks_succeeded: succeeded,
        tasks_failed: failed,
        error_summary: fatal_summary,
        log_path: None,
    };

    let mut record = JobRunRecord {
        job_id: job.id.clone(),
        job_name: job.name.clone(),
        summary: summary.clone(),
        task_results,
        log_lines: logs,
        attachments: email_attachments
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
    };

    if let Ok(run_path) = save_run_record_in(&opts.config_root, &record) {
        let log_str = run_path.to_string_lossy().into_owned();
        summary.log_path = Some(log_str.clone());
        record.summary.log_path = Some(log_str);
    }

    if naviduck_model::automation::job_path_in(&opts.config_root, &job.id).exists() {
        job.last_run = Some(summary);
        let _ = save_job_in(&opts.config_root, &job);
    }

    record
}

async fn run_single_task(
    task: &BatchTask,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    match &task.kind {
        BatchTaskKind::Query { object } => {
            run_query_task(
                object,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::Backup {
            connection_id,
            profile_name,
        } => {
            run_backup_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::Import {
            connection_id,
            profile_name,
        } => {
            run_import_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::Export {
            connection_id,
            profile_name,
        } => {
            run_export_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::DataTransfer {
            connection_id,
            profile_name,
        } => {
            run_data_transfer_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::DataSync {
            connection_id,
            profile_name,
        } => {
            run_data_sync_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::StructureSync {
            connection_id,
            profile_name,
        } => {
            run_structure_sync_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::DataDictionary {
            connection_id,
            profile_name,
        } => {
            run_dictionary_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
        BatchTaskKind::DataGeneration {
            connection_id,
            profile_name,
        } => {
            run_datagen_task(
                connection_id,
                profile_name,
                conn_file,
                key_source,
                opts,
                cancel,
                cancel_slot,
                logs,
            )
            .await
        }
    }
}

async fn run_query_task(
    object: &naviduck_model::object::ObjectRef,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let sql_path = queries::path_in(&opts.config_root, &object.scope, &object.name);
    if !sql_path.is_file() {
        return Err(AutomationError::MissingReference(format!(
            "saved query '{}' ({})",
            object.name,
            sql_path.display()
        )));
    }
    let (_, dialect, session) = open_relational_session(
        conn_file,
        &object.scope.connection,
        Some(&object.scope.database),
        key_source,
        opts.non_interactive,
    )
    .await?;

    let cfg = RunSqlConfig {
        path: sql_path,
        encoding: TextEncoding::Auto,
        database: Some(object.scope.database.clone()),
        schema: object.scope.schema.clone(),
        batch_size: 50,
        continue_on_error: false,
        multi_query: false,
        autocommit_off: false,
    };
    let report = execute_sql_file(
        session.clone(),
        dialect,
        cfg,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        |_| {},
    )
    .await;
    close_shared(&session).await;

    logs.push(format!(
        "Executed {} statement(s), {} error(s).",
        report.statements_executed, report.error_count
    ));
    if report.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if report.outcome_unknown {
        return Err(AutomationError::OutcomeUnknown);
    }
    if let Some(err) = report.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    if report.error_count > 0 {
        return Err(AutomationError::InvalidOption(format!(
            "{} statement error(s) in saved query '{}'",
            report.error_count, object.name
        )));
    }
    Ok(Vec::new())
}

#[allow(clippy::too_many_arguments)]
async fn run_backup_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let profile = load_backup_profile_in(&opts.config_root, connection_id, profile_name)?;
    if profile.encrypt {
        return Err(AutomationError::CannotUnlockNonInteractively(format!(
            "backup profile '{profile_name}' requires an interactive encryption password"
        )));
    }
    let (conn, dialect, session) = open_relational_session(
        conn_file,
        connection_id,
        Some(&profile.database),
        key_source,
        opts.non_interactive,
    )
    .await?;
    let db = if profile.database.trim().is_empty() {
        default_database_for(&conn)
    } else {
        profile.database.clone()
    };
    let scope = Scope::new(connection_id, db, profile.schema.clone());
    let output_path = backups::resolve_output_path_in(
        &opts.config_root,
        &scope,
        profile.use_specified_file_name,
        &profile.file_name,
    );

    let mut cfg = BackupConfig::new(scope, output_path.clone());
    cfg.connection_name = conn.name.clone();
    cfg.driver = conn.driver.clone();
    cfg.comment = profile.comment;
    cfg.selection = profile.selection;
    cfg.lock_all_tables = profile.lock_all_tables;
    cfg.single_transaction = profile.single_transaction;
    cfg.compress = profile.compress;

    let report = run_backup(
        session.clone(),
        dialect,
        cfg,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        |_| {},
    )
    .await;
    close_shared(&session).await;

    if report.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if let Some(err) = report.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    logs.push(format!(
        "Backed up {} object(s), {} row(s) -> {}",
        report.objects_backed_up,
        report.rows_written,
        output_path.display()
    ));
    Ok(vec![output_path])
}

struct CodecExporterBridge {
    inner: Box<dyn PipelineExporter>,
}

impl PipelineExporter for CodecExporterBridge {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        self.inner.begin_object(name, columns)
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        self.inner.write_rows(rows)
    }

    fn end_object(&mut self) -> Result<(), TransferError> {
        self.inner.end_object()
    }

    fn finish(self: Box<Self>) -> Result<TransferStats, TransferError> {
        self.inner.finish()
    }
}

struct CodecImportBridge {
    codec: Arc<dyn TransferCodec>,
    path: PathBuf,
    source_id: String,
    options: FormatOptions,
    encoding_label: String,
}

impl PipelineImportSource for CodecImportBridge {
    fn stream_rows(
        &mut self,
        chunk_size: usize,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError> {
        self.codec.stream_import_source(
            &self.path,
            &self.source_id,
            &self.options,
            &self.encoding_label,
            chunk_size,
            cancel,
            on_chunk,
        )
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_export_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let profile = load_export_profile_in(&opts.config_root, connection_id, profile_name)?;
    let codec = builtin_codec(&profile.format_id).ok_or_else(|| {
        AutomationError::InvalidOption(format!(
            "export format '{}' is not a built-in headless codec",
            profile.format_id
        ))
    })?;

    let db_hint = (!profile.database.trim().is_empty()).then_some(profile.database.as_str());
    let (conn, dialect, session) = open_relational_session(
        conn_file,
        connection_id,
        db_hint,
        key_source,
        opts.non_interactive,
    )
    .await?;

    let db = db_hint
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| default_database_for(&conn));
    let scope = Scope::new(connection_id, db, profile.schema.clone());
    let out_dir = PathBuf::from(&profile.output_dir);
    let same_file_name = apply_timestamp_filename(
        &profile.same_file_name,
        profile.add_timestamp,
        &profile.timestamp_format,
    );
    let same_file_path = out_dir.join(same_file_name);

    let objects = profile
        .objects
        .into_iter()
        .map(|mut obj| {
            obj.output_filename = apply_timestamp_filename(
                &obj.output_filename,
                profile.add_timestamp,
                &profile.timestamp_format,
            );
            obj
        })
        .collect();

    let sql_syntax: Arc<dyn naviduck_model::transfer::SqlSyntax> =
        Arc::new(OwnedDialectSqlSyntax {
            dialect: Arc::clone(&dialect),
        });
    let format_options = profile.options;
    let encoding_label = profile.encoding;
    let cancel_for_open = Arc::clone(cancel);
    let opener: ExporterOpener = Arc::new(move |path: &Path| {
        let exp = codec.begin_export_file(
            path,
            &format_options,
            &encoding_label,
            Some(Arc::clone(&sql_syntax)),
            cancel_for_open.as_ref(),
        )?;
        Ok(Box::new(CodecExporterBridge { inner: exp }))
    });

    let cfg = ExportWizardConfig {
        scope,
        objects,
        output_dir: out_dir,
        same_file: profile.same_file,
        same_file_path,
        continue_on_error: profile.continue_on_error,
        batch_rows: 1_000,
    };
    let pause = PauseController::new();
    let report = run_export_wizard(
        session.clone(),
        dialect,
        cfg,
        opener,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        pause,
        |_| {},
    )
    .await;
    close_shared(&session).await;

    if report.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if let Some(err) = report.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    if report.errors > 0 {
        return Err(AutomationError::InvalidOption(format!(
            "{} error(s) during export profile '{profile_name}'",
            report.errors
        )));
    }
    logs.push(format!(
        "Exported {} object(s), {} row(s).",
        report.objects_done, report.rows_written
    ));
    Ok(report.output_paths)
}

#[allow(clippy::too_many_arguments)]
async fn run_import_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let profile = load_import_profile_in(&opts.config_root, connection_id, profile_name)?;
    let codec = builtin_codec(&profile.format_id).ok_or_else(|| {
        AutomationError::InvalidOption(format!(
            "import format '{}' is not a built-in headless codec",
            profile.format_id
        ))
    })?;

    let db_hint = (!profile.database.trim().is_empty()).then_some(profile.database.as_str());
    let (conn, dialect, session) = open_relational_session(
        conn_file,
        connection_id,
        db_hint,
        key_source,
        opts.non_interactive,
    )
    .await?;

    let db = db_hint
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| default_database_for(&conn));
    let scope = Scope::new(connection_id, db, profile.schema.clone());
    let field_map: HashMap<String, Vec<_>> = profile.field_mappings.into_iter().collect();

    let mut jobs = Vec::new();
    for mapping in profile.table_mappings.into_iter().filter(|m| m.selected) {
        let key_a = format!("{}\0{}", mapping.file_path, mapping.source_id);
        let fields = field_map
            .get(&key_a)
            .or_else(|| field_map.get(&mapping.target_table))
            .cloned()
            .unwrap_or_default();
        jobs.push(ImportTableJob {
            source: Box::new(CodecImportBridge {
                codec: Arc::clone(&codec),
                path: PathBuf::from(&mapping.file_path),
                source_id: mapping.source_id.clone(),
                options: profile.options.clone(),
                encoding_label: profile.encoding.clone(),
            }),
            mapping,
            fields,
        });
    }

    let data_format = match &profile.options {
        FormatOptions::Csv(o) => o.data_format.clone(),
        FormatOptions::Txt(o) => o.data_format.clone(),
        FormatOptions::Excel(o) => o.data_format.clone(),
        FormatOptions::Json(o) => o.data_format.clone(),
        FormatOptions::Xml(o) => o.data_format.clone(),
        FormatOptions::Html(o) => o.data_format.clone(),
        FormatOptions::Markdown(o) => o.data_format.clone(),
        FormatOptions::SqlInsert(o) => o.data_format.clone(),
        FormatOptions::CustomJson(_) => Default::default(),
    };

    let cfg = ImportWizardConfig {
        scope,
        jobs,
        mode: profile.mode,
        advanced: profile.advanced,
        data_format,
    };
    let report = run_import_wizard(
        session.clone(),
        dialect,
        cfg,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        |_| {},
    )
    .await;
    close_shared(&session).await;

    if report.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if report.outcome_unknown {
        return Err(AutomationError::OutcomeUnknown);
    }
    if let Some(err) = report.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    if report.stats.errors > 0 {
        return Err(AutomationError::InvalidOption(format!(
            "{} error(s) during import profile '{profile_name}'",
            report.stats.errors
        )));
    }
    logs.push(format!(
        "Imported {} added, {} updated, {} deleted ({} processed).",
        report.stats.added, report.stats.updated, report.stats.deleted, report.stats.processed
    ));
    Ok(Vec::new())
}

#[allow(clippy::too_many_arguments)]
async fn run_data_transfer_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let path = profile_path_in(
        &opts.config_root,
        connection_id,
        ProfileSubdir::DataTransfer,
        profile_name,
    );
    let profile = load_data_transfer_profile_from_path(&path)?;

    let src_cid = if profile.source.connection_id.is_empty() {
        connection_id.to_string()
    } else {
        profile.source.connection_id.clone()
    };
    let (src_conn, src_dialect, src_session) = open_relational_session(
        conn_file,
        &src_cid,
        Some(&profile.source.database),
        key_source,
        opts.non_interactive,
    )
    .await?;
    let src_db = if profile.source.database.is_empty() {
        default_database_for(&src_conn)
    } else {
        profile.source.database.clone()
    };
    let src_scope = Scope::new(src_cid, src_db, profile.source.schema.clone());

    let mut dst_session_to_close: Option<SharedSession> = None;
    let mut admin_session_to_close: Option<SharedSession> = None;
    let target = match &profile.target {
        TransferTargetConfig::SqlFile {
            path,
            encoding,
            dialect_choice,
        } => {
            let file_dialect = match dialect_choice {
                naviduck_model::transfer::DialectChoice::SameAsSource => Arc::clone(&src_dialect),
                naviduck_model::transfer::DialectChoice::Custom { dialect_key } => {
                    naviduck_drivers::builtin_driver(dialect_key)
                        .and_then(|d| d.info().dialect.clone())
                        .unwrap_or_else(|| Arc::clone(&src_dialect))
                }
            };
            let enc = TextEncoding::from_label(encoding)?;
            TransferTarget::SqlFile {
                path: PathBuf::from(path),
                encoding: enc,
                dialect: file_dialect,
                target_scope: src_scope.clone(),
            }
        }
        TransferTargetConfig::Connection(dst_ref) => {
            let (dst_conn, dst_dialect, dst_session) = open_relational_session(
                conn_file,
                &dst_ref.connection_id,
                Some(&dst_ref.database),
                key_source,
                opts.non_interactive,
            )
            .await?;
            dst_session_to_close = Some(Arc::clone(&dst_session));
            let dst_db = if dst_ref.database.is_empty() {
                default_database_for(&dst_conn)
            } else {
                dst_ref.database.clone()
            };
            let admin_session = if profile.advanced.create_target_db_schema {
                if let Ok((_, _, admin_s)) = open_relational_session(
                    conn_file,
                    &dst_ref.connection_id,
                    None,
                    key_source,
                    opts.non_interactive,
                )
                .await
                {
                    admin_session_to_close = Some(Arc::clone(&admin_s));
                    Some(admin_s)
                } else {
                    None
                }
            } else {
                None
            };
            TransferTarget::Connection {
                session: dst_session,
                dialect: dst_dialect,
                scope: Scope::new(
                    dst_ref.connection_id.clone(),
                    dst_db,
                    dst_ref.schema.clone(),
                ),
                admin_session,
            }
        }
    };

    let resolved_objects = match &profile.selection {
        SelectionSpec::AllMatching => Vec::new(),
        SelectionSpec::Explicit { selected } => {
            let mut objs = Vec::new();
            let src_scope_c = src_scope.clone();
            let src_dialect_c = Arc::clone(&src_dialect);
            let kind_map: HashMap<String, naviduck_model::object::ObjectKind> =
                sessions::run_on(Arc::clone(&src_session), move |rel| {
                    async move {
                        let mut m = HashMap::new();
                        for kind in [
                            naviduck_model::object::ObjectKind::Table,
                            naviduck_model::object::ObjectKind::View,
                        ] {
                            if src_dialect_c.object_kinds().contains(&kind)
                                && let Ok(list) = rel.list_objects(&src_scope_c, kind).await
                            {
                                for info in list {
                                    m.insert(info.name, kind);
                                }
                            }
                        }
                        Ok(m)
                    }
                    .boxed()
                })
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();

            for name in selected {
                let kind = kind_map
                    .get(name)
                    .copied()
                    .unwrap_or(naviduck_model::object::ObjectKind::Table);
                let mode = profile.object_modes.get(name).cloned().unwrap_or_default();
                objs.push(ResolvedTransferObject {
                    kind,
                    source_name: name.clone(),
                    mode,
                });
            }
            objs
        }
    };

    let cfg = TransferJobConfig {
        source_session: Arc::clone(&src_session),
        source_dialect: src_dialect,
        source_scope: src_scope,
        target,
        advanced: profile.advanced,
        selection: profile.selection,
        object_modes: profile.object_modes.into_iter().collect(),
        resolved_objects,
    };

    let pause = PauseController::new();
    let report = run_data_transfer(
        cfg,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        pause,
        |_| {},
    )
    .await;
    close_shared(&src_session).await;
    if let Some(s) = dst_session_to_close {
        close_shared(&s).await;
    }
    if let Some(s) = admin_session_to_close {
        close_shared(&s).await;
    }

    if report.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if report.outcome_unknown {
        return Err(AutomationError::OutcomeUnknown);
    }
    if let Some(err) = report.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    if report.errors > 0 {
        return Err(AutomationError::InvalidOption(format!(
            "{} error(s) during data transfer '{profile_name}'",
            report.errors
        )));
    }
    logs.push(format!(
        "Transferred {} object(s), {} row(s).",
        report.objects_done, report.transferred_rows
    ));
    Ok(report.output_path.into_iter().collect())
}

#[allow(clippy::too_many_arguments)]
async fn run_data_sync_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let path = profile_path_in(
        &opts.config_root,
        connection_id,
        ProfileSubdir::DataSync,
        profile_name,
    );
    let profile = load_data_sync_profile_from_path(&path)?;

    let (src_conn, src_dialect, src_session) = open_relational_session(
        conn_file,
        &profile.source.connection_id,
        Some(&profile.source.database),
        key_source,
        opts.non_interactive,
    )
    .await?;
    let (dst_conn, dst_dialect, dst_session) = open_relational_session(
        conn_file,
        &profile.target.connection_id,
        Some(&profile.target.database),
        key_source,
        opts.non_interactive,
    )
    .await?;

    let src_scope = Scope::new(
        profile.source.connection_id.clone(),
        if profile.source.database.is_empty() {
            default_database_for(&src_conn)
        } else {
            profile.source.database.clone()
        },
        profile.source.schema.clone(),
    );
    let dst_scope = Scope::new(
        profile.target.connection_id.clone(),
        if profile.target.database.is_empty() {
            default_database_for(&dst_conn)
        } else {
            profile.target.database.clone()
        },
        profile.target.schema.clone(),
    );

    let (src_metas, dst_metas) = load_both_table_metas(
        &src_session,
        Arc::clone(&src_dialect),
        &src_scope,
        &dst_session,
        Arc::clone(&dst_dialect),
        &dst_scope,
    )
    .await?;

    let mappings = apply_profile_table_mappings(&src_metas, &dst_metas, &profile.table_mappings);
    let cmp_job = DataSyncCompareJob {
        source_session: Arc::clone(&src_session),
        target_session: Arc::clone(&dst_session),
        source_dialect: Arc::clone(&src_dialect),
        target_dialect: Arc::clone(&dst_dialect),
        source_scope: src_scope,
        target_scope: dst_scope.clone(),
        source_metas: src_metas,
        target_metas: dst_metas,
        mappings,
        options: profile.options,
    };

    let cmp_rep =
        run_data_sync_compare(cmp_job, Arc::clone(cancel), Arc::clone(cancel_slot), |_| {}).await;
    close_shared(&src_session).await;
    close_shared(&dst_session).await;

    if cmp_rep.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if let Some(err) = cmp_rep.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }

    let plan = build_sync_deploy_plan(
        &cmp_rep.tables,
        Arc::clone(&dst_dialect),
        dst_scope.clone(),
        cmp_rep.spill_dir,
    );
    if plan.total_count == 0 {
        logs.push("Data sync: source and target are identical (0 changes).".into());
        return Ok(Vec::new());
    }

    let (_, _, deploy_session) = open_relational_session(
        conn_file,
        &dst_scope.connection,
        Some(&dst_scope.database),
        key_source,
        opts.non_interactive,
    )
    .await?;
    let pause = PauseController::new();
    let dep_rep = execute_sync_deploy_plan(
        deploy_session.clone(),
        plan,
        profile.deploy_options,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        pause,
        |_| {},
    )
    .await;
    close_shared(&deploy_session).await;

    if dep_rep.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if dep_rep.aborted_unknown {
        return Err(AutomationError::OutcomeUnknown);
    }
    if let Some(err) = dep_rep.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    if dep_rep.failed > 0 {
        return Err(AutomationError::InvalidOption(format!(
            "data sync had {} failed statement(s)",
            dep_rep.failed
        )));
    }
    logs.push(format!(
        "Data sync deployed {} statement(s).",
        dep_rep.succeeded
    ));
    Ok(Vec::new())
}

async fn load_both_table_metas(
    src_session: &SharedSession,
    src_dialect: Arc<dyn Dialect>,
    src_scope: &Scope,
    dst_session: &SharedSession,
    dst_dialect: Arc<dyn Dialect>,
    dst_scope: &Scope,
) -> Result<
    (
        Vec<naviduck_transfer_core::pipeline::data_sync::TableMeta>,
        Vec<naviduck_transfer_core::pipeline::data_sync::TableMeta>,
    ),
    AutomationError,
> {
    let sc = src_scope.clone();
    let sd = Arc::clone(&src_dialect);
    let src_metas = sessions::run_on(Arc::clone(src_session), move |rel| {
        async move {
            let objs = rel
                .list_objects(&sc, naviduck_model::object::ObjectKind::Table)
                .await?;
            let names: Vec<String> = objs
                .into_iter()
                .map(|o| o.name)
                .filter(|n| !sd.is_system_object(n))
                .collect();
            load_table_metas(rel, sd.as_ref(), &sc, &names)
                .await
                .map_err(naviduck_db::DbError::msg)
        }
        .boxed()
    })
    .await
    .map_err(|e| AutomationError::InvalidOption(e.to_string()))??;

    let dc = dst_scope.clone();
    let dd = Arc::clone(&dst_dialect);
    let dst_metas = sessions::run_on(Arc::clone(dst_session), move |rel| {
        async move {
            let objs = rel
                .list_objects(&dc, naviduck_model::object::ObjectKind::Table)
                .await?;
            let names: Vec<String> = objs
                .into_iter()
                .map(|o| o.name)
                .filter(|n| !dd.is_system_object(n))
                .collect();
            load_table_metas(rel, dd.as_ref(), &dc, &names)
                .await
                .map_err(naviduck_db::DbError::msg)
        }
        .boxed()
    })
    .await
    .map_err(|e| AutomationError::InvalidOption(e.to_string()))??;

    Ok((src_metas, dst_metas))
}

#[allow(clippy::too_many_arguments)]
async fn run_structure_sync_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let path = profile_path_in(
        &opts.config_root,
        connection_id,
        ProfileSubdir::StructureSync,
        profile_name,
    );
    let profile = load_structure_sync_profile_from_path(&path)?;

    let (src_conn, src_dialect, src_session) = open_relational_session(
        conn_file,
        &profile.source.connection_id,
        Some(&profile.source.database),
        key_source,
        opts.non_interactive,
    )
    .await?;
    let (dst_conn, dst_dialect, dst_session) = open_relational_session(
        conn_file,
        &profile.target.connection_id,
        Some(&profile.target.database),
        key_source,
        opts.non_interactive,
    )
    .await?;

    let src_scope = Scope::new(
        profile.source.connection_id.clone(),
        if profile.source.database.is_empty() {
            default_database_for(&src_conn)
        } else {
            profile.source.database.clone()
        },
        profile.source.schema.clone(),
    );
    let dst_scope = Scope::new(
        profile.target.connection_id.clone(),
        if profile.target.database.is_empty() {
            default_database_for(&dst_conn)
        } else {
            profile.target.database.clone()
        },
        profile.target.schema.clone(),
    );

    let cmp_job = StructureSyncCompareJob {
        source_session: Arc::clone(&src_session),
        target_session: Arc::clone(&dst_session),
        source_dialect: Arc::clone(&src_dialect),
        target_dialect: Arc::clone(&dst_dialect),
        source_scope: src_scope,
        target_scope: dst_scope.clone(),
        source_driver: src_conn.driver.clone(),
        source_version: String::new(),
        target_driver: dst_conn.driver.clone(),
        target_version: String::new(),
        options: profile.options.clone(),
        include_system: false,
    };

    let cmp_rep =
        run_structure_compare(cmp_job, Arc::clone(cancel), Arc::clone(cancel_slot), |_| {}).await;
    close_shared(&src_session).await;
    close_shared(&dst_session).await;

    if cmp_rep.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if let Some(err) = cmp_rep.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }

    let plan = build_structure_deploy_plan(
        &cmp_rep.plan.items,
        Arc::clone(&dst_dialect),
        dst_scope.clone(),
        dst_conn.driver.clone(),
        String::new(),
        profile.options,
    );
    if plan.statements.is_empty() {
        logs.push("Structure sync: source and target schemas match (0 changes).".into());
        return Ok(Vec::new());
    }

    let (_, _, deploy_session) = open_relational_session(
        conn_file,
        &dst_scope.connection,
        Some(&dst_scope.database),
        key_source,
        opts.non_interactive,
    )
    .await?;
    let pause = PauseController::new();
    let outcome = execute_structure_deploy(
        deploy_session.clone(),
        plan,
        profile.deploy_options,
        false,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        pause,
        |_| {},
    )
    .await;
    close_shared(&deploy_session).await;

    match outcome {
        naviduck_transfer_core::pipeline::structure_sync::StructureDeployOutcome::BaselineChanged(changes) => {
            Err(AutomationError::InvalidOption(format!(
                "target schema changed concurrently ({} item(s))",
                changes.len()
            )))
        }
        naviduck_transfer_core::pipeline::structure_sync::StructureDeployOutcome::Completed(rep) => {
            if rep.cancelled {
                return Err(AutomationError::Cancelled);
            }
            if rep.aborted_unknown {
                return Err(AutomationError::OutcomeUnknown);
            }
            if let Some(err) = rep.fatal_error {
                return Err(AutomationError::InvalidOption(err));
            }
            if rep.failed > 0 {
                return Err(AutomationError::InvalidOption(format!(
                    "structure sync had {} failed statement(s)",
                    rep.failed
                )));
            }
            logs.push(format!(
                "Structure sync deployed {} statement(s).",
                rep.succeeded
            ));
            Ok(Vec::new())
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_dictionary_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let path = profile_path_in(
        &opts.config_root,
        connection_id,
        ProfileSubdir::DataDictionary,
        profile_name,
    );
    let profile = load_data_dictionary_profile_from_path(&path)?;
    let (_, objects, _) =
        profile_to_wizard_items(&profile, |cid| conn_file.get(cid).map(|c| c.name.clone()));

    let mut connections = HashMap::new();
    for obj in &objects {
        if connections.contains_key(&obj.connection_id) {
            continue;
        }
        let (conn, dialect, session) = open_relational_session(
            conn_file,
            &obj.connection_id,
            (!obj.database.is_empty()).then_some(obj.database.as_str()),
            key_source,
            opts.non_interactive,
        )
        .await?;
        connections.insert(
            obj.connection_id.clone(),
            LiveConnectionHandle {
                session,
                dialect,
                connection_name: conn.name,
            },
        );
    }

    let config: DataDictionaryConfig = serde_json::from_value(profile.config).unwrap_or_default();
    let job = LiveDictionaryJob {
        objects,
        connections,
        config,
        labels: DictionaryLabels::default(),
        dictionary_title: profile_name.to_string(),
        default_introduction: String::new(),
        output_path: PathBuf::from(&profile.output_path),
        append_timestamp: profile.append_timestamp,
        overwrite_existing: profile.overwrite_existing,
        continue_on_error: profile.continue_on_error,
        generated_at: jiff::Timestamp::now().to_string(),
    };
    let copy = DictionaryErrorCopy {
        err_no_path: "No output path specified".into(),
        err_no_objects: "No objects selected".into(),
        err_dir_missing: "Output directory does not exist".into(),
        err_file_exists: "Output file already exists".into(),
        err_canceled: "Data dictionary generation cancelled".into(),
        warn_missing_conn: "Missing connection".into(),
        warn_missing_obj: "Missing object".into(),
        warn_hidden_views: "Views hidden by layout configuration".into(),
        warn_hidden_routines: "Routines hidden by layout configuration".into(),
        warn_table_fallback: "Table fallback used".into(),
    };
    let report = run_live_dictionary(
        job,
        copy,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        |_| {},
    )
    .await;

    if report.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if let Some(err) = report.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    logs.push(format!(
        "Generated data dictionary ({} sections) -> {}",
        report.section_count,
        report.output_path.display()
    ));
    Ok(vec![report.output_path])
}

#[allow(clippy::too_many_arguments)]
async fn run_datagen_task(
    connection_id: &str,
    profile_name: &str,
    conn_file: &ConnectionsFile,
    key_source: &KeySource,
    opts: &BatchRunOptions,
    cancel: &Arc<AtomicBool>,
    cancel_slot: &Arc<Mutex<Option<CancelHandle>>>,
    logs: &mut Vec<String>,
) -> Result<Vec<PathBuf>, AutomationError> {
    let profile = load_data_generation_profile_in(&opts.config_root, connection_id, profile_name)?;
    let db_hint = (!profile.database.trim().is_empty()).then_some(profile.database.as_str());
    let (conn, dialect, session) = open_relational_session(
        conn_file,
        connection_id,
        db_hint,
        key_source,
        opts.non_interactive,
    )
    .await?;

    let db = db_hint
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| default_database_for(&conn));
    let scope = Scope::new(connection_id, db, profile.schema.clone());

    let mut specs = Vec::new();
    for prof_table in &profile.tables {
        if !prof_table.selected {
            continue;
        }
        let sc = scope.clone();
        let d = Arc::clone(&dialect);
        let tname = prof_table.table_name.clone();
        let cols = sessions::run_on(Arc::clone(&session), move |rel| {
            async move {
                load_table_columns_meta(rel, d.as_ref(), &sc, &tname)
                    .await
                    .map_err(naviduck_db::DbError::msg)
            }
            .boxed()
        })
        .await
        .map_err(|e| AutomationError::InvalidOption(e.to_string()))??;
        let mut spec = TableGenerationSpec::from_metadata(prof_table.table_name.clone(), cols);
        spec.apply_profile(prof_table);
        specs.push(spec);
    }

    let table_order = if profile.table_order.is_empty() {
        compute_generation_order(&specs).0
    } else {
        profile.table_order.clone()
    };

    let cfg = DataGenerationConfig {
        scope,
        tables: specs,
        table_order,
        options: profile.options,
        fallback_seed: 1,
    };

    let report = run_data_generation(
        session.clone(),
        dialect,
        cfg,
        Arc::clone(cancel),
        Arc::clone(cancel_slot),
        |_| {},
    )
    .await;
    close_shared(&session).await;

    if report.cancelled {
        return Err(AutomationError::Cancelled);
    }
    if report.outcome_unknown {
        return Err(AutomationError::OutcomeUnknown);
    }
    if let Some(err) = report.fatal_error {
        return Err(AutomationError::InvalidOption(err));
    }
    if report.error_count > 0 {
        return Err(AutomationError::InvalidOption(format!(
            "{} error(s) during data generation '{profile_name}'",
            report.error_count
        )));
    }
    logs.push(format!(
        "Generated {} row(s) across {} table(s).",
        report.transferred_rows, report.objects_done
    ));
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::automation::{
        BatchTask, BatchTaskKind, EmailNotificationConfig, SmtpSecurity, set_smtp_password,
    };
    use naviduck_model::crypto::new_master;
    use naviduck_model::datagen::{DataGenerationProfileData, DataGenerationTableProfile};
    use naviduck_model::object::{ObjectKind, ObjectRef};
    use naviduck_model::transfer::{
        BackupProfileData, BackupSelectionMode, ExportObjectKind, ExportSourceObject,
        ExportWizardProfileData,
    };
    use naviduck_sqlite::SqliteDriver;
    use naviduck_transfer_core::profile::{
        save_backup_profile_in, save_data_generation_profile_in, save_export_profile_in,
    };

    use crate::smtp::MockSmtpSender;

    #[tokio::test]
    async fn batch_job_runs_query_backup_export_datagen_and_sends_email() {
        let root = std::env::temp_dir().join(format!(
            "naviduck-batch-e2e-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let db_path = root.join("app.db");

        // Seed SQLite database.
        let drv = Arc::new(SqliteDriver::default());
        let mut s = naviduck_db::connect(
            drv,
            naviduck_db::ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        s.relational()
            .unwrap()
            .execute("CREATE TABLE items (id INTEGER PRIMARY KEY, title TEXT NOT NULL);")
            .await
            .unwrap();
        s.close().await.unwrap();

        let key = Key::random();
        let mut conn = Connection::new("sqlite");
        conn.name = "Local SQLite".into();
        conn.general.file = Some(db_path.to_string_lossy().into_owned());
        let conn_id = conn.id.clone();

        let conn_file = ConnectionsFile {
            connections: vec![conn],
            ..Default::default()
        };
        std::fs::write(
            root.join("connections.json"),
            serde_json::to_vec_pretty(&conn_file).unwrap(),
        )
        .unwrap();

        // 1. Saved Query task (inserts 1 row).
        let q_ref = ObjectRef {
            scope: Scope::new(&conn_id, "main", None),
            kind: ObjectKind::Query,
            name: "seed_item".into(),
        };
        let q_path = queries::path_in(&root, &q_ref.scope, &q_ref.name);
        std::fs::create_dir_all(q_path.parent().unwrap()).unwrap();
        std::fs::write(
            &q_path,
            "INSERT INTO items (id, title) VALUES (100, 'from_query');",
        )
        .unwrap();

        // 2. Data Generation profile (adds 3 rows).
        save_data_generation_profile_in(
            &root,
            &conn_id,
            "gen_items",
            DataGenerationProfileData {
                connection_id: conn_id.clone(),
                database: "main".into(),
                schema: None,
                tables: vec![DataGenerationTableProfile {
                    table_name: "items".into(),
                    selected: true,
                    number_of_rows: 3,
                    seed: Some(7),
                    columns: Vec::new(),
                }],
                ..Default::default()
            },
        )
        .unwrap();

        // 3. Export CSV profile.
        let export_dir = root.join("exports");
        save_export_profile_in(
            &root,
            &conn_id,
            "export_items",
            ExportWizardProfileData {
                database: "main".into(),
                schema: None,
                format_id: "csv".into(),
                output_dir: export_dir.to_string_lossy().into_owned(),
                same_file: false,
                same_file_name: String::new(),
                encoding: "UTF-8".into(),
                add_timestamp: false,
                timestamp_format: "YYYYMMDD".into(),
                continue_on_error: false,
                options: FormatOptions::default_for("csv"),
                objects: vec![ExportSourceObject {
                    kind: ExportObjectKind::Table,
                    name: "items".into(),
                    output_filename: "items.csv".into(),
                    selected: true,
                    all_fields: true,
                    selected_columns: Vec::new(),
                }],
            },
        )
        .unwrap();

        // 4. Backup profile.
        save_backup_profile_in(
            &root,
            &conn_id,
            "daily_bak",
            BackupProfileData {
                connection_id: conn_id.clone(),
                database: "main".into(),
                schema: None,
                comment: "batch backup".into(),
                selection: BackupSelectionMode::All,
                use_specified_file_name: true,
                file_name: "batch_snap".into(),
                compress: true,
                encrypt: false,
                ..Default::default()
            },
        )
        .unwrap();

        let mut job = AutomationJob::new("Full Nightly");
        let mut t_query = BatchTask::new(BatchTaskKind::Query { object: q_ref });
        t_query.attach_to_email = false;
        let t_gen = BatchTask::new(BatchTaskKind::DataGeneration {
            connection_id: conn_id.clone(),
            profile_name: "gen_items".into(),
        });
        let mut t_exp = BatchTask::new(BatchTaskKind::Export {
            connection_id: conn_id.clone(),
            profile_name: "export_items".into(),
        });
        t_exp.attach_to_email = true;
        let mut t_bak = BatchTask::new(BatchTaskKind::Backup {
            connection_id: conn_id.clone(),
            profile_name: "daily_bak".into(),
        });
        t_bak.attach_to_email = true;

        job.tasks = vec![t_query, t_gen, t_exp, t_bak];
        job.email = EmailNotificationConfig {
            enabled: true,
            only_on_error: false,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 587,
            security: SmtpSecurity::StartTls,
            username: "bot@example.com".into(),
            password: None,
            from: "naviduck@example.com".into(),
            to: vec!["team@example.com".into()],
            subject: "Nightly Done".into(),
            body_prefix: "Automated run:".into(),
            include_log: true,
        };
        set_smtp_password(&mut job, Some("smtp-pw"), &key);
        naviduck_model::automation::save_job_in(&root, &job).unwrap();

        let smtp_mock = Arc::new(MockSmtpSender::default());
        let mut opts = BatchRunOptions::new(root.clone());
        opts.key_override = Some(key);
        opts.smtp_sender = smtp_mock.clone();

        let record = run_batch_job(
            job.clone(),
            opts,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;

        assert_eq!(
            record.summary.status,
            JobRunStatus::Success,
            "logs: {:?}",
            record.log_lines
        );
        assert_eq!(record.summary.tasks_succeeded, 4);
        assert_eq!(record.summary.tasks_failed, 0);
        assert!(export_dir.join("items.csv").is_file());
        let csv_text = std::fs::read_to_string(export_dir.join("items.csv")).unwrap();
        assert!(csv_text.contains("from_query"));
        assert!(csv_text.lines().count() >= 5); // header + 4 rows

        let bak_path = backups::path_in(&root, &Scope::new(&conn_id, "main", None), "batch_snap");
        assert!(bak_path.is_file());

        let sent = smtp_mock.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0.password.as_deref(), Some("smtp-pw"));
        assert_eq!(sent[0].2.attached_files.len(), 2);

        let saved = naviduck_model::automation::load_job_in(&root, &job.id).unwrap();
        assert_eq!(saved.last_run.unwrap().status, JobRunStatus::Success);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn master_password_or_unsaved_password_fails_non_interactively() {
        let root = std::env::temp_dir().join(format!(
            "naviduck-batch-locked-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();

        let (mode, _k) = new_master("secret-master").unwrap();
        let mut conn = Connection::new("sqlite");
        conn.general.save_password = false;
        let conn_id = conn.id.clone();

        let file = ConnectionsFile {
            crypto: mode,
            connections: vec![conn],
            ..Default::default()
        };
        std::fs::write(
            root.join("connections.json"),
            serde_json::to_vec_pretty(&file).unwrap(),
        )
        .unwrap();

        let mut job = AutomationJob::new("Blocked Job");
        job.tasks.push(BatchTask::new(BatchTaskKind::Query {
            object: ObjectRef {
                scope: Scope::new(&conn_id, "main", None),
                kind: ObjectKind::Query,
                name: "q1".into(),
            },
        }));

        let issues = check_schedule_credentials(&root, &job);
        assert!(issues.contains(&ScheduleCredentialIssue::MasterPasswordEnabled));
        assert!(
            issues
                .iter()
                .any(|i| matches!(i, ScheduleCredentialIssue::UnsavedPassword { .. }))
        );

        let opts = BatchRunOptions::new(root.clone());
        let record = run_batch_job(
            job,
            opts,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;
        assert_eq!(record.summary.status, JobRunStatus::Failed);
        assert!(
            record
                .summary
                .error_summary
                .as_deref()
                .unwrap_or_default()
                .contains("master password")
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
