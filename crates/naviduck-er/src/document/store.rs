use std::path::{Path, PathBuf};

use naviduck_model::paths::{config_dir, write_atomic};
use uuid::Uuid;

use super::{NMODEL_VERSION, WorkspaceDoc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub id: Uuid,
    pub name: String,
    pub path: PathBuf,
    pub modified_ms: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelLoadError {
    #[error("could not read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid .nmodel JSON in {path}: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("missing version field in {path}")]
    MissingVersion { path: PathBuf },
    #[error("unsupported .nmodel version {found} in {path} (expected {expected})")]
    UnsupportedVersion {
        path: PathBuf,
        found: u64,
        expected: u32,
    },
}

pub fn models_dir() -> PathBuf {
    config_dir().join("models")
}

pub fn internal_workspace_path(id: Uuid) -> PathBuf {
    models_dir().join(format!("{id}.nmodel"))
}

pub fn load_workspace(path: &Path) -> Result<WorkspaceDoc, ModelLoadError> {
    let bytes = std::fs::read(path).map_err(|source| ModelLoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let raw: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|source| ModelLoadError::Json {
            path: path.to_path_buf(),
            source,
        })?;
    let Some(version_val) = raw.get("version") else {
        return Err(ModelLoadError::MissingVersion {
            path: path.to_path_buf(),
        });
    };
    let Some(version_num) = version_val.as_u64() else {
        return Err(ModelLoadError::MissingVersion {
            path: path.to_path_buf(),
        });
    };
    if version_num != u64::from(NMODEL_VERSION) {
        return Err(ModelLoadError::UnsupportedVersion {
            path: path.to_path_buf(),
            found: version_num,
            expected: NMODEL_VERSION,
        });
    }
    serde_json::from_value(raw).map_err(|source| ModelLoadError::Json {
        path: path.to_path_buf(),
        source,
    })
}

pub fn save_workspace(path: &Path, doc: &mut WorkspaceDoc) -> anyhow::Result<()> {
    doc.version = NMODEL_VERSION;
    doc.updated_at = jiff::Timestamp::now().to_string();
    doc.autosave = None;
    let json = serde_json::to_vec_pretty(doc)?;
    write_atomic(path, &json)?;
    Ok(())
}

pub fn list_internal_workspaces() -> Vec<WorkspaceEntry> {
    let dir = models_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("nmodel") {
            continue;
        }
        let modified_ms = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if let Ok(doc) = load_workspace(&path) {
            out.push(WorkspaceEntry {
                id: doc.id,
                name: doc.name,
                path,
                modified_ms,
            });
        }
    }
    out.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

pub fn delete_internal_workspace(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

pub fn rename_internal_workspace(path: &Path, new_name: &str) -> anyhow::Result<WorkspaceDoc> {
    let mut doc = load_workspace(path)?;
    doc.name = new_name.trim().to_string();
    save_workspace(path, &mut doc)?;
    Ok(doc)
}

pub fn format_modified_ms(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let secs = ms / 1000;
    let Ok(ts) = jiff::Timestamp::from_second(secs) else {
        return String::new();
    };
    let zoned = ts.to_zoned(jiff::tz::TimeZone::system());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        zoned.year(),
        zoned.month(),
        zoned.day(),
        zoned.hour(),
        zoned.minute()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::model::{Model, ModelingMethod, PhysicalSpec};

    #[test]
    fn nmodel_round_trips_and_rejects_corrupt_or_unknown_version_without_overwriting() {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-nmodel-test-{}-{}",
            std::process::id(),
            Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ws.nmodel");

        let mut doc = WorkspaceDoc::new("Sales");
        doc.models.push(Model::new_physical(
            "Core",
            PhysicalSpec {
                method: ModelingMethod::Relational,
                target_driver: "mysql".into(),
                target_version: "8.4".into(),
            },
            None,
        ));
        save_workspace(&path, &mut doc).unwrap();
        let loaded = load_workspace(&path).unwrap();
        assert_eq!(loaded.name, "Sales");
        assert_eq!(loaded.models.len(), 1);

        let bad_ver = dir.join("future.nmodel");
        let original = br#"{"version":99,"id":"00000000-0000-0000-0000-000000000001","name":"X"}"#;
        std::fs::write(&bad_ver, original).unwrap();
        let err = load_workspace(&bad_ver).unwrap_err();
        assert!(matches!(
            err,
            ModelLoadError::UnsupportedVersion { found: 99, .. }
        ));
        assert_eq!(std::fs::read(&bad_ver).unwrap(), original);

        let corrupt = dir.join("corrupt.nmodel");
        std::fs::write(&corrupt, b"{not json").unwrap();
        let err = load_workspace(&corrupt).unwrap_err();
        assert!(matches!(err, ModelLoadError::Json { .. }));
        assert_eq!(std::fs::read(&corrupt).unwrap(), b"{not json");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
