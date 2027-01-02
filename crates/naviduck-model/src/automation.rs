//! Pure data models and atomic filesystem persistence for Batch Jobs and Schedules
//! (`F-AUTO-004`, `F-AUTO-005`, `90-backup-automation.md` §4). Zero GPUI dependencies.

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::crypto::{CryptoError, Key, Secret};
use crate::json_store::JsonStore;
use crate::migration::CURRENT_VERSION;
use crate::object::{ObjectRef, Scope};
use crate::paths;
use crate::queries::{decode_segment, encode_segment};

fn default_version() -> u32 {
    CURRENT_VERSION
}

fn default_true() -> bool {
    true
}

fn default_smtp_port() -> u16 {
    587
}

fn default_hour() -> String {
    "*".to_string()
}

fn default_minute() -> String {
    "0".to_string()
}

fn default_wildcard() -> String {
    "*".to_string()
}

/// Generates a stable unique identifier for a new batch job.
pub fn new_job_id() -> String {
    format!("job-{}", uuid::Uuid::new_v4().simple())
}

/// Generates a stable unique identifier for a batch task inside a job.
pub fn new_task_id() -> String {
    format!("task-{}", uuid::Uuid::new_v4().simple())
}

/// Supported task kinds inside a batch job (`90-backup-automation.md` §4.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BatchTaskKind {
    Query {
        object: ObjectRef,
    },
    Backup {
        connection_id: String,
        profile_name: String,
    },
    Import {
        connection_id: String,
        profile_name: String,
    },
    Export {
        connection_id: String,
        profile_name: String,
    },
    DataTransfer {
        connection_id: String,
        profile_name: String,
    },
    DataSync {
        connection_id: String,
        profile_name: String,
    },
    StructureSync {
        connection_id: String,
        profile_name: String,
    },
    DataDictionary {
        connection_id: String,
        profile_name: String,
    },
    DataGeneration {
        connection_id: String,
        profile_name: String,
    },
}

impl BatchTaskKind {
    pub const ALL_KEYS: &[&'static str] = &[
        "query",
        "backup",
        "import",
        "export",
        "data_transfer",
        "data_sync",
        "structure_sync",
        "data_dictionary",
        "data_generation",
    ];

    pub fn kind_key(&self) -> &'static str {
        match self {
            Self::Query { .. } => "query",
            Self::Backup { .. } => "backup",
            Self::Import { .. } => "import",
            Self::Export { .. } => "export",
            Self::DataTransfer { .. } => "data_transfer",
            Self::DataSync { .. } => "data_sync",
            Self::StructureSync { .. } => "structure_sync",
            Self::DataDictionary { .. } => "data_dictionary",
            Self::DataGeneration { .. } => "data_generation",
        }
    }

    pub fn connection_id(&self) -> &str {
        match self {
            Self::Query { object } => &object.scope.connection,
            Self::Backup { connection_id, .. }
            | Self::Import { connection_id, .. }
            | Self::Export { connection_id, .. }
            | Self::DataTransfer { connection_id, .. }
            | Self::DataSync { connection_id, .. }
            | Self::StructureSync { connection_id, .. }
            | Self::DataDictionary { connection_id, .. }
            | Self::DataGeneration { connection_id, .. } => connection_id,
        }
    }

    pub fn profile_name(&self) -> Option<&str> {
        match self {
            Self::Query { .. } => None,
            Self::Backup { profile_name, .. }
            | Self::Import { profile_name, .. }
            | Self::Export { profile_name, .. }
            | Self::DataTransfer { profile_name, .. }
            | Self::DataSync { profile_name, .. }
            | Self::StructureSync { profile_name, .. }
            | Self::DataDictionary { profile_name, .. }
            | Self::DataGeneration { profile_name, .. } => Some(profile_name.as_str()),
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Self::Query { object } => &object.name,
            Self::Backup { profile_name, .. }
            | Self::Import { profile_name, .. }
            | Self::Export { profile_name, .. }
            | Self::DataTransfer { profile_name, .. }
            | Self::DataSync { profile_name, .. }
            | Self::StructureSync { profile_name, .. }
            | Self::DataDictionary { profile_name, .. }
            | Self::DataGeneration { profile_name, .. } => profile_name,
        }
    }

    pub fn query_scope(&self) -> Option<&Scope> {
        match self {
            Self::Query { object } => Some(&object.scope),
            _ => None,
        }
    }
}

/// One ordered task step inside an [`AutomationJob`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchTask {
    #[serde(default = "new_task_id")]
    pub task_id: String,
    #[serde(default)]
    pub attach_to_email: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(flatten)]
    pub kind: BatchTaskKind,
}

impl BatchTask {
    pub fn new(kind: BatchTaskKind) -> Self {
        Self {
            task_id: new_task_id(),
            attach_to_email: false,
            enabled: true,
            kind,
        }
    }
}

/// SMTP transport encryption mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmtpSecurity {
    #[default]
    StartTls,
    Tls,
    None,
}

impl SmtpSecurity {
    pub const ALL: &[Self] = &[Self::StartTls, Self::Tls, Self::None];

    pub fn key(self) -> &'static str {
        match self {
            Self::StartTls => "starttls",
            Self::Tls => "tls",
            Self::None => "none",
        }
    }
}

/// Email notification settings attached to a batch job (`AutomationParamWindowController`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmailNotificationConfig {
    pub enabled: bool,
    pub only_on_error: bool,
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    pub security: SmtpSecurity,
    pub username: String,
    pub password: Option<Secret>,
    pub from: String,
    pub to: Vec<String>,
    pub subject: String,
    pub body_prefix: String,
    #[serde(default = "default_true")]
    pub include_log: bool,
}

impl Default for EmailNotificationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            only_on_error: false,
            smtp_host: String::new(),
            smtp_port: 587,
            security: SmtpSecurity::StartTls,
            username: String::new(),
            password: None,
            from: String::new(),
            to: Vec::new(),
            subject: String::new(),
            body_prefix: String::new(),
            include_log: true,
        }
    }
}

/// Five-field cron schedule specification (`ScheduleSetupWindowController`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleSpec {
    pub enabled: bool,
    #[serde(default = "default_hour")]
    pub hour: String,
    #[serde(default = "default_minute")]
    pub minute: String,
    #[serde(default = "default_wildcard")]
    pub weekday: String,
    #[serde(default = "default_wildcard")]
    pub day: String,
    #[serde(default = "default_wildcard")]
    pub month: String,
    pub plist_label: Option<String>,
}

impl Default for ScheduleSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            hour: "*".to_string(),
            minute: "0".to_string(),
            weekday: "*".to_string(),
            day: "*".to_string(),
            month: "*".to_string(),
            plist_label: None,
        }
    }
}

/// Aggregate outcome status of a batch job execution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobRunStatus {
    #[default]
    Success,
    PartialError,
    Failed,
    Cancelled,
}

impl JobRunStatus {
    pub fn key(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::PartialError => "partial_error",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Compact summary of the most recent batch job run persisted inside the job file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobRunSummary {
    pub started_at: String,
    pub finished_at: String,
    pub trigger: String,
    pub status: JobRunStatus,
    pub elapsed_ms: u64,
    pub tasks_total: usize,
    pub tasks_succeeded: usize,
    pub tasks_failed: usize,
    pub error_summary: Option<String>,
    pub log_path: Option<String>,
}

/// Outcome of a single task within a [`JobRunRecord`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskRunResult {
    pub task_id: String,
    pub kind_key: String,
    pub name: String,
    pub status: String,
    pub elapsed_ms: u64,
    pub message: String,
    pub output_files: Vec<String>,
}

/// Detailed execution record written under `<config_dir>/automation/runs/<job_id>-<ts>.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobRunRecord {
    pub job_id: String,
    pub job_name: String,
    pub summary: JobRunSummary,
    pub task_results: Vec<TaskRunResult>,
    pub log_lines: Vec<String>,
    pub attachments: Vec<String>,
}

/// Versioned Batch Job definition stored at `<config_dir>/automation/<encoded_job_id>.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationJob {
    #[serde(default = "default_version")]
    pub version: u32,
    pub id: String,
    pub name: String,
    pub tasks: Vec<BatchTask>,
    pub continue_on_error: bool,
    pub email: EmailNotificationConfig,
    pub schedule: Option<ScheduleSpec>,
    pub last_run: Option<JobRunSummary>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AutomationJob {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            id: new_job_id(),
            name: "Untitled Batch Job".to_string(),
            tasks: Vec::new(),
            continue_on_error: false,
            email: EmailNotificationConfig::default(),
            schedule: None,
            last_run: None,
            extra: Map::new(),
        }
    }
}

impl AutomationJob {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}

/// Summary row returned when listing saved batch jobs.
#[derive(Clone, Debug, PartialEq)]
pub struct AutomationJobEntry {
    pub job: AutomationJob,
    pub path: PathBuf,
    pub modified_ms: u64,
}

fn smtp_aad(job_id: &str) -> String {
    format!("automation/{job_id}/smtp.password")
}

/// Encrypts an SMTP password for `job_id` using `key`. Passing `None` or `Some("")` clears it.
pub fn set_smtp_password(job: &mut AutomationJob, plain: Option<&str>, key: &Key) {
    let aad = smtp_aad(&job.id);
    job.email.password = plain
        .filter(|p| !p.is_empty())
        .map(|p| key.encrypt(&aad, p));
}

/// Decrypts the SMTP password stored in `job` using `key`.
pub fn reveal_smtp_password(job: &AutomationJob, key: &Key) -> Result<Option<String>, CryptoError> {
    let aad = smtp_aad(&job.id);
    job.email
        .password
        .as_ref()
        .map(|secret| key.decrypt(&aad, secret))
        .transpose()
}

pub fn automation_dir() -> PathBuf {
    automation_dir_in(&paths::config_dir())
}

pub fn automation_dir_in(root: &Path) -> PathBuf {
    root.join("automation")
}

pub fn runs_dir_in(root: &Path) -> PathBuf {
    automation_dir_in(root).join("runs")
}

pub fn job_path(job_id: &str) -> PathBuf {
    job_path_in(&paths::config_dir(), job_id)
}

pub fn job_path_in(root: &Path, job_id: &str) -> PathBuf {
    automation_dir_in(root).join(format!("{}.json", encode_segment(job_id)))
}

pub fn list_jobs() -> Vec<AutomationJobEntry> {
    list_jobs_in(&paths::config_dir())
}

pub fn list_jobs_in(root: &Path) -> Vec<AutomationJobEntry> {
    let dir = automation_dir_in(root);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Some(job) = JsonStore::new(&path).load_optional::<AutomationJob>() {
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            out.push(AutomationJobEntry {
                job,
                path,
                modified_ms,
            });
        }
    }
    out.sort_by(|a, b| {
        a.job
            .name
            .to_lowercase()
            .cmp(&b.job.name.to_lowercase())
            .then_with(|| a.job.id.cmp(&b.job.id))
    });
    out
}

pub fn load_job(job_id: &str) -> io::Result<AutomationJob> {
    load_job_in(&paths::config_dir(), job_id)
}

pub fn load_job_in(root: &Path, job_id: &str) -> io::Result<AutomationJob> {
    let path = job_path_in(root, job_id);
    if crate::migration::has_incompatible_version(&path, CURRENT_VERSION) {
        return Err(io::Error::other(format!(
            "incompatible automation job version in {}",
            path.display()
        )));
    }
    let bytes = std::fs::read(&path)?;
    serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn save_job(job: &AutomationJob) -> io::Result<PathBuf> {
    save_job_in(&paths::config_dir(), job)
}

pub fn save_job_in(root: &Path, job: &AutomationJob) -> io::Result<PathBuf> {
    let path = job_path_in(root, &job.id);
    JsonStore::new(&path).save(job)?;
    Ok(path)
}

pub fn delete_job(job_id: &str) -> io::Result<()> {
    delete_job_in(&paths::config_dir(), job_id)
}

pub fn delete_job_in(root: &Path, job_id: &str) -> io::Result<()> {
    let path = job_path_in(root, job_id);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

pub fn format_timestamp_ms(ms: u64) -> String {
    if ms == 0 {
        return "-".to_string();
    }
    let Ok(ts) = jiff::Timestamp::from_millisecond(i64::try_from(ms).unwrap_or(i64::MAX)) else {
        return "-".to_string();
    };
    let z = ts.to_zoned(jiff::tz::TimeZone::system());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        z.year(),
        z.month(),
        z.day(),
        z.hour(),
        z.minute(),
    )
}

pub fn save_run_record_in(root: &Path, record: &JobRunRecord) -> io::Result<PathBuf> {
    let now = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC);
    let stamp = format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        now.year(),
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
    );
    let filename = format!("{}-{stamp}.json", encode_segment(&record.job_id));
    let path = runs_dir_in(root).join(filename);
    let bytes = serde_json::to_vec_pretty(record).map_err(|e| io::Error::other(e.to_string()))?;
    paths::write_atomic(&path, &bytes)?;
    Ok(path)
}

pub fn load_latest_run_record_in(root: &Path, job_id: &str) -> Option<JobRunRecord> {
    if let Ok(job) = load_job_in(root, job_id)
        && let Some(log_path) = job.last_run.and_then(|r| r.log_path)
        && let Ok(bytes) = std::fs::read(&log_path)
        && let Ok(rec) = serde_json::from_slice::<JobRunRecord>(&bytes)
    {
        return Some(rec);
    }
    let dir = runs_dir_in(root);
    let prefix = format!("{}-", encode_segment(job_id));
    let entries = std::fs::read_dir(&dir).ok()?;
    let mut matches: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.starts_with(&prefix) && name.ends_with(".json")).then(|| e.path())
        })
        .collect();
    matches.sort();
    let latest = matches.pop()?;
    let bytes = std::fs::read(latest).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Discovers all saved `.sql` queries under `profiles/<connection_id>/<db>[/<schema>]/*.sql`.
pub fn discover_saved_queries_in(root: &Path, connection_id: &str) -> Vec<ObjectRef> {
    let conn_dir = paths::profile_dir_in(root, connection_id);
    let Ok(db_entries) = std::fs::read_dir(&conn_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for db_entry in db_entries.flatten() {
        let Ok(db_meta) = db_entry.metadata() else {
            continue;
        };
        if !db_meta.is_dir() {
            continue;
        }
        let db_seg = db_entry.file_name().to_string_lossy().into_owned();
        if db_seg.starts_with('.') {
            continue;
        }
        let database = decode_segment(&db_seg);
        let Ok(inner_entries) = std::fs::read_dir(db_entry.path()) else {
            continue;
        };
        for inner in inner_entries.flatten() {
            let Ok(meta) = inner.metadata() else {
                continue;
            };
            let fname = inner.file_name().to_string_lossy().into_owned();
            if meta.is_file() {
                if let Some(stem) = fname.strip_suffix(".sql") {
                    out.push(ObjectRef {
                        scope: Scope::new(connection_id, database.clone(), None),
                        kind: crate::object::ObjectKind::Query,
                        name: decode_segment(stem),
                    });
                }
            } else if meta.is_dir() && !fname.starts_with('.') {
                let schema = decode_segment(&fname);
                if let Ok(schema_files) = std::fs::read_dir(inner.path()) {
                    for f in schema_files.flatten() {
                        if !f.metadata().is_ok_and(|m| m.is_file()) {
                            continue;
                        }
                        let qname = f.file_name().to_string_lossy().into_owned();
                        if let Some(stem) = qname.strip_suffix(".sql") {
                            out.push(ObjectRef {
                                scope: Scope::new(
                                    connection_id,
                                    database.clone(),
                                    Some(schema.clone()),
                                ),
                                kind: crate::object::ObjectKind::Query,
                                name: decode_segment(stem),
                            });
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| {
        a.scope
            .database
            .cmp(&b.scope.database)
            .then_with(|| a.scope.schema.cmp(&b.scope.schema))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_round_trip_and_smtp_secret_aad() {
        let root = std::env::temp_dir().join(format!(
            "naviduck-auto-model-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let mut job = AutomationJob::new("Nightly Pipeline");
        job.continue_on_error = true;
        job.tasks.push(BatchTask::new(BatchTaskKind::Backup {
            connection_id: "c-1".into(),
            profile_name: "daily".into(),
        }));
        job.tasks.push(BatchTask::new(BatchTaskKind::Query {
            object: ObjectRef {
                scope: Scope::new("c-1", "app", None),
                kind: crate::object::ObjectKind::Query,
                name: "cleanup".into(),
            },
        }));
        let key = Key::random();
        set_smtp_password(&mut job, Some("s3cr3t"), &key);
        assert_eq!(
            reveal_smtp_password(&job, &key).unwrap().as_deref(),
            Some("s3cr3t")
        );

        save_job_in(&root, &job).unwrap();
        let loaded = load_job_in(&root, &job.id).unwrap();
        assert_eq!(loaded, job);
        assert_eq!(list_jobs_in(&root).len(), 1);

        // Wrong key or tampered job_id fails AAD check.
        let mut moved = loaded.clone();
        moved.id = "job-other".into();
        assert!(reveal_smtp_password(&moved, &key).is_err());

        delete_job_in(&root, &job.id).unwrap();
        assert!(list_jobs_in(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_saved_queries_across_db_and_schema_folders() {
        let root = std::env::temp_dir().join(format!(
            "naviduck-auto-queries-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let q1 = paths::profile_dir_in(&root, "c-1")
            .join("main")
            .join("report.sql");
        let q2 = paths::profile_dir_in(&root, "c-1")
            .join("pgdb")
            .join("public")
            .join("audit.sql");
        let ignored = paths::profile_dir_in(&root, "c-1")
            .join("main")
            .join(".backups")
            .join("x.sql");
        for p in [&q1, &q2, &ignored] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "SELECT 1;").unwrap();
        }
        let found = discover_saved_queries_in(&root, "c-1");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "report");
        assert_eq!(found[0].scope.schema, None);
        assert_eq!(found[1].name, "audit");
        assert_eq!(found[1].scope.schema.as_deref(), Some("public"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
