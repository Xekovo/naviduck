//! Configuration directory versioning and sequential startup migration (F-REL-004).
//!
//! Pure filesystem and JSON-DOM logic without GPUI dependencies so headless tools and unit tests
//! can run and verify migrations directly. See `docs/design/10-shell.md` §11.1.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};

use crate::paths;

/// Current schema version for all managed configuration files.
pub const CURRENT_VERSION: u32 = 1;

static BACKUP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Managed configuration file types (10-shell.md §11.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConfigKind {
    Settings,
    State,
    Connections,
    Favorites,
    Snippets,
    Plugins,
    VirtualGroups,
    ColumnWidths,
    AutomationJob,
    AiConfig,
    AiActions,
}

/// Summary of one file that was upgraded during a migration run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigratedFile {
    pub kind: ConfigKind,
    /// Relative path inside the configuration root directory.
    pub path: PathBuf,
    /// `None` when the source file had no `"version"` field (or used the legacy array shape).
    pub from_version: Option<u32>,
    pub to_version: u32,
}

/// Reason a configuration file could not be migrated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailureKind {
    Io,
    InvalidJson,
    InvalidVersion,
    FutureVersion { found: u64, supported: u32 },
    UnexpectedFormat,
    BackupFailed,
    StepFailed,
    WriteFailed,
}

/// Failure record for one file; the original file on disk is left untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationFailure {
    pub path: PathBuf,
    pub kind: FailureKind,
    pub detail: String,
}

/// Result of running startup migration across a configuration directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Backup directory created for this run, if at least one file needed migration.
    pub backup_dir: Option<PathBuf>,
    pub migrated: Vec<MigratedFile>,
    pub failures: Vec<MigrationFailure>,
}

impl MigrationReport {
    pub fn has_failures(&self) -> bool {
        !self.failures.is_empty()
    }

    pub fn has_failure_for(&self, rel_path: &Path) -> bool {
        self.failures.iter().any(|f| f.path == rel_path)
    }
}

type StepFn = fn(&mut Value) -> Result<(), String>;

struct Pipeline {
    kind: ConfigKind,
    target_version: u32,
    legacy_to_v1: StepFn,
    steps: &'static [(u32, StepFn)],
}

const OBJECT_PIPELINES: &[(&str, Pipeline)] = &[
    (
        "settings.json",
        Pipeline {
            kind: ConfigKind::Settings,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
    (
        "state.json",
        Pipeline {
            kind: ConfigKind::State,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
    (
        "connections.json",
        Pipeline {
            kind: ConfigKind::Connections,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
    (
        "favorites.json",
        Pipeline {
            kind: ConfigKind::Favorites,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
    (
        "snippets.json",
        Pipeline {
            kind: ConfigKind::Snippets,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_snippets_to_v1,
            steps: &[],
        },
    ),
    (
        "plugins.json",
        Pipeline {
            kind: ConfigKind::Plugins,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
    (
        "ai.json",
        Pipeline {
            kind: ConfigKind::AiConfig,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
    (
        "ai_actions.json",
        Pipeline {
            kind: ConfigKind::AiActions,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
];

const PROFILE_PIPELINES: &[(&str, Pipeline)] = &[
    (
        ".vgroups.json",
        Pipeline {
            kind: ConfigKind::VirtualGroups,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
    (
        ".column-widths.json",
        Pipeline {
            kind: ConfigKind::ColumnWidths,
            target_version: CURRENT_VERSION,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[],
        },
    ),
];

const AUTOMATION_JOB_PIPELINE: Pipeline = Pipeline {
    kind: ConfigKind::AutomationJob,
    target_version: CURRENT_VERSION,
    legacy_to_v1: legacy_object_to_v1,
    steps: &[],
};

enum DetectedVersion {
    LegacyV1,
    Versioned(u32),
}

enum VersionParse {
    Missing,
    Valid(u32),
    Invalid(String),
    Future(u64),
}

/// Migrates all versioned configuration files inside `root`.
///
/// Files already at `CURRENT_VERSION` are left byte-for-byte untouched and no backup directory
/// is created. Individual file failures preserve the original file on disk and are collected in
/// [`MigrationReport::failures`] without halting migration of unrelated files.
pub fn migrate_config_dir(root: &Path) -> MigrationReport {
    let mut report = MigrationReport::default();
    if !root.exists() {
        return report;
    }

    let mut backups = BackupSession::new(root);

    for (name, pipeline) in OBJECT_PIPELINES {
        migrate_entry(root, Path::new(name), pipeline, &mut backups, &mut report);
    }

    let profiles_dir = root.join("profiles");
    if profiles_dir.exists() {
        match std::fs::read_dir(&profiles_dir) {
            Ok(entries) => {
                let mut dirs: Vec<std::ffi::OsString> = entries
                    .flatten()
                    .filter(|entry| entry.path().is_dir())
                    .map(|entry| entry.file_name())
                    .collect();
                dirs.sort();

                for dir_name in dirs {
                    for (file_name, pipeline) in PROFILE_PIPELINES {
                        let rel = PathBuf::from("profiles").join(&dir_name).join(file_name);
                        migrate_entry(root, &rel, pipeline, &mut backups, &mut report);
                    }
                }
            }
            Err(err) => {
                report.failures.push(MigrationFailure {
                    path: PathBuf::from("profiles"),
                    kind: FailureKind::Io,
                    detail: err.to_string(),
                });
            }
        }
    }

    let automation_dir = root.join("automation");
    if automation_dir.exists() {
        match std::fs::read_dir(&automation_dir) {
            Ok(entries) => {
                let mut files: Vec<std::ffi::OsString> = entries
                    .flatten()
                    .filter(|entry| {
                        entry.path().is_file()
                            && entry.path().extension().and_then(|e| e.to_str()) == Some("json")
                    })
                    .map(|entry| entry.file_name())
                    .collect();
                files.sort();
                for file_name in files {
                    let rel = PathBuf::from("automation").join(&file_name);
                    migrate_entry(
                        root,
                        &rel,
                        &AUTOMATION_JOB_PIPELINE,
                        &mut backups,
                        &mut report,
                    );
                }
            }
            Err(err) => {
                report.failures.push(MigrationFailure {
                    path: PathBuf::from("automation"),
                    kind: FailureKind::Io,
                    detail: err.to_string(),
                });
            }
        }
    }

    report.backup_dir = backups.dir;
    report
}

/// Returns `true` if `path` exists as valid JSON whose top-level `"version"` is invalid (`0` or
/// non-positive integer) or strictly newer than `supported`. Stores use this to avoid overwriting
/// newer or incompatible files on disk.
pub fn has_incompatible_version(path: &Path, supported: u32) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    matches!(
        parse_version_field(&map, supported),
        VersionParse::Invalid(_) | VersionParse::Future(_)
    )
}

fn migrate_entry(
    root: &Path,
    rel_path: &Path,
    pipeline: &Pipeline,
    backups: &mut BackupSession,
    report: &mut MigrationReport,
) {
    let full_path = root.join(rel_path);
    let raw_bytes = match std::fs::read(&full_path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return,
        Err(err) => {
            report.failures.push(MigrationFailure {
                path: rel_path.to_path_buf(),
                kind: FailureKind::Io,
                detail: err.to_string(),
            });
            return;
        }
    };

    let mut value: Value = match serde_json::from_slice(&raw_bytes) {
        Ok(v) => v,
        Err(err) => {
            report.failures.push(MigrationFailure {
                path: rel_path.to_path_buf(),
                kind: FailureKind::InvalidJson,
                detail: err.to_string(),
            });
            return;
        }
    };

    let detected = match detect_version(pipeline, &value) {
        Ok(v) => v,
        Err(failure) => {
            report.failures.push(MigrationFailure {
                path: rel_path.to_path_buf(),
                kind: failure.0,
                detail: failure.1,
            });
            return;
        }
    };

    let (from_version, mut current_version) = match detected {
        DetectedVersion::LegacyV1 => {
            if let Err(detail) = (pipeline.legacy_to_v1)(&mut value) {
                report.failures.push(MigrationFailure {
                    path: rel_path.to_path_buf(),
                    kind: FailureKind::StepFailed,
                    detail,
                });
                return;
            }
            (None, 1)
        }
        DetectedVersion::Versioned(v) if v == pipeline.target_version => {
            // Already at target version: leave file untouched and skip backup.
            return;
        }
        DetectedVersion::Versioned(v) => (Some(v), v),
    };

    while current_version < pipeline.target_version {
        let Some((_, step)) = pipeline
            .steps
            .iter()
            .find(|(from, _)| *from == current_version)
        else {
            report.failures.push(MigrationFailure {
                path: rel_path.to_path_buf(),
                kind: FailureKind::StepFailed,
                detail: format!(
                    "missing migration step from v{current_version} to v{}",
                    current_version + 1
                ),
            });
            return;
        };

        if let Err(detail) = step(&mut value) {
            report.failures.push(MigrationFailure {
                path: rel_path.to_path_buf(),
                kind: FailureKind::StepFailed,
                detail,
            });
            return;
        }
        current_version += 1;
        set_version_field(&mut value, current_version);
    }

    let new_bytes = match serde_json::to_vec_pretty(&value) {
        Ok(bytes) => bytes,
        Err(err) => {
            report.failures.push(MigrationFailure {
                path: rel_path.to_path_buf(),
                kind: FailureKind::StepFailed,
                detail: err.to_string(),
            });
            return;
        }
    };

    if let Err(err) = backups.backup_file(rel_path, &raw_bytes) {
        report.failures.push(MigrationFailure {
            path: rel_path.to_path_buf(),
            kind: FailureKind::BackupFailed,
            detail: err.to_string(),
        });
        return;
    }

    if let Err(err) = paths::write_atomic(&full_path, &new_bytes) {
        report.failures.push(MigrationFailure {
            path: rel_path.to_path_buf(),
            kind: FailureKind::WriteFailed,
            detail: err.to_string(),
        });
        return;
    }

    report.migrated.push(MigratedFile {
        kind: pipeline.kind,
        path: rel_path.to_path_buf(),
        from_version,
        to_version: pipeline.target_version,
    });
}

fn detect_version(
    pipeline: &Pipeline,
    value: &Value,
) -> Result<DetectedVersion, (FailureKind, String)> {
    match (pipeline.kind, value) {
        (ConfigKind::Snippets, Value::Array(_)) => Ok(DetectedVersion::LegacyV1),
        (_, Value::Object(map)) => match parse_version_field(map, pipeline.target_version) {
            VersionParse::Missing => Ok(DetectedVersion::LegacyV1),
            VersionParse::Valid(v) => Ok(DetectedVersion::Versioned(v)),
            VersionParse::Invalid(detail) => Err((FailureKind::InvalidVersion, detail)),
            VersionParse::Future(found) => Err((
                FailureKind::FutureVersion {
                    found,
                    supported: pipeline.target_version,
                },
                format!(
                    "configuration version {found} is newer than supported version {}",
                    pipeline.target_version
                ),
            )),
        },
        (ConfigKind::Snippets, _) => Err((
            FailureKind::UnexpectedFormat,
            "snippets.json must be a JSON object or array".into(),
        )),
        _ => Err((
            FailureKind::UnexpectedFormat,
            "configuration root must be a JSON object".into(),
        )),
    }
}

fn parse_version_field(map: &Map<String, Value>, supported: u32) -> VersionParse {
    let Some(raw) = map.get("version") else {
        return VersionParse::Missing;
    };
    match raw.as_u64() {
        Some(0) => VersionParse::Invalid("version must be >= 1, found 0".into()),
        Some(n) if n > u64::from(supported) => VersionParse::Future(n),
        Some(n) => VersionParse::Valid(n as u32),
        None => VersionParse::Invalid(format!("version must be a positive integer, found {raw}")),
    }
}

fn legacy_object_to_v1(value: &mut Value) -> Result<(), String> {
    let Some(map) = value.as_object_mut() else {
        return Err("expected JSON object".into());
    };
    map.insert("version".into(), Value::from(1));
    Ok(())
}

fn legacy_snippets_to_v1(value: &mut Value) -> Result<(), String> {
    match value {
        Value::Array(items) => {
            let mut map = Map::new();
            map.insert("version".into(), Value::from(1));
            map.insert("snippets".into(), Value::Array(std::mem::take(items)));
            *value = Value::Object(map);
            Ok(())
        }
        Value::Object(map) => {
            map.insert("version".into(), Value::from(1));
            Ok(())
        }
        _ => Err("expected JSON array or object for snippets.json".into()),
    }
}

fn set_version_field(value: &mut Value, version: u32) {
    if let Some(map) = value.as_object_mut() {
        map.insert("version".into(), Value::from(version));
    }
}

struct BackupSession {
    root: PathBuf,
    dir: Option<PathBuf>,
}

impl BackupSession {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            dir: None,
        }
    }

    fn ensure_dir(&mut self) -> io::Result<&Path> {
        if self.dir.is_none() {
            let now = jiff::Timestamp::now();
            let utc = now.to_zoned(jiff::tz::TimeZone::UTC);
            let stamp = format!(
                "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
                utc.year(),
                utc.month(),
                utc.day(),
                utc.hour(),
                utc.minute(),
                utc.second()
            );
            let backups_root = self.root.join("backups");
            std::fs::create_dir_all(&backups_root)?;
            let dir = loop {
                let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
                let candidate = backups_root.join(format!("migration-{stamp}-{seq}"));
                match std::fs::create_dir(&candidate) {
                    Ok(()) => break candidate,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(err) => return Err(err),
                }
            };
            self.dir = Some(dir);
        }
        Ok(self.dir.as_deref().unwrap())
    }

    fn backup_file(&mut self, rel_path: &Path, raw_bytes: &[u8]) -> io::Result<PathBuf> {
        let dir = self.ensure_dir()?.to_path_buf();
        let dest = dir.join(rel_path);
        paths::write_atomic(&dest, raw_bytes)?;
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "naviduck-migration-{label}-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let _ =
                    std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o755));
                if let Ok(entries) = std::fs::read_dir(self.path.join("profiles")) {
                    for entry in entries.flatten() {
                        let _ = std::fs::set_permissions(
                            entry.path(),
                            std::fs::Permissions::from_mode(0o755),
                        );
                    }
                }
            }
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn missing_config_dir_is_a_no_op() {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-migration-missing-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let report = migrate_config_dir(&dir);
        assert_eq!(report, MigrationReport::default());
        assert!(!dir.exists());
    }

    #[test]
    fn v1_files_pass_through_untouched_without_backups() {
        let temp = TempDir::new("v1-pass");
        let root = &temp.path;
        let files = [
            (
                "settings.json",
                r#"{"version":1,"appearance":"dark","custom_keep":42}"#,
            ),
            ("state.json", r#"{"version":1,"show_toolbar":false}"#),
            (
                "connections.json",
                r#"{"version":1,"crypto":{"kind":"machine"},"groups":[],"connections":[]}"#,
            ),
            (
                "favorites.json",
                r#"{"version":1,"favorites":[],"recent":[]}"#,
            ),
            ("snippets.json", r#"{"version":1,"snippets":[]}"#),
            ("profiles/c-1/.vgroups.json", r#"{"version":1,"groups":[]}"#),
            (
                "profiles/c-1/.column-widths.json",
                r#"{"version":1,"tables":{}}"#,
            ),
        ];
        for (rel, body) in files {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
        }

        let report = migrate_config_dir(root);
        assert!(!report.has_failures());
        assert!(report.migrated.is_empty());
        assert!(report.backup_dir.is_none());
        assert!(!root.join("backups").exists());

        for (rel, body) in files {
            assert_eq!(std::fs::read_to_string(root.join(rel)).unwrap(), body);
        }
    }

    #[test]
    fn legacy_fixtures_migrate_with_backups_and_preserve_all_fields() {
        let temp = TempDir::new("legacy");
        let root = &temp.path;

        let fixtures = [
            (
                "settings.json",
                r#"{"appearance":"dark","theme":"naviduck","extra_setting":"keep"}"#,
            ),
            (
                "state.json",
                r#"{"show_toolbar":false,"show_status_bar":true,"future_dock":{"x":1}}"#,
            ),
            (
                "connections.json",
                r#"{
                    "crypto":{"kind":"machine"},
                    "groups":[{"id":"g-1","name":"Prod","parent":null,"custom_g":true}],
                    "connections":[{
                        "id":"c-1",
                        "name":"local",
                        "driver":"mysql",
                        "general":{"host":"localhost","port":3306,"user":"root","save_password":true,"password":{"nonce":"abc","ct":"def"}},
                        "profiles":[{"name":"readonly","general":{"host":"ro","port":3306,"user":"ro","save_password":true,"password":{"nonce":"n2","ct":"c2"}}}],
                        "extra_conn":99
                    }],
                    "extra_top":"preserved"
                }"#,
            ),
            (
                "favorites.json",
                r#"{"favorites":[{"name":"users","object":{"scope":{"connection":"c-1","database":"app","schema":null},"kind":"table","name":"users"},"id":1}],"recent":[]}"#,
            ),
            (
                "snippets.json",
                r#"[{"id":"s-1","name":"count","driver":"mysql","tags":["q"],"note":"","code":"SELECT COUNT(*) FROM ${t};"}]"#,
            ),
            (
                "profiles/c-1/.vgroups.json",
                r#"{"groups":[{"id":"vg-1","name":"Core","database":"app","kind":"table","members":["users"]}]}"#,
            ),
            (
                "profiles/c-1/.column-widths.json",
                r#"{"tables":{"app\u001f\u001fusers":{"id":84.0}}}"#,
            ),
        ];

        // Excluded files must never be modified or backed up.
        let excluded = [
            ("autosave/ed-1.json", r#"{"id":"ed-1","text":"SELECT 1"}"#),
            (
                "profiles/c-1/.outline/app.json",
                r#"{"schemas":[],"tables":[],"functions":[]}"#,
            ),
            ("profiles/c-1/app/q1.sql", "SELECT 1;\n"),
            ("machine-key", "0123456789abcdef0123456789abcdef"),
        ];

        for (rel, body) in fixtures.iter().chain(excluded.iter()) {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
        }

        let report = migrate_config_dir(root);
        assert!(
            !report.has_failures(),
            "unexpected failures: {:?}",
            report.failures
        );
        assert_eq!(report.migrated.len(), fixtures.len());
        let backup_dir = report.backup_dir.as_ref().expect("backup dir created");
        assert!(backup_dir.is_dir());

        for (rel, original) in &fixtures {
            let migrated_text = std::fs::read_to_string(root.join(rel)).unwrap();
            let parsed: Value = serde_json::from_str(&migrated_text).unwrap();
            assert_eq!(
                parsed.get("version").and_then(Value::as_u64),
                Some(1),
                "{rel}"
            );
            assert_eq!(
                std::fs::read_to_string(backup_dir.join(rel)).unwrap(),
                *original,
                "backup mismatch for {rel}"
            );
        }

        // Verify snippets array was wrapped without losing entries.
        let snippets_val: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("snippets.json")).unwrap())
                .unwrap();
        assert_eq!(
            snippets_val["snippets"][0]["code"].as_str(),
            Some("SELECT COUNT(*) FROM ${t};")
        );

        // Verify connections unknown fields and secrets survived intact.
        let conn_val: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("connections.json")).unwrap())
                .unwrap();
        assert_eq!(conn_val["extra_top"].as_str(), Some("preserved"));
        assert_eq!(conn_val["connections"][0]["extra_conn"].as_u64(), Some(99));
        assert_eq!(
            conn_val["connections"][0]["general"]["password"]["ct"].as_str(),
            Some("def")
        );
        assert_eq!(
            conn_val["connections"][0]["profiles"][0]["general"]["password"]["ct"].as_str(),
            Some("c2")
        );

        // Verify excluded files were neither modified nor backed up.
        for (rel, original) in excluded {
            assert_eq!(std::fs::read_to_string(root.join(rel)).unwrap(), original);
            assert!(!backup_dir.join(rel).exists());
        }

        // Idempotency: second run does nothing and creates no additional backup directory.
        let second = migrate_config_dir(root);
        assert!(!second.has_failures());
        assert!(second.migrated.is_empty());
        assert!(second.backup_dir.is_none());
        let backup_runs = std::fs::read_dir(root.join("backups")).unwrap().count();
        assert_eq!(backup_runs, 1);
    }

    #[test]
    fn failures_leave_original_files_untouched_and_report_details() {
        let temp = TempDir::new("failures");
        let root = &temp.path;

        let corrupt_settings = "{not valid json";
        let future_state = r#"{"version":99,"future_field":"keep-me"}"#;
        let zero_conns = r#"{"version":0,"connections":[]}"#;
        let bad_snippets = r#""not-array-or-object""#;
        let valid_legacy_fav = r#"{"favorites":[],"recent":[]}"#;

        std::fs::write(root.join("settings.json"), corrupt_settings).unwrap();
        std::fs::write(root.join("state.json"), future_state).unwrap();
        std::fs::write(root.join("connections.json"), zero_conns).unwrap();
        std::fs::write(root.join("snippets.json"), bad_snippets).unwrap();
        std::fs::write(root.join("favorites.json"), valid_legacy_fav).unwrap();

        let report = migrate_config_dir(root);
        assert_eq!(report.failures.len(), 4);
        assert_eq!(report.migrated.len(), 1);
        assert_eq!(report.migrated[0].path, PathBuf::from("favorites.json"));

        // Original failing files remain byte-for-byte intact.
        assert_eq!(
            std::fs::read_to_string(root.join("settings.json")).unwrap(),
            corrupt_settings
        );
        assert_eq!(
            std::fs::read_to_string(root.join("state.json")).unwrap(),
            future_state
        );
        assert_eq!(
            std::fs::read_to_string(root.join("connections.json")).unwrap(),
            zero_conns
        );
        assert_eq!(
            std::fs::read_to_string(root.join("snippets.json")).unwrap(),
            bad_snippets
        );

        assert!(matches!(
            report
                .failures
                .iter()
                .find(|f| f.path == Path::new("settings.json"))
                .unwrap()
                .kind,
            FailureKind::InvalidJson
        ));
        assert!(matches!(
            report
                .failures
                .iter()
                .find(|f| f.path == Path::new("state.json"))
                .unwrap()
                .kind,
            FailureKind::FutureVersion {
                found: 99,
                supported: 1
            }
        ));
        assert!(matches!(
            report
                .failures
                .iter()
                .find(|f| f.path == Path::new("connections.json"))
                .unwrap()
                .kind,
            FailureKind::InvalidVersion
        ));
        assert!(matches!(
            report
                .failures
                .iter()
                .find(|f| f.path == Path::new("snippets.json"))
                .unwrap()
                .kind,
            FailureKind::UnexpectedFormat
        ));

        assert!(has_incompatible_version(
            &root.join("state.json"),
            CURRENT_VERSION
        ));
        assert!(has_incompatible_version(
            &root.join("connections.json"),
            CURRENT_VERSION
        ));
        assert!(!has_incompatible_version(
            &root.join("favorites.json"),
            CURRENT_VERSION
        ));
    }

    #[test]
    fn backup_failure_aborts_migration_and_preserves_original_file() {
        let temp = TempDir::new("backup-blocked");
        let root = &temp.path;
        let original = r#"{"appearance":"light"}"#;
        std::fs::write(root.join("settings.json"), original).unwrap();
        // Blocking `<config_dir>/backups` with a regular file forces BackupSession to fail.
        std::fs::write(root.join("backups"), b"blocker").unwrap();

        let report = migrate_config_dir(root);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].kind, FailureKind::BackupFailed);
        assert!(report.migrated.is_empty());
        assert_eq!(
            std::fs::read_to_string(root.join("settings.json")).unwrap(),
            original
        );
    }

    #[cfg(unix)]
    #[test]
    fn write_failure_preserves_original_file() {
        use std::os::unix::fs::PermissionsExt as _;

        let temp = TempDir::new("write-blocked");
        let root = &temp.path;
        let profile = root.join("profiles").join("c-readonly");
        std::fs::create_dir_all(&profile).unwrap();
        let original = r#"{"groups":[]}"#;
        let vgroups = profile.join(".vgroups.json");
        std::fs::write(&vgroups, original).unwrap();

        // Make only the profile dir read-only so `backups/` succeeds while writing `.vgroups.json` fails.
        std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o555)).unwrap();
        let probe = tempfile::NamedTempFile::new_in(&profile);
        let dir_is_read_only = probe.is_err();
        drop(probe);

        if dir_is_read_only {
            let report = migrate_config_dir(root);
            assert_eq!(report.failures.len(), 1);
            assert_eq!(report.failures[0].kind, FailureKind::WriteFailed);
            assert!(report.migrated.is_empty());
            assert_eq!(std::fs::read_to_string(&vgroups).unwrap(), original);
            assert!(report.backup_dir.is_some());
        }
    }

    #[test]
    fn sequential_pipeline_runs_steps_in_order_and_aborts_cleanly_on_step_error() {
        fn step_1_to_2(value: &mut Value) -> Result<(), String> {
            let map = value.as_object_mut().unwrap();
            map.insert("step2".into(), Value::from(true));
            Ok(())
        }
        fn step_2_to_3(value: &mut Value) -> Result<(), String> {
            let map = value.as_object_mut().unwrap();
            if map.get("fail_step3").and_then(Value::as_bool) == Some(true) {
                return Err("injected step failure".into());
            }
            map.insert("step3".into(), Value::from(true));
            Ok(())
        }

        let temp = TempDir::new("sequential");
        let root = &temp.path;
        std::fs::write(root.join("ok.json"), r#"{"name":"alpha"}"#).unwrap();
        std::fs::write(root.join("fail.json"), r#"{"version":1,"fail_step3":true}"#).unwrap();

        let ok_pipe = Pipeline {
            kind: ConfigKind::Settings,
            target_version: 3,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[(1, step_1_to_2), (2, step_2_to_3)],
        };
        let fail_pipe = Pipeline {
            kind: ConfigKind::State,
            target_version: 3,
            legacy_to_v1: legacy_object_to_v1,
            steps: &[(1, step_1_to_2), (2, step_2_to_3)],
        };

        let mut backups = BackupSession::new(root);
        let mut report = MigrationReport::default();
        migrate_entry(
            root,
            Path::new("ok.json"),
            &ok_pipe,
            &mut backups,
            &mut report,
        );
        migrate_entry(
            root,
            Path::new("fail.json"),
            &fail_pipe,
            &mut backups,
            &mut report,
        );

        assert_eq!(report.migrated.len(), 1);
        assert_eq!(report.migrated[0].from_version, None);
        assert_eq!(report.migrated[0].to_version, 3);
        let ok_val: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("ok.json")).unwrap()).unwrap();
        assert_eq!(ok_val["version"], 3);
        assert_eq!(ok_val["step2"], true);
        assert_eq!(ok_val["step3"], true);
        assert_eq!(ok_val["name"], "alpha");

        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].kind, FailureKind::StepFailed);
        assert_eq!(
            std::fs::read_to_string(root.join("fail.json")).unwrap(),
            r#"{"version":1,"fail_step3":true}"#
        );
    }

    #[test]
    fn plugins_json_migrates_legacy_and_isolates_future_versions() {
        let temp = TempDir::new("plugins-v1");
        let root = &temp.path;
        std::fs::write(
            root.join("plugins.json"),
            r#"{"plugins":{"com.example.hello":{"enabled":true}}}"#,
        )
        .unwrap();

        let report = migrate_config_dir(root);
        assert!(!report.has_failures());
        assert_eq!(report.migrated.len(), 1);
        assert_eq!(report.migrated[0].kind, ConfigKind::Plugins);
        assert_eq!(report.migrated[0].from_version, None);
        assert_eq!(report.migrated[0].to_version, 1);

        let migrated: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("plugins.json")).unwrap())
                .unwrap();
        assert_eq!(migrated["version"], 1);
        assert_eq!(migrated["plugins"]["com.example.hello"]["enabled"], true);

        // Idempotent rerun
        let second = migrate_config_dir(root);
        assert!(!second.has_failures());
        assert!(second.migrated.is_empty());

        // Future version must not be overwritten
        let future = r#"{"version":99,"plugins":{}}"#;
        std::fs::write(root.join("plugins.json"), future).unwrap();
        let third = migrate_config_dir(root);
        assert!(third.has_failure_for(Path::new("plugins.json")));
        assert_eq!(
            std::fs::read_to_string(root.join("plugins.json")).unwrap(),
            future
        );
    }

    #[test]
    fn automation_jobs_migrate_legacy_and_skip_runs_subdirectory() {
        let temp = TempDir::new("automation-v1");
        let root = &temp.path;
        let auto_dir = root.join("automation");
        let runs_dir = auto_dir.join("runs");
        std::fs::create_dir_all(&runs_dir).unwrap();

        std::fs::write(
            auto_dir.join("job-1.json"),
            r#"{"id":"job-1","name":"Nightly","tasks":[]}"#,
        )
        .unwrap();
        let run_log = r#"{"job_id":"job-1","summary":{}}"#;
        std::fs::write(runs_dir.join("job-1-20260101.json"), run_log).unwrap();

        let report = migrate_config_dir(root);
        assert!(!report.has_failures());
        assert_eq!(report.migrated.len(), 1);
        assert_eq!(report.migrated[0].kind, ConfigKind::AutomationJob);
        assert_eq!(
            report.migrated[0].path,
            PathBuf::from("automation/job-1.json")
        );

        let migrated: Value =
            serde_json::from_str(&std::fs::read_to_string(auto_dir.join("job-1.json")).unwrap())
                .unwrap();
        assert_eq!(migrated["version"], 1);
        assert_eq!(migrated["name"], "Nightly");

        // Run history in `automation/runs/` must remain untouched.
        assert_eq!(
            std::fs::read_to_string(runs_dir.join("job-1-20260101.json")).unwrap(),
            run_log
        );

        // Idempotent rerun.
        let second = migrate_config_dir(root);
        assert!(!second.has_failures());
        assert!(second.migrated.is_empty());

        // Future version preserved and reported.
        let future = r#"{"version":99,"id":"job-2","name":"Future"}"#;
        std::fs::write(auto_dir.join("job-2.json"), future).unwrap();
        let third = migrate_config_dir(root);
        assert!(third.has_failure_for(Path::new("automation/job-2.json")));
        assert_eq!(
            std::fs::read_to_string(auto_dir.join("job-2.json")).unwrap(),
            future
        );
    }

    #[test]
    fn ai_config_and_actions_migrate_legacy_and_preserve_future_versions() {
        let temp = TempDir::new("ai-v1");
        let root = &temp.path;
        std::fs::write(root.join("ai.json"), r#"{"assistants":[]}"#).unwrap();
        std::fs::write(root.join("ai_actions.json"), r#"{"actions":[]}"#).unwrap();

        let report = migrate_config_dir(root);
        assert!(!report.has_failures());
        assert_eq!(report.migrated.len(), 2);
        assert!(
            report
                .migrated
                .iter()
                .any(|m| m.kind == ConfigKind::AiConfig)
        );
        assert!(
            report
                .migrated
                .iter()
                .any(|m| m.kind == ConfigKind::AiActions)
        );

        let ai_val: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("ai.json")).unwrap()).unwrap();
        assert_eq!(ai_val["version"], 1);

        let future = r#"{"version":99,"assistants":[]}"#;
        std::fs::write(root.join("ai.json"), future).unwrap();
        let second = migrate_config_dir(root);
        assert!(second.has_failure_for(Path::new("ai.json")));
        assert_eq!(
            std::fs::read_to_string(root.join("ai.json")).unwrap(),
            future
        );
    }
}
