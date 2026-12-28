//! Integration tests for M8 Data Transfer (`F-XFER-001`): offline SQLite + optional live server.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use naviduck_db::{ConnectParams, connect};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    FieldMapItem, ObjectTransferMode, RecordRangeMode, SelectionSpec, TransferAdvancedOptions,
};
use naviduck_session::sessions::{self, SharedSession};
use naviduck_sqlite::{SqliteDialect, SqliteDriver};
use naviduck_transfer::encoding::TextEncoding;
use naviduck_transfer::pipeline::export::PauseController;
use naviduck_transfer::pipeline::recordset::{GeneratorKind, generate_recordset_filters};
use naviduck_transfer::pipeline::transfer::{
    ResolvedTransferObject, TransferJobConfig, TransferTarget, run_data_transfer,
};
use naviduck_transfer::runner::{RunSqlConfig, execute_sql_file};

pub(super) async fn round_trip_database(
    src_session: SharedSession,
    dst_session: SharedSession,
    src_dialect: Arc<dyn naviduck_sql::Dialect>,
    dst_dialect: Arc<dyn naviduck_sql::Dialect>,
    src_scope: Scope,
    dst_scope: Scope,
) {
    let report = run_data_transfer(
        TransferJobConfig {
            source_session: src_session,
            source_dialect: src_dialect,
            source_scope: src_scope,
            target: TransferTarget::Connection {
                session: dst_session,
                dialect: dst_dialect,
                scope: dst_scope,
                admin_session: None,
            },
            advanced: TransferAdvancedOptions::default(),
            selection: SelectionSpec::AllMatching,
            object_modes: HashMap::new(),
            resolved_objects: Vec::new(),
        },
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        PauseController::new(),
        |_| {},
    )
    .await;
    assert!(report.fatal_error.is_none(), "{report:?}");
    assert!(!report.cancelled);
    assert_eq!(report.errors, 0, "{report:?}");
    assert_eq!(report.objects_done, report.objects_total, "{report:?}");
}

#[test]
fn sqlite_fk_topo_replace_ignore_and_sql_file_replay() {
    naviduck_db::runtime::runtime().block_on(async {
        let dir = std::env::temp_dir().join(format!("naviduck-live-dt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.db");
        let dst_path = dir.join("dst.db");
        let replay_path = dir.join("replay.db");
        let sql_path = dir.join("script.sql");
        for p in [&src_path, &dst_path, &replay_path] {
            std::fs::write(p, b"").unwrap();
        }

        let drv = Arc::new(SqliteDriver::default());
        let open = |path: &std::path::Path| {
            let drv = drv.clone();
            let path = path.to_path_buf();
            async move {
                let s = connect(
                    drv,
                    ConnectParams {
                        file: Some(path),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                Arc::new(tokio::sync::Mutex::new(Some(s)))
            }
        };

        let s_src = open(&src_path).await;
        sessions::run_on(s_src.clone(), |rel| {
            async move {
                rel.execute(
                    "CREATE TABLE parent (id INTEGER PRIMARY KEY, label TEXT);
                     CREATE TABLE child (id INTEGER PRIMARY KEY, pid INTEGER REFERENCES parent(id), payload BLOB);
                     CREATE VIEW parent_view AS SELECT id, label FROM parent;
                     INSERT INTO parent VALUES (1, '你好'), (2, '世界');
                     INSERT INTO child VALUES (10, 1, X'00ABCD'), (11, 2, X'DEADBEEF');",
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();

        // 1. Transfer AllMatching (FK topo order + view + BLOB + CJK) to SQLite dst
        let s_dst = open(&dst_path).await;
        let rep = run_data_transfer(
            TransferJobConfig {
                source_session: s_src,
                source_dialect: Arc::new(SqliteDialect),
                source_scope: Scope::new("s", "main", None),
                target: TransferTarget::Connection {
                    session: s_dst,
                    dialect: Arc::new(SqliteDialect),
                    scope: Scope::new("d", "main", None),
                    admin_session: None,
                },
                advanced: TransferAdvancedOptions::default(),
                selection: SelectionSpec::AllMatching,
                object_modes: HashMap::new(),
                resolved_objects: Vec::new(),
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            PauseController::new(),
            |_| {},
        )
        .await;
        assert!(rep.fatal_error.is_none(), "{rep:?}");
        assert_eq!(rep.objects_done, 3);
        assert_eq!(rep.transferred_rows, 4);

        let verify = open(&dst_path).await;
        let rs = sessions::run_on(verify.clone(), |rel| {
            async move { rel.execute("SELECT COUNT(*), MIN(label) FROM parent_view").await }.boxed()
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(rs[0].rows[0][0].as_deref(), Some("2"));
        if let Some(raw) = verify.lock().await.take() {
            let _ = raw.close().await;
        }

        // 2. Replace mode + Recordset Generator split intervals on existing dst
        let s_src2 = open(&src_path).await;
        let s_dst2 = open(&dst_path).await;
        let filters = generate_recordset_filters(
            &SqliteDialect,
            "id",
            GeneratorKind::Integer,
            "1",
            "3",
            "2",
        )
        .unwrap();
        assert_eq!(filters.len(), 2);
        let rep2 = run_data_transfer(
            TransferJobConfig {
                source_session: s_src2,
                source_dialect: Arc::new(SqliteDialect),
                source_scope: Scope::new("s", "main", None),
                target: TransferTarget::Connection {
                    session: s_dst2,
                    dialect: Arc::new(SqliteDialect),
                    scope: Scope::new("d", "main", None),
                    admin_session: None,
                },
                advanced: TransferAdvancedOptions {
                    create_tables: false,
                    use_replace_insert: true,
                    ..TransferAdvancedOptions::default()
                },
                selection: SelectionSpec::Explicit {
                    selected: ["parent".to_string()].into_iter().collect(),
                },
                object_modes: HashMap::new(),
                resolved_objects: vec![ResolvedTransferObject {
                    kind: ObjectKind::Table,
                    source_name: "parent".into(),
                    mode: ObjectTransferMode {
                        is_advanced: true,
                        target_name: "parent".into(),
                        target_name_overridden: false,
                        custom_fields: Some(vec![
                            FieldMapItem {
                                source_name: "id".into(),
                                target_name: "id".into(),
                                type_name: "INTEGER".into(),
                                included: true,
                            },
                            FieldMapItem {
                                source_name: "label".into(),
                                target_name: "label".into(),
                                type_name: "TEXT".into(),
                                included: true,
                            },
                        ]),
                        range: RecordRangeMode::CustomRecordsets {
                            filters,
                            use_transaction_per_recordset: true,
                        },
                        transfer_as_table: false,
                    },
                }],
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            PauseController::new(),
            |_| {},
        )
        .await;
        assert!(rep2.fatal_error.is_none(), "{rep2:?}");
        assert_eq!(rep2.transferred_rows, 2);

        // 3. Export to SQL file & replay on clean SQLite db
        let s_src3 = open(&src_path).await;
        let rep_file = run_data_transfer(
            TransferJobConfig {
                source_session: s_src3,
                source_dialect: Arc::new(SqliteDialect),
                source_scope: Scope::new("s", "main", None),
                target: TransferTarget::SqlFile {
                    path: sql_path.clone(),
                    encoding: TextEncoding::Utf8,
                    dialect: Arc::new(SqliteDialect),
                    target_scope: Scope::new("r", "main", None),
                },
                advanced: TransferAdvancedOptions::default(),
                selection: SelectionSpec::Explicit {
                    selected: BTreeSet::from(["parent".to_string()]),
                },
                object_modes: HashMap::new(),
                resolved_objects: vec![ResolvedTransferObject {
                    kind: ObjectKind::Table,
                    source_name: "parent".into(),
                    mode: ObjectTransferMode::default(),
                }],
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            PauseController::new(),
            |_| {},
        )
        .await;
        assert!(rep_file.fatal_error.is_none(), "{rep_file:?}");

        let s_rep = open(&replay_path).await;
        let run_rep = execute_sql_file(
            s_rep,
            Arc::new(SqliteDialect),
            RunSqlConfig {
                path: sql_path,
                ..Default::default()
            },
            Default::default(),
            Default::default(),
            |_| {},
        )
        .await;
        assert_eq!(run_rep.error_count, 0, "{run_rep:?}");

        let verify2 = open(&replay_path).await;
        let rs2 = sessions::run_on(verify2.clone(), |rel| {
            async move { rel.execute("SELECT COUNT(*) FROM parent").await }.boxed()
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(rs2[0].rows[0][0].as_deref(), Some("2"));
        if let Some(raw) = verify2.lock().await.take() {
            let _ = raw.close().await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    });
}
