//! Discovers available saved queries and transfer/backup/generation profiles for Batch Jobs.

use std::path::Path;

use gpui_kit::App;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::Family;
use naviduck_model::automation::{BatchTask, BatchTaskKind, discover_saved_queries_in};
use naviduck_model::connection::Connection;
use naviduck_model::paths::config_dir;
use naviduck_model::queries;
use naviduck_session::DriverRegistry;
use naviduck_transfer_core::profile::{
    ProfileSubdir, list_profiles_in, load_backup_profile_in,
    load_data_dictionary_profile_from_path, load_data_generation_profile_in,
    load_data_sync_profile_from_path, load_data_transfer_profile_from_path, load_export_profile_in,
    load_import_profile_in, load_structure_sync_profile_from_path, profile_path_in,
};
use rust_i18n::t;

/// One selectable task item displayed in the "Available Job" list.
#[derive(Clone, Debug)]
pub(crate) struct AvailableTaskEntry {
    #[allow(dead_code)]
    pub id: String,
    pub kind_key: &'static str,
    pub name: String,
    #[allow(dead_code)]
    pub connection_id: String,
    pub connection_name: String,
    pub driver_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub task_kind: BatchTaskKind,
    pub detail_lines: Vec<(String, String)>,
}

pub(crate) fn kind_label(kind_key: &str) -> String {
    match kind_key {
        "query" => t!("automation.jobs.kind_query").to_string(),
        "backup" => t!("automation.jobs.kind_backup").to_string(),
        "import" => t!("automation.jobs.kind_import").to_string(),
        "export" => t!("automation.jobs.kind_export").to_string(),
        "data_transfer" => t!("automation.jobs.kind_data_transfer").to_string(),
        "data_sync" => t!("automation.jobs.kind_data_sync").to_string(),
        "structure_sync" => t!("automation.jobs.kind_structure_sync").to_string(),
        "data_dictionary" => t!("automation.jobs.kind_data_dictionary").to_string(),
        "data_generation" => t!("automation.jobs.kind_data_generation").to_string(),
        _ => kind_key.to_string(),
    }
}

pub(crate) fn kind_icon(kind_key: &str) -> &'static str {
    match kind_key {
        "query" => "file-code",
        "backup" => "database-backup",
        "import" => "file-up",
        "export" => "file-down",
        "data_transfer" => "arrow-left-right",
        "data_sync" => "refresh-cw",
        "structure_sync" => "layers",
        "data_dictionary" => "book-open",
        "data_generation" => "wand-sparkles",
        _ => "calendar-clock",
    }
}

pub(crate) fn discover_available_jobs(cx: &App) -> Vec<AvailableTaskEntry> {
    let connections: Vec<Connection> = ConnectionStore::global(cx)
        .read(cx)
        .connections()
        .iter()
        .filter(|c| {
            DriverRegistry::get(cx, &c.driver)
                .is_some_and(|d| d.info().family == Family::Relational)
        })
        .cloned()
        .collect();
    discover_available_jobs_in(&config_dir(), &connections)
}

pub(crate) fn discover_available_jobs_in(
    root: &Path,
    connections: &[Connection],
) -> Vec<AvailableTaskEntry> {
    let mut out = Vec::new();
    for conn in connections {
        // 1. Saved Queries
        for obj in discover_saved_queries_in(root, &conn.id) {
            let path = queries::path_in(root, &obj.scope, &obj.name);
            out.push(AvailableTaskEntry {
                id: format!(
                    "query:{}:{}:{}:{}",
                    conn.id,
                    obj.scope.database,
                    obj.scope.schema.as_deref().unwrap_or(""),
                    obj.name
                ),
                kind_key: "query",
                name: obj.name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: obj.scope.database.clone(),
                schema: obj.scope.schema.clone(),
                detail_lines: vec![("Path".into(), path.display().to_string())],
                task_kind: BatchTaskKind::Query { object: obj },
            });
        }

        // 2. Backup profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::Backup) {
            let (db, schema, extra) = match load_backup_profile_in(root, &conn.id, &name) {
                Ok(p) => (
                    p.database,
                    p.schema,
                    vec![(
                        "File".into(),
                        if p.use_specified_file_name {
                            p.file_name
                        } else {
                            "Auto timestamp".into()
                        },
                    )],
                ),
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("backup:{}:{name}", conn.id),
                kind_key: "backup",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::Backup {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }

        // 3. Import profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::Import) {
            let (db, schema, extra) = match load_import_profile_in(root, &conn.id, &name) {
                Ok(p) => (p.database, p.schema, vec![("Format".into(), p.format_id)]),
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("import:{}:{name}", conn.id),
                kind_key: "import",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::Import {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }

        // 4. Export profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::Export) {
            let (db, schema, extra) = match load_export_profile_in(root, &conn.id, &name) {
                Ok(p) => (
                    p.database,
                    p.schema,
                    vec![
                        ("Format".into(), p.format_id),
                        ("Output".into(), p.output_dir),
                    ],
                ),
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("export:{}:{name}", conn.id),
                kind_key: "export",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::Export {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }

        // 5. Data Transfer profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::DataTransfer) {
            let p_path = profile_path_in(root, &conn.id, ProfileSubdir::DataTransfer, &name);
            let (db, schema, extra) = match load_data_transfer_profile_from_path(&p_path) {
                Ok(p) => (
                    p.source.database,
                    p.source.schema,
                    vec![("Profile".into(), p_path.display().to_string())],
                ),
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("data_transfer:{}:{name}", conn.id),
                kind_key: "data_transfer",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::DataTransfer {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }

        // 6. Data Sync profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::DataSync) {
            let p_path = profile_path_in(root, &conn.id, ProfileSubdir::DataSync, &name);
            let (db, schema, extra) = match load_data_sync_profile_from_path(&p_path) {
                Ok(p) => (
                    p.source.database,
                    p.source.schema,
                    vec![("Target".into(), p.target.connection_name_snapshot)],
                ),
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("data_sync:{}:{name}", conn.id),
                kind_key: "data_sync",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::DataSync {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }

        // 7. Structure Sync profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::StructureSync) {
            let p_path = profile_path_in(root, &conn.id, ProfileSubdir::StructureSync, &name);
            let (db, schema, extra) = match load_structure_sync_profile_from_path(&p_path) {
                Ok(p) => (
                    p.source.database,
                    p.source.schema,
                    vec![("Target".into(), p.target.connection_name_snapshot)],
                ),
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("structure_sync:{}:{name}", conn.id),
                kind_key: "structure_sync",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::StructureSync {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }

        // 8. Data Dictionary profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::DataDictionary) {
            let p_path = profile_path_in(root, &conn.id, ProfileSubdir::DataDictionary, &name);
            let (db, schema, extra) = match load_data_dictionary_profile_from_path(&p_path) {
                Ok(p) => {
                    let first = p.scopes.first();
                    (
                        first.map(|s| s.database.clone()).unwrap_or_default(),
                        first.and_then(|s| s.schema.clone()),
                        vec![("Output".into(), p.output_path)],
                    )
                }
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("data_dictionary:{}:{name}", conn.id),
                kind_key: "data_dictionary",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::DataDictionary {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }

        // 9. Data Generation profiles
        for name in list_profiles_in(root, &conn.id, ProfileSubdir::DataGeneration) {
            let (db, schema, extra) = match load_data_generation_profile_in(root, &conn.id, &name) {
                Ok(p) => (
                    p.database,
                    p.schema,
                    vec![("Tables".into(), p.tables.len().to_string())],
                ),
                Err(_) => (String::new(), None, Vec::new()),
            };
            out.push(AvailableTaskEntry {
                id: format!("data_generation:{}:{name}", conn.id),
                kind_key: "data_generation",
                name: name.clone(),
                connection_id: conn.id.clone(),
                connection_name: conn.name.clone(),
                driver_id: conn.driver.clone(),
                database: db,
                schema,
                detail_lines: extra,
                task_kind: BatchTaskKind::DataGeneration {
                    connection_id: conn.id.clone(),
                    profile_name: name,
                },
            });
        }
    }
    out
}

/// Resolved display & validation metadata for an existing [`BatchTask`] in the Selected Jobs table.
pub(crate) struct ResolvedTaskInfo {
    pub connection_name: String,
    pub driver_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub missing_warning: Option<String>,
}

pub(crate) fn inspect_batch_task(task: &BatchTask, cx: &App) -> ResolvedTaskInfo {
    let store = ConnectionStore::global(cx).read(cx);
    let root = config_dir();
    let cid = task.kind.connection_id();
    let conn = store.get(cid);
    let connection_name = conn
        .map(|c| c.name.clone())
        .unwrap_or_else(|| cid.to_string());
    let driver_id = conn
        .map(|c| c.driver.clone())
        .unwrap_or_else(|| "-".to_string());

    let mut missing_warning = if conn.is_none() {
        Some(t!("automation.jobs.missing_ref_warning", detail = cid).to_string())
    } else {
        None
    };

    let (database, schema) = match &task.kind {
        BatchTaskKind::Query { object } => {
            let p = queries::path_in(&root, &object.scope, &object.name);
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!(
                        "automation.jobs.missing_ref_warning",
                        detail = p.display().to_string()
                    )
                    .to_string(),
                );
            }
            (object.scope.database.clone(), object.scope.schema.clone())
        }
        BatchTaskKind::Backup {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(&root, connection_id, ProfileSubdir::Backup, profile_name);
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_backup_profile_in(&root, connection_id, profile_name)
                .map(|d| (d.database, d.schema))
                .unwrap_or_default()
        }
        BatchTaskKind::Import {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(&root, connection_id, ProfileSubdir::Import, profile_name);
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_import_profile_in(&root, connection_id, profile_name)
                .map(|d| (d.database, d.schema))
                .unwrap_or_default()
        }
        BatchTaskKind::Export {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(&root, connection_id, ProfileSubdir::Export, profile_name);
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_export_profile_in(&root, connection_id, profile_name)
                .map(|d| (d.database, d.schema))
                .unwrap_or_default()
        }
        BatchTaskKind::DataTransfer {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(
                &root,
                connection_id,
                ProfileSubdir::DataTransfer,
                profile_name,
            );
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_data_transfer_profile_from_path(&p)
                .map(|d| (d.source.database, d.source.schema))
                .unwrap_or_default()
        }
        BatchTaskKind::DataSync {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(&root, connection_id, ProfileSubdir::DataSync, profile_name);
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_data_sync_profile_from_path(&p)
                .map(|d| (d.source.database, d.source.schema))
                .unwrap_or_default()
        }
        BatchTaskKind::StructureSync {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(
                &root,
                connection_id,
                ProfileSubdir::StructureSync,
                profile_name,
            );
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_structure_sync_profile_from_path(&p)
                .map(|d| (d.source.database, d.source.schema))
                .unwrap_or_default()
        }
        BatchTaskKind::DataDictionary {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(
                &root,
                connection_id,
                ProfileSubdir::DataDictionary,
                profile_name,
            );
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_data_dictionary_profile_from_path(&p)
                .map(|d| {
                    let first = d.scopes.first();
                    (
                        first.map(|s| s.database.clone()).unwrap_or_default(),
                        first.and_then(|s| s.schema.clone()),
                    )
                })
                .unwrap_or_default()
        }
        BatchTaskKind::DataGeneration {
            connection_id,
            profile_name,
        } => {
            let p = profile_path_in(
                &root,
                connection_id,
                ProfileSubdir::DataGeneration,
                profile_name,
            );
            if missing_warning.is_none() && !p.is_file() {
                missing_warning = Some(
                    t!("automation.jobs.missing_ref_warning", detail = profile_name).to_string(),
                );
            }
            load_data_generation_profile_in(&root, connection_id, profile_name)
                .map(|d| (d.database, d.schema))
                .unwrap_or_default()
        }
    };

    ResolvedTaskInfo {
        connection_name,
        driver_id,
        database,
        schema,
        missing_warning,
    }
}
