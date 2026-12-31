//! Performance baseline for M8 Data Transfer & Data Synchronization (`NAVIDUCK_M8_SPIKE=1`,
//! `80-data-transfer-sync.md` §9.1).

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use futures::FutureExt;
use naviduck_db::{ConnectParams, connect, runtime::runtime};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::transfer::{
    DataSyncCompareOptions, ObjectTransferMode, SelectionSpec, TransferAdvancedOptions,
};
use naviduck_session::sessions::{self, SharedSession};
use naviduck_sqlite::{SqliteDialect, SqliteDriver};
use naviduck_transfer::pipeline::data_sync::{
    DataSyncCompareJob, compute_auto_table_mappings, load_table_metas, run_data_sync_compare,
};
use naviduck_transfer::pipeline::export::PauseController;
use naviduck_transfer::pipeline::transfer::{
    ResolvedTransferObject, TransferJobConfig, TransferTarget, run_data_transfer,
};

#[test]
fn spike_100k_transfer_and_data_sync() {
    if std::env::var("NAVIDUCK_M8_SPIKE").as_deref() != Ok("1") {
        return;
    }
    runtime().block_on(async {
        let dir = std::env::temp_dir().join(format!("naviduck-m8-spike-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.db");
        let dst_path = dir.join("dst.db");
        std::fs::write(&src_path, b"").unwrap();
        std::fs::write(&dst_path, b"").unwrap();

        let drv = Arc::new(SqliteDriver::default());
        let open = |p: &std::path::Path| {
            let drv = drv.clone();
            let p = p.to_path_buf();
            async move {
                let s = connect(
                    drv,
                    ConnectParams {
                        file: Some(p),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                Arc::new(tokio::sync::Mutex::new(Some(s))) as SharedSession
            }
        };

        let s_init = open(&src_path).await;
        sessions::run_on(s_init.clone(), |rel| {
            async move {
                rel.execute("CREATE TABLE big (id INTEGER PRIMARY KEY, val TEXT);")
                    .await?;
                rel.execute("BEGIN;").await?;
                for chunk in 0..100 {
                    let mut sql = String::from("INSERT INTO big VALUES ");
                    for j in 0..1000 {
                        let id = chunk * 1000 + j + 1;
                        if j > 0 {
                            sql.push(',');
                        }
                        sql.push_str(&format!("({id}, 'row_{id}')"));
                    }
                    sql.push(';');
                    rel.execute(&sql).await?;
                }
                rel.execute("COMMIT;").await?;
                Ok(())
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = s_init.lock().await.take() {
            let _ = raw.close().await;
        }

        let t0 = Instant::now();
        let rep = run_data_transfer(
            TransferJobConfig {
                source_session: open(&src_path).await,
                source_dialect: Arc::new(SqliteDialect),
                source_scope: Scope::new("s", "main", None),
                target: TransferTarget::Connection {
                    session: open(&dst_path).await,
                    dialect: Arc::new(SqliteDialect),
                    scope: Scope::new("d", "main", None),
                    admin_session: None,
                },
                advanced: TransferAdvancedOptions::default(),
                selection: SelectionSpec::Explicit {
                    selected: ["big".to_string()].into_iter().collect(),
                },
                object_modes: HashMap::new(),
                resolved_objects: vec![ResolvedTransferObject {
                    kind: ObjectKind::Table,
                    source_name: "big".into(),
                    mode: ObjectTransferMode::default(),
                }],
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            PauseController::new(),
            |_| {},
        )
        .await;
        assert_eq!(rep.transferred_rows, 100_000);
        println!("[m8_spike] 100k Data Transfer elapsed: {:?}", t0.elapsed());

        let s_meta_sess = open(&src_path).await;
        let src_metas = sessions::run_on(s_meta_sess.clone(), |rel| {
            async move {
                load_table_metas(
                    rel,
                    &SqliteDialect,
                    &Scope::new("s", "main", None),
                    &["big".into()],
                )
                .await
                .map_err(naviduck_db::DbError::msg)
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = s_meta_sess.lock().await.take() {
            let _ = raw.close().await;
        }

        // Introduce 10% modifications in dst
        let d_mod = open(&dst_path).await;
        sessions::run_on(d_mod.clone(), |rel| {
            async move {
                rel.execute("UPDATE big SET val = 'changed' WHERE id % 10 = 0;")
                    .await?;
                Ok(())
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = d_mod.lock().await.take() {
            let _ = raw.close().await;
        }

        let mappings = compute_auto_table_mappings(&src_metas, &src_metas);
        let t1 = Instant::now();
        let cmp = run_data_sync_compare(
            DataSyncCompareJob {
                source_session: open(&src_path).await,
                target_session: open(&dst_path).await,
                source_dialect: Arc::new(SqliteDialect),
                target_dialect: Arc::new(SqliteDialect),
                source_scope: Scope::new("s", "main", None),
                target_scope: Scope::new("d", "main", None),
                source_metas: src_metas.clone(),
                target_metas: src_metas,
                mappings,
                options: DataSyncCompareOptions::default(),
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;
        assert_eq!(cmp.tables[0].update_count, 10_000);
        println!(
            "[m8_spike] 100k Data Sync (10% diff) compare elapsed: {:?}",
            t1.elapsed()
        );

        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn spike_200_tables_30_columns_data_dictionary() {
    if std::env::var("NAVIDUCK_M8_SPIKE").as_deref() != Ok("1") {
        return;
    }
    runtime().block_on(async {
        let dir = std::env::temp_dir().join(format!("naviduck-m8-dd-spike-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("wide200.db");
        std::fs::write(&db_path, b"").unwrap();

        let drv = Arc::new(SqliteDriver::default());
        let open = || {
            let drv = drv.clone();
            let db_path = db_path.clone();
            async move {
                let s = connect(
                    drv,
                    ConnectParams {
                        file: Some(db_path),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                Arc::new(tokio::sync::Mutex::new(Some(s))) as SharedSession
            }
        };

        let s_init = open().await;
        sessions::run_on(s_init.clone(), |rel| {
            async move {
                let mut ddl = String::from("BEGIN;");
                for t in 0..200 {
                    ddl.push_str(&format!("CREATE TABLE tbl_{t:03} (id INTEGER PRIMARY KEY"));
                    for c in 1..30 {
                        ddl.push_str(&format!(", col_{c:02} VARCHAR(64) NOT NULL DEFAULT 'v'"));
                    }
                    ddl.push_str(");");
                }
                ddl.push_str("COMMIT;");
                rel.execute(&ddl).await?;
                Ok(())
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = s_init.lock().await.take() {
            let _ = raw.close().await;
        }

        let s_cand = open().await;
        let objects = sessions::run_on(s_cand.clone(), |rel| {
            async move {
                naviduck_transfer::pipeline::dictionary::load_scope_candidates(
                    rel,
                    &SqliteDialect,
                    "c1",
                    "SQLite 200",
                    &Scope::new("c1", "main", None),
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = s_cand.lock().await.take() {
            let _ = raw.close().await;
        }
        assert_eq!(objects.len(), 200);

        let mut conns = HashMap::new();
        conns.insert(
            "c1".to_string(),
            naviduck_transfer::pipeline::dictionary::LiveConnectionHandle {
                session: open().await,
                dialect: Arc::new(SqliteDialect),
                connection_name: "SQLite 200".into(),
            },
        );
        let out_html = dir.join("wide200.html");
        let t0 = Instant::now();
        let rep = naviduck_transfer::pipeline::dictionary::run_live_dictionary(
            naviduck_transfer::pipeline::dictionary::LiveDictionaryJob {
                objects,
                connections: conns,
                config: naviduck_schema::dictionary::DataDictionaryConfig::default(),
                labels: naviduck_schema::dictionary::DictionaryLabels {
                    kind_table: "Table".into(),
                    fields: "Fields".into(),
                    col_field_name: "Name".into(),
                    col_field_type: "Type".into(),
                    col_not_null: "Not Null".into(),
                    col_default: "Default".into(),
                    col_comment: "Comment".into(),
                    tab_toc: "Table of Contents".into(),
                    ..Default::default()
                },
                dictionary_title: "200 Tables".into(),
                default_introduction: "Intro".into(),
                output_path: out_html.clone(),
                append_timestamp: false,
                overwrite_existing: true,
                continue_on_error: true,
                generated_at: "2026-12-31 12:00".into(),
            },
            naviduck_transfer::pipeline::dictionary::DictionaryErrorCopy {
                err_no_path: "No path".into(),
                err_no_objects: "No objects".into(),
                err_dir_missing: "No dir".into(),
                err_file_exists: "Exists".into(),
                err_canceled: "Canceled".into(),
                warn_missing_conn: "Missing conn".into(),
                warn_missing_obj: "Missing obj".into(),
                warn_hidden_views: "Hidden views".into(),
                warn_hidden_routines: "Hidden routines".into(),
                warn_table_fallback: "Fallback".into(),
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;
        assert!(rep.fatal_error.is_none(), "{rep:?}");
        assert_eq!(rep.section_count, 200);
        println!(
            "[m8_spike] 200x30 Data Dictionary elapsed: {:?}, html={} bytes",
            t0.elapsed(),
            rep.bytes_written
        );
        let _ = std::fs::remove_dir_all(&dir);
    });
}
