//! Integration tests for M8 Data Synchronization (`F-XFER-002`):
//! offline SQLite composite-key/mapping/reorder sync + optional live multi-server sync.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use naviduck_db::{ConnectParams, DbError, connect};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{DataSyncCompareOptions, DataSyncDeployOptions};
use naviduck_session::sessions::{self, SharedSession};
use naviduck_sql::Dialect;
use naviduck_sqlite::{SqliteDialect, SqliteDriver};
use naviduck_transfer::pipeline::data_sync::{
    DataSyncCompareJob, DiffFilter, build_sync_deploy_plan, compute_auto_table_mappings,
    execute_sync_deploy_plan, load_table_metas, run_data_sync_compare,
};
use naviduck_transfer::pipeline::export::PauseController;

pub(super) async fn compare_deploy_and_verify_zero(
    open_src: impl AsyncFn() -> SharedSession,
    open_dst: impl AsyncFn() -> SharedSession,
    src_dialect: Arc<dyn Dialect>,
    dst_dialect: Arc<dyn Dialect>,
    src_scope: Scope,
    dst_scope: Scope,
    table_names: &[String],
) {
    let s1 = open_src().await;
    let d1 = open_dst().await;

    let src_metas = sessions::run_on(s1.clone(), {
        let d = src_dialect.clone();
        let sc = src_scope.clone();
        let names = table_names.to_vec();
        move |rel| {
            async move {
                load_table_metas(rel, d.as_ref(), &sc, &names)
                    .await
                    .map_err(DbError::msg)
            }
            .boxed()
        }
    })
    .await
    .unwrap()
    .unwrap();

    let dst_metas = sessions::run_on(d1.clone(), {
        let d = dst_dialect.clone();
        let sc = dst_scope.clone();
        let names = table_names.to_vec();
        move |rel| {
            async move {
                load_table_metas(rel, d.as_ref(), &sc, &names)
                    .await
                    .map_err(DbError::msg)
            }
            .boxed()
        }
    })
    .await
    .unwrap()
    .unwrap();

    let mappings = compute_auto_table_mappings(&src_metas, &dst_metas);
    let cmp1 = run_data_sync_compare(
        DataSyncCompareJob {
            source_session: s1,
            target_session: d1,
            source_dialect: src_dialect.clone(),
            target_dialect: dst_dialect.clone(),
            source_scope: src_scope.clone(),
            target_scope: dst_scope.clone(),
            source_metas: src_metas.clone(),
            target_metas: dst_metas.clone(),
            mappings: mappings.clone(),
            options: DataSyncCompareOptions::default(),
        },
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        |_| {},
    )
    .await;
    assert!(cmp1.fatal_error.is_none(), "{:?}", cmp1.fatal_error);
    assert!(
        cmp1.tables.iter().any(|t| !t.is_identical()),
        "expected diffs before sync"
    );

    let plan = build_sync_deploy_plan(
        &cmp1.tables,
        dst_dialect.clone(),
        dst_scope.clone(),
        cmp1.spill_dir.clone(),
    );
    let expected_stmts = plan.total_count;
    let d_exec = open_dst().await;
    let report = execute_sync_deploy_plan(
        d_exec,
        plan,
        DataSyncDeployOptions::default(),
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        PauseController::new(),
        |_| {},
    )
    .await;
    assert_eq!(report.succeeded, expected_stmts, "{report:?}");
    assert_eq!(report.failed, 0, "{report:?}");

    let s2 = open_src().await;
    let d2 = open_dst().await;
    let cmp2 = run_data_sync_compare(
        DataSyncCompareJob {
            source_session: s2,
            target_session: d2,
            source_dialect: src_dialect,
            target_dialect: dst_dialect,
            source_scope: src_scope,
            target_scope: dst_scope,
            source_metas: src_metas,
            target_metas: dst_metas,
            mappings,
            options: DataSyncCompareOptions::default(),
        },
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        |_| {},
    )
    .await;
    assert!(cmp2.fatal_error.is_none(), "{:?}", cmp2.fatal_error);
    for t in &cmp2.tables {
        assert!(
            t.is_identical(),
            "expected zero diffs after sync on {}, got +{} ~{} -{}",
            t.source_table,
            t.insert_count,
            t.update_count,
            t.delete_count
        );
    }
}

#[test]
fn sqlite_composite_key_reordered_deploy_and_filter_sync() {
    naviduck_db::runtime::runtime().block_on(async {
        let dir = std::env::temp_dir().join(format!("naviduck-live-ds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.db");
        let dst_path = dir.join("dst.db");
        std::fs::write(&src_path, b"").unwrap();
        std::fs::write(&dst_path, b"").unwrap();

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

        let s1 = open(&src_path).await;
        sessions::run_on(s1.clone(), |rel| {
            async move {
                rel.execute(
                    "CREATE TABLE ledger (org_id INTEGER NOT NULL, seq INTEGER NOT NULL, note TEXT, PRIMARY KEY (org_id, seq));
                     INSERT INTO ledger VALUES (1, 1, 'keep'), (1, 2, 'updated_src'), (2, 1, 'inserted_src');",
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = s1.lock().await.take() {
            let _ = raw.close().await;
        }

        let d1 = open(&dst_path).await;
        sessions::run_on(d1.clone(), |rel| {
            async move {
                rel.execute(
                    "CREATE TABLE ledger (org_id INTEGER NOT NULL, seq INTEGER NOT NULL, note TEXT, PRIMARY KEY (org_id, seq));
                     INSERT INTO ledger VALUES (1, 1, 'keep'), (1, 2, 'old_dst'), (9, 9, 'extra_dst');",
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = d1.lock().await.take() {
            let _ = raw.close().await;
        }

        let s_cmp = open(&src_path).await;
        let d_cmp = open(&dst_path).await;
        let src_metas = sessions::run_on(s_cmp.clone(), |rel| {
            async move {
                load_table_metas(
                    rel,
                    &SqliteDialect,
                    &Scope::new("s", "main", None),
                    &["ledger".into()],
                )
                .await
                .map_err(DbError::msg)
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        let dst_metas = sessions::run_on(d_cmp.clone(), |rel| {
            async move {
                load_table_metas(
                    rel,
                    &SqliteDialect,
                    &Scope::new("d", "main", None),
                    &["ledger".into()],
                )
                .await
                .map_err(DbError::msg)
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        let mappings = compute_auto_table_mappings(&src_metas, &dst_metas);

        let cmp = run_data_sync_compare(
            DataSyncCompareJob {
                source_session: s_cmp,
                target_session: d_cmp,
                source_dialect: Arc::new(SqliteDialect),
                target_dialect: Arc::new(SqliteDialect),
                source_scope: Scope::new("s", "main", None),
                target_scope: Scope::new("d", "main", None),
                source_metas: src_metas.clone(),
                target_metas: dst_metas.clone(),
                mappings: mappings.clone(),
                options: DataSyncCompareOptions::default(),
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;
        assert!(cmp.fatal_error.is_none());
        let t = &cmp.tables[0];
        assert_eq!(t.insert_count, 1);
        assert_eq!(t.update_count, 1);
        assert_eq!(t.delete_count, 1);
        assert_eq!(t.same_count, 1);
        assert_eq!(t.filtered_preview_rows(DiffFilter::AllRows).len(), 4);
        assert_eq!(t.filtered_preview_rows(DiffFilter::Same).len(), 1);

        let mut plan = build_sync_deploy_plan(
            &cmp.tables,
            Arc::new(SqliteDialect),
            Scope::new("d", "main", None),
            cmp.spill_dir.clone(),
        );
        // Reverse order (simulating Reorder Script in Step 4) and verify execution still converges!
        plan.head_statements.reverse();
        assert_eq!(plan.head_statements.len(), 3);

        let d_exec = open(&dst_path).await;
        let rep = execute_sync_deploy_plan(
            d_exec,
            plan,
            DataSyncDeployOptions::default(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            PauseController::new(),
            |_| {},
        )
        .await;
        assert_eq!(rep.succeeded, 3);
        assert_eq!(rep.failed, 0);

        let s2 = open(&src_path).await;
        let d2 = open(&dst_path).await;
        let cmp2 = run_data_sync_compare(
            DataSyncCompareJob {
                source_session: s2,
                target_session: d2,
                source_dialect: Arc::new(SqliteDialect),
                target_dialect: Arc::new(SqliteDialect),
                source_scope: Scope::new("s", "main", None),
                target_scope: Scope::new("d", "main", None),
                source_metas: src_metas,
                target_metas: dst_metas,
                mappings,
                options: DataSyncCompareOptions::default(),
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;
        assert!(cmp2.tables[0].is_identical(), "{:?}", cmp2.tables[0]);
        drop(cmp);
        drop(cmp2);
        let _ = std::fs::remove_dir_all(&dir);
    });
}
