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
