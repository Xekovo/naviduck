//! Versioned wizard profile persistence under `profiles/<conn_id>/.transfer/` (`F-IO-001`, `F-IO-002`).
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use std::fs;
use std::path::{Path, PathBuf};

use naviduck_model::paths::{config_dir, profile_dir_in, write_atomic};
use naviduck_model::queries::{decode_segment, encode_segment};
use naviduck_model::transfer::{
    ExportWizardProfileData, ImportWizardProfileData, TransferError, TransferProfile,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileSubdir {
    Export,
    Import,
}

impl ProfileSubdir {
    fn folder_name(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Import => "import",
        }
    }
}

pub fn profiles_dir_in(root: &Path, connection_id: &str, kind: ProfileSubdir) -> PathBuf {
    profile_dir_in(root, connection_id)
        .join(".transfer")
        .join(kind.folder_name())
}

pub fn profile_path_in(
    root: &Path,
    connection_id: &str,
    kind: ProfileSubdir,
    name: &str,
) -> PathBuf {
    profiles_dir_in(root, connection_id, kind).join(format!("{}.json", encode_segment(name.trim())))
}

pub fn list_profiles(connection_id: &str, kind: ProfileSubdir) -> Vec<String> {
    list_profiles_in(&config_dir(), connection_id, kind)
}

pub fn list_profiles_in(root: &Path, connection_id: &str, kind: ProfileSubdir) -> Vec<String> {
    let Ok(entries) = fs::read_dir(profiles_dir_in(root, connection_id, kind)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let _ = meta;
            let fname = e.file_name().to_string_lossy().into_owned();
            let stem = fname.strip_suffix(".json")?;
            Some(decode_segment(stem))
        })
        .collect();
    names.sort_by_key(|a| a.to_lowercase());
    names
}

pub fn save_export_profile(
    connection_id: &str,
    name: &str,
    data: ExportWizardProfileData,
) -> Result<PathBuf, TransferError> {
    save_export_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_export_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: ExportWizardProfileData,
) -> Result<PathBuf, TransferError> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(TransferError::InvalidOption(
            "profile name cannot be empty".into(),
        ));
    }
    let path = profile_path_in(root, connection_id, ProfileSubdir::Export, clean);
    let payload = TransferProfile::Export {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    let json = serde_json::to_vec_pretty(&payload)
        .map_err(|e| TransferError::InvalidOption(format!("profile encode error: {e}")))?;
    write_atomic(&path, &json)?;
    Ok(path)
}

pub fn load_export_profile(
    connection_id: &str,
    name: &str,
) -> Result<ExportWizardProfileData, TransferError> {
    load_export_profile_in(&config_dir(), connection_id, name)
}

pub fn load_export_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
) -> Result<ExportWizardProfileData, TransferError> {
    let path = profile_path_in(root, connection_id, ProfileSubdir::Export, name);
    load_profile_from_path(&path).and_then(|profile| match profile {
        TransferProfile::Export { version, data }
            if version <= TransferProfile::CURRENT_VERSION =>
        {
            Ok(data)
        }
        TransferProfile::Export { version, .. } => Err(TransferError::InvalidOption(format!(
            "unsupported export profile version {version}"
        ))),
        TransferProfile::Import { .. } => Err(TransferError::InvalidOption(
            "profile is an import configuration, not export".into(),
        )),
    })
}

pub fn save_import_profile(
    connection_id: &str,
    name: &str,
    data: ImportWizardProfileData,
) -> Result<PathBuf, TransferError> {
    save_import_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_import_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: ImportWizardProfileData,
) -> Result<PathBuf, TransferError> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(TransferError::InvalidOption(
            "profile name cannot be empty".into(),
        ));
    }
    let path = profile_path_in(root, connection_id, ProfileSubdir::Import, clean);
    let payload = TransferProfile::Import {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    let json = serde_json::to_vec_pretty(&payload)
        .map_err(|e| TransferError::InvalidOption(format!("profile encode error: {e}")))?;
    write_atomic(&path, &json)?;
    Ok(path)
}

pub fn load_import_profile(
    connection_id: &str,
    name: &str,
) -> Result<ImportWizardProfileData, TransferError> {
    load_import_profile_in(&config_dir(), connection_id, name)
}

pub fn load_import_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
) -> Result<ImportWizardProfileData, TransferError> {
    let path = profile_path_in(root, connection_id, ProfileSubdir::Import, name);
    load_profile_from_path(&path).and_then(|profile| match profile {
        TransferProfile::Import { version, data }
            if version <= TransferProfile::CURRENT_VERSION =>
        {
            Ok(data)
        }
        TransferProfile::Import { version, .. } => Err(TransferError::InvalidOption(format!(
            "unsupported import profile version {version}"
        ))),
        TransferProfile::Export { .. } => Err(TransferError::InvalidOption(
            "profile is an export configuration, not import".into(),
        )),
    })
}

fn load_profile_from_path(path: &Path) -> Result<TransferProfile, TransferError> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(|e| {
        TransferError::InvalidOption(format!(
            "failed to parse transfer profile '{}': {e}",
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{
        ExportObjectKind, ExportSourceObject, FormatOptions, ImportAdvancedOptions, ImportMode,
        TableMapping,
    };

    #[test]
    fn saves_lists_and_loads_versioned_export_and_import_profiles() {
        let root = std::env::temp_dir().join(format!("naviduck-prof-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let export_data = ExportWizardProfileData {
            format_id: "csv".into(),
            output_dir: "/tmp/out".into(),
            same_file: false,
            same_file_name: "bundle.csv".into(),
            encoding: "UTF-8".into(),
            add_timestamp: true,
            timestamp_format: "YYYYMMDD".into(),
            continue_on_error: false,
            options: FormatOptions::default_for("csv"),
            objects: vec![ExportSourceObject {
                kind: ExportObjectKind::Table,
                name: "users".into(),
                output_filename: "users.csv".into(),
                selected: true,
                all_fields: true,
                selected_columns: Vec::new(),
            }],
        };
        save_export_profile_in(&root, "conn/1", "daily/export", export_data.clone()).unwrap();
        assert_eq!(
            list_profiles_in(&root, "conn/1", ProfileSubdir::Export),
            ["daily/export"]
        );
        let loaded_exp = load_export_profile_in(&root, "conn/1", "daily/export").unwrap();
        assert_eq!(loaded_exp, export_data);

        let import_data = ImportWizardProfileData {
            format_id: "xlsx".into(),
            files: vec!["/tmp/data.xlsx".into()],
            encoding: "UTF-8".into(),
            options: FormatOptions::default_for("xlsx"),
            table_mappings: vec![TableMapping {
                file_path: "/tmp/data.xlsx".into(),
                source_id: "Sheet1".into(),
                source_name: "Sheet1".into(),
                target_table: "users".into(),
                is_new: false,
                selected: true,
            }],
            field_mappings: Vec::new(),
            mode: ImportMode::AppendOrUpdate,
            advanced: ImportAdvancedOptions::default(),
        };
        save_import_profile_in(&root, "conn/1", "sync_users", import_data.clone()).unwrap();
        let loaded_imp = load_import_profile_in(&root, "conn/1", "sync_users").unwrap();
        assert_eq!(loaded_imp, import_data);
        let _ = fs::remove_dir_all(&root);
    }
}
