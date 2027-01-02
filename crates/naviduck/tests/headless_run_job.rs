//! End-to-end headless CLI integration tests for `naviduck --run-job` (`F-AUTO-005`).

use std::process::Command;
use std::sync::Arc;

use naviduck_db::{ConnectParams, connect, runtime::runtime};
use naviduck_model::automation::{
    AutomationJob, BatchTask, BatchTaskKind, JobRunStatus, load_job_in, save_job_in,
};
use naviduck_model::backups;
use naviduck_model::connection::{Connection, ConnectionsFile};
use naviduck_model::crypto::new_master;
use naviduck_model::object::{ObjectKind, ObjectRef, Scope};
use naviduck_model::queries;
use naviduck_model::transfer::{
    BackupProfileData, BackupSelectionMode, ExportObjectKind, ExportSourceObject,
    ExportWizardProfileData, FormatOptions,
};
use naviduck_sqlite::SqliteDriver;
use naviduck_transfer_core::profile::{save_backup_profile_in, save_export_profile_in};

fn temp_test_dir() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "naviduck-cli-run-job-{}-{}",
        std::process::id(),
        nanos
    ))
}

#[test]
fn headless_run_job_binary_executes_sqlite_batch_job_and_rejects_locked_master() {
    let root = temp_test_dir();
    std::fs::create_dir_all(&root).unwrap();
    let db_path = root.join("cli.db");

    runtime().block_on(async {
        let drv = Arc::new(SqliteDriver::default());
        let mut s = connect(
            drv,
            ConnectParams {
                file: Some(db_path.clone()),
                create_new: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        s.relational()
            .unwrap()
            .execute("CREATE TABLE events (id INTEGER PRIMARY KEY, label TEXT);")
            .await
            .unwrap();
        s.close().await.unwrap();
    });

    // Note: SQLite connection with no saved password ciphertext avoids OS keychain calls on macOS
    // if save_password is true and password is None, while still exercising full headless flow!
    let mut conn = Connection::new("sqlite");
    conn.name = "CLI SQLite".into();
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

    // Seed saved query, export profile, and backup profile.
    let q_ref = ObjectRef {
        scope: Scope::new(&conn_id, "main", None),
        kind: ObjectKind::Query,
        name: "insert_evt".into(),
    };
    let q_path = queries::path_in(&root, &q_ref.scope, &q_ref.name);
    std::fs::create_dir_all(q_path.parent().unwrap()).unwrap();
    std::fs::write(&q_path, "INSERT INTO events VALUES (1, 'cli_ok');").unwrap();

    let export_dir = root.join("out");
    save_export_profile_in(
        &root,
        &conn_id,
        "exp_events",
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
                name: "events".into(),
                output_filename: "events.csv".into(),
                selected: true,
                all_fields: true,
                selected_columns: Vec::new(),
            }],
        },
    )
    .unwrap();

    save_backup_profile_in(
        &root,
        &conn_id,
        "bak_events",
        BackupProfileData {
            connection_id: conn_id.clone(),
            database: "main".into(),
            schema: None,
            comment: "cli".into(),
            selection: BackupSelectionMode::All,
            use_specified_file_name: true,
            file_name: "cli_bak".into(),
            compress: true,
            encrypt: false,
            ..Default::default()
        },
    )
    .unwrap();

    // Write legacy job (missing "version") to also verify startup migration inside --run-job.
    let mut job = AutomationJob::new("CLI Batch");
    job.tasks = vec![
        BatchTask::new(BatchTaskKind::Query { object: q_ref }),
        BatchTask::new(BatchTaskKind::Export {
            connection_id: conn_id.clone(),
            profile_name: "exp_events".into(),
        }),
        BatchTask::new(BatchTaskKind::Backup {
            connection_id: conn_id.clone(),
            profile_name: "bak_events".into(),
        }),
    ];
    save_job_in(&root, &job).unwrap();

    let bin = env!("CARGO_BIN_EXE_naviduck");
    let out = Command::new(bin)
        .args([
            "--run-job",
            &job.id,
            "--config-dir",
            &root.to_string_lossy(),
            "--trigger",
            "scheduled",
        ])
        .output()
        .expect("spawn naviduck --run-job");

    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("status=success"), "{stdout}");
    assert!(stdout.contains("succeeded=3/3"), "{stdout}");
    assert!(export_dir.join("events.csv").is_file());
    assert!(
        std::fs::read_to_string(export_dir.join("events.csv"))
            .unwrap()
            .contains("cli_ok")
    );
    assert!(backups::path_in(&root, &Scope::new(&conn_id, "main", None), "cli_bak").is_file());

    let updated = load_job_in(&root, &job.id).unwrap();
    let run = updated.last_run.expect("last_run updated");
    assert_eq!(run.status, JobRunStatus::Success);
    assert_eq!(run.trigger, "scheduled");
    assert!(root.join("logs/automation").is_dir());

    // Missing job returns exit code 2.
    let missing = Command::new(bin)
        .args([
            "--run-job",
            "does-not-exist",
            "--config-dir",
            &root.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));

    // Master password mode fails immediately with exit code 1 without hanging.
    let (mode, _) = new_master("master-pass").unwrap();
    let locked_file = ConnectionsFile {
        crypto: mode,
        ..conn_file
    };
    std::fs::write(
        root.join("connections.json"),
        serde_json::to_vec_pretty(&locked_file).unwrap(),
    )
    .unwrap();
    let locked_out = Command::new(bin)
        .args([
            "--run-job",
            &job.id,
            "--config-dir",
            &root.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert_eq!(locked_out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&locked_out.stderr).contains("master password"));

    let _ = std::fs::remove_dir_all(&root);
}
