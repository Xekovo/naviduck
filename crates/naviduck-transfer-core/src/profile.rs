//! Versioned wizard profile persistence under `profiles/<conn_id>/.transfer/`
//! (`F-IO-001`, `F-IO-002`, `F-XFER-001`..`003`, `F-TOOL-004`).
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use std::fs;
use std::path::{Path, PathBuf};

use naviduck_model::datagen::DataGenerationProfileData;
use naviduck_model::paths::{config_dir, profile_dir_in, write_atomic};
use naviduck_model::queries::{decode_segment, encode_segment};
use naviduck_model::transfer::{
    BackupProfileData, DataDictionaryWizardProfileData, DataSyncProfileData,
    DataTransferProfileData, ExportWizardProfileData, ImportWizardProfileData,
    StructureSyncProfileData, TransferError, TransferProfile,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileSubdir {
    Export,
    Import,
    DataTransfer,
    DataSync,
    StructureSync,
    DataDictionary,
    Backup,
    DataGeneration,
}

impl ProfileSubdir {
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Import => "import",
            Self::DataTransfer => "data-transfer",
            Self::DataSync => "data-sync",
            Self::StructureSync => "structure-sync",
            Self::DataDictionary => "data-dictionary",
            Self::Backup => "backup",
            Self::DataGeneration => "data-generation",
        }
    }
}

/// One saved profile discovered across all connection directories (`<name> — <conn_id>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredProfile {
    pub connection_id: String,
    pub name: String,
    pub path: PathBuf,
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

/// Lists all saved profiles of `kind` across every connection profile directory under `config_dir()`.
pub fn list_all_profiles_of_kind(kind: ProfileSubdir) -> Vec<DiscoveredProfile> {
    list_all_profiles_of_kind_in(&config_dir(), kind)
}

/// Lists all saved profiles of `kind` across every connection directory under `root`.
pub fn list_all_profiles_of_kind_in(root: &Path, kind: ProfileSubdir) -> Vec<DiscoveredProfile> {
    let profiles_root = root.join("profiles");
    let Ok(conn_dirs) = fs::read_dir(&profiles_root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in conn_dirs.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let Some(conn_seg) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        let conn_id = decode_segment(&conn_seg);
        for name in list_profiles_in(root, &conn_id, kind) {
            let path = profile_path_in(root, &conn_id, kind, &name);
            found.push(DiscoveredProfile {
                connection_id: conn_id.clone(),
                name,
                path,
            });
        }
    }
    found.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.connection_id.cmp(&b.connection_id))
    });
    found
}

/// Saves a [`TransferProfile`] to `profiles/<connection_id>/.transfer/<subdir>/<name>.json`.
pub fn save_profile_variant_in(
    root: &Path,
    connection_id: &str,
    subdir: ProfileSubdir,
    name: &str,
    profile: &TransferProfile,
) -> Result<PathBuf, TransferError> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(TransferError::InvalidOption(
            "profile name cannot be empty".into(),
        ));
    }
    if connection_id.trim().is_empty() {
        return Err(TransferError::InvalidOption(
            "connection id cannot be empty".into(),
        ));
    }
    let path = profile_path_in(root, connection_id, subdir, clean);
    save_profile_to_path(&path, profile)?;
    Ok(path)
}

/// Writes an arbitrary `.json` profile file atomically (for "Save to File…").
pub fn save_profile_to_path(path: &Path, profile: &TransferProfile) -> Result<(), TransferError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_vec_pretty(profile)
        .map_err(|e| TransferError::InvalidOption(format!("profile encode error: {e}")))?;
    write_atomic(path, &json)?;
    Ok(())
}

/// Reads and validates any [`TransferProfile`] from `path` (rejecting version 0 or > CURRENT_VERSION).
pub fn load_profile_from_path_any(path: &Path) -> Result<TransferProfile, TransferError> {
    let bytes = fs::read(path)?;
    let profile: TransferProfile = serde_json::from_slice(&bytes).map_err(|e| {
        TransferError::InvalidOption(format!(
            "failed to parse transfer profile '{}': {e}",
            path.display()
        ))
    })?;
    let ver = profile.version();
    if ver == 0 || ver > TransferProfile::CURRENT_VERSION {
        return Err(TransferError::InvalidOption(format!(
            "unsupported transfer profile version {ver}"
        )));
    }
    Ok(profile)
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
    let payload = TransferProfile::Export {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(root, connection_id, ProfileSubdir::Export, name, &payload)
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
    match load_profile_from_path_any(&path)? {
        TransferProfile::Export { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not an export configuration".into(),
        )),
    }
}

pub fn save_backup_profile(
    connection_id: &str,
    name: &str,
    data: BackupProfileData,
) -> Result<PathBuf, TransferError> {
    save_backup_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_backup_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: BackupProfileData,
) -> Result<PathBuf, TransferError> {
    let payload = TransferProfile::Backup {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(root, connection_id, ProfileSubdir::Backup, name, &payload)
}

pub fn load_backup_profile(
    connection_id: &str,
    name: &str,
) -> Result<BackupProfileData, TransferError> {
    load_backup_profile_in(&config_dir(), connection_id, name)
}

pub fn load_backup_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
) -> Result<BackupProfileData, TransferError> {
    let path = profile_path_in(root, connection_id, ProfileSubdir::Backup, name);
    match load_profile_from_path_any(&path)? {
        TransferProfile::Backup { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not a backup configuration".into(),
        )),
    }
}

pub fn save_data_generation_profile(
    connection_id: &str,
    name: &str,
    data: DataGenerationProfileData,
) -> Result<PathBuf, TransferError> {
    save_data_generation_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_data_generation_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: DataGenerationProfileData,
) -> Result<PathBuf, TransferError> {
    let payload = TransferProfile::DataGeneration {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(
        root,
        connection_id,
        ProfileSubdir::DataGeneration,
        name,
        &payload,
    )
}

pub fn load_data_generation_profile(
    connection_id: &str,
    name: &str,
) -> Result<DataGenerationProfileData, TransferError> {
    load_data_generation_profile_in(&config_dir(), connection_id, name)
}

pub fn load_data_generation_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
) -> Result<DataGenerationProfileData, TransferError> {
    let path = profile_path_in(root, connection_id, ProfileSubdir::DataGeneration, name);
    load_data_generation_profile_from_path(&path)
}

pub fn load_data_generation_profile_from_path(
    path: &Path,
) -> Result<DataGenerationProfileData, TransferError> {
    match load_profile_from_path_any(path)? {
        TransferProfile::DataGeneration { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not a data generation configuration".into(),
        )),
    }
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
    let payload = TransferProfile::Import {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(root, connection_id, ProfileSubdir::Import, name, &payload)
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
    match load_profile_from_path_any(&path)? {
        TransferProfile::Import { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not an import configuration".into(),
        )),
    }
}

pub fn save_data_transfer_profile(
    connection_id: &str,
    name: &str,
    data: DataTransferProfileData,
) -> Result<PathBuf, TransferError> {
    save_data_transfer_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_data_transfer_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: DataTransferProfileData,
) -> Result<PathBuf, TransferError> {
    let payload = TransferProfile::DataTransfer {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(
        root,
        connection_id,
        ProfileSubdir::DataTransfer,
        name,
        &payload,
    )
}

pub fn load_data_transfer_profile_from_path(
    path: &Path,
) -> Result<DataTransferProfileData, TransferError> {
    match load_profile_from_path_any(path)? {
        TransferProfile::DataTransfer { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not a data transfer configuration".into(),
        )),
    }
}

pub fn save_data_sync_profile(
    connection_id: &str,
    name: &str,
    data: DataSyncProfileData,
) -> Result<PathBuf, TransferError> {
    save_data_sync_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_data_sync_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: DataSyncProfileData,
) -> Result<PathBuf, TransferError> {
    let payload = TransferProfile::DataSync {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(root, connection_id, ProfileSubdir::DataSync, name, &payload)
}

pub fn load_data_sync_profile_from_path(path: &Path) -> Result<DataSyncProfileData, TransferError> {
    match load_profile_from_path_any(path)? {
        TransferProfile::DataSync { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not a data synchronization configuration".into(),
        )),
    }
}

pub fn save_structure_sync_profile(
    connection_id: &str,
    name: &str,
    data: StructureSyncProfileData,
) -> Result<PathBuf, TransferError> {
    save_structure_sync_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_structure_sync_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: StructureSyncProfileData,
) -> Result<PathBuf, TransferError> {
    let payload = TransferProfile::StructureSync {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(
        root,
        connection_id,
        ProfileSubdir::StructureSync,
        name,
        &payload,
    )
}

pub fn load_structure_sync_profile_from_path(
    path: &Path,
) -> Result<StructureSyncProfileData, TransferError> {
    match load_profile_from_path_any(path)? {
        TransferProfile::StructureSync { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not a structure synchronization configuration".into(),
        )),
    }
}

pub fn save_data_dictionary_profile(
    connection_id: &str,
    name: &str,
    data: DataDictionaryWizardProfileData,
) -> Result<PathBuf, TransferError> {
    save_data_dictionary_profile_in(&config_dir(), connection_id, name, data)
}

pub fn save_data_dictionary_profile_in(
    root: &Path,
    connection_id: &str,
    name: &str,
    data: DataDictionaryWizardProfileData,
) -> Result<PathBuf, TransferError> {
    let payload = TransferProfile::DataDictionary {
        version: TransferProfile::CURRENT_VERSION,
        data,
    };
    save_profile_variant_in(
        root,
        connection_id,
        ProfileSubdir::DataDictionary,
        name,
        &payload,
    )
}

pub fn load_data_dictionary_profile_from_path(
    path: &Path,
) -> Result<DataDictionaryWizardProfileData, TransferError> {
    match load_profile_from_path_any(path)? {
        TransferProfile::DataDictionary { data, .. } => Ok(data),
        _ => Err(TransferError::InvalidOption(
            "profile is not a data dictionary configuration".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{
        EndpointProfileRef, ExportObjectKind, ExportSourceObject, FormatOptions,
        ImportAdvancedOptions, ImportMode, ObjectTransferMode, SelectionSpec, TableMapping,
        TransferAdvancedOptions, TransferTargetConfig,
    };
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn saves_lists_and_loads_versioned_export_and_import_profiles() {
        let root = std::env::temp_dir().join(format!("naviduck-prof-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let export_data = ExportWizardProfileData {
            database: "main".into(),
            schema: None,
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
            database: "main".into(),
            schema: None,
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

    #[test]
    fn saves_lists_across_connections_and_rejects_bad_versions_without_touching_file() {
        let root =
            std::env::temp_dir().join(format!("naviduck-m8-prof-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let mut selected = BTreeSet::new();
        selected.insert("orders".to_string());
        let mut modes = BTreeMap::new();
        modes.insert(
            "orders".to_string(),
            ObjectTransferMode {
                is_advanced: true,
                target_name: "orders_copy".into(),
                target_name_overridden: true,
                ..ObjectTransferMode::default()
            },
        );
        let dt_data = DataTransferProfileData {
            source: EndpointProfileRef {
                connection_id: "c1".into(),
                connection_name_snapshot: "Source PG".into(),
                database: "app".into(),
                schema: Some("public".into()),
            },
            target: TransferTargetConfig::Connection(EndpointProfileRef {
                connection_id: "c2".into(),
                connection_name_snapshot: "Target MySQL".into(),
                database: "app_dest".into(),
                schema: None,
            }),
            advanced: TransferAdvancedOptions::default(),
            selection: SelectionSpec::Explicit { selected },
            object_modes: modes,
        };
        let p1 =
            save_data_transfer_profile_in(&root, "c1", "pg_to_mysql", dt_data.clone()).unwrap();
        save_data_transfer_profile_in(&root, "c2", "a_second", DataTransferProfileData::default())
            .unwrap();

        let all = list_all_profiles_of_kind_in(&root, ProfileSubdir::DataTransfer);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "a_second");
        assert_eq!(all[0].connection_id, "c2");
        assert_eq!(all[1].name, "pg_to_mysql");
        assert_eq!(all[1].connection_id, "c1");

        let loaded = load_data_transfer_profile_from_path(&p1).unwrap();
        assert_eq!(loaded, dt_data);

        // Standalone path export / import
        let standalone = root.join("exported_profile.json");
        save_profile_to_path(
            &standalone,
            &TransferProfile::DataTransfer {
                version: 1,
                data: dt_data.clone(),
            },
        )
        .unwrap();
        assert_eq!(
            load_data_transfer_profile_from_path(&standalone).unwrap(),
            dt_data
        );

        let dg_data = DataGenerationProfileData {
            connection_id: "c1".into(),
            database: "app".into(),
            schema: Some("public".into()),
            table_order: vec!["users".into(), "orders".into()],
            ..Default::default()
        };
        save_data_generation_profile_in(&root, "c1", "seed_dev", dg_data.clone()).unwrap();
        assert_eq!(
            load_data_generation_profile_in(&root, "c1", "seed_dev").unwrap(),
            dg_data
        );

        // Higher version rejected without modifying original file
        let future_path = root.join("future.json");
        let future_bytes = br#"{"kind":"data_transfer","version":99,"data":{}}"#;
        fs::write(&future_path, future_bytes).unwrap();
        assert!(load_data_transfer_profile_from_path(&future_path).is_err());
        assert_eq!(fs::read(&future_path).unwrap(), future_bytes);

        // Corrupt JSON rejected without modifying original file
        let bad_path = root.join("corrupt.json");
        fs::write(&bad_path, b"{not valid json").unwrap();
        assert!(load_data_transfer_profile_from_path(&bad_path).is_err());
        assert_eq!(fs::read(&bad_path).unwrap(), b"{not valid json");

        let _ = fs::remove_dir_all(&root);
    }
}
