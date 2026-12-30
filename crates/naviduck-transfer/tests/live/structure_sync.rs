//! Integration tests for M8 Structure Synchronization (`F-XFER-003`):
//! offline SQLite schema diff/deploy/trigger-only/baseline + optional live multi-server sync.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use naviduck_db::{ConnectParams, connect};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{StructureCompareOptions, StructureDeployOptions};
use naviduck_schema::schema_diff::{SchemaDiffOp, SchemaItemKind};
use naviduck_session::sessions::{self, SharedSession};
use naviduck_sql::Dialect;
use naviduck_sqlite::{SqliteDialect, SqliteDriver};
use naviduck_transfer::pipeline::export::PauseController;
use naviduck_transfer::pipeline::structure_sync::{
    StructureDeployOutcome, StructureSyncCompareJob, build_structure_deploy_plan,
    execute_structure_deploy, run_structure_compare,
};

#[allow(clippy::too_many_arguments)]
pub(super) async fn compare_deploy_and_verify_same(
    open_src: impl AsyncFn() -> SharedSession,
    open_dst: impl AsyncFn() -> SharedSession,
    src_dialect: Arc<dyn Dialect>,
    dst_dialect: Arc<dyn Dialect>,
    src_scope: Scope,
    dst_scope: Scope,
    driver_name: &str,
    server_version: &str,
    options: StructureCompareOptions,
) {
    let s1 = open_src().await;
    let d1 = open_dst().await;

    let cmp1 = run_structure_compare(
        StructureSyncCompareJob {
            source_session: s1,
            target_session: d1,
            source_dialect: src_dialect.clone(),
            target_dialect: dst_dialect.clone(),
            source_scope: src_scope.clone(),
            target_scope: dst_scope.clone(),
            source_driver: driver_name.into(),
            source_version: server_version.into(),
            target_driver: driver_name.into(),
            target_version: server_version.into(),
            options: options.clone(),
            include_system: false,
        },
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        |_| {},
    )
    .await;
    assert!(cmp1.fatal_error.is_none(), "{:?}", cmp1.fatal_error);
    assert!(
        cmp1.plan
            .items
            .iter()
            .any(|it| it.op != SchemaDiffOp::Same && it.selected),
        "expected selectable structural diffs before deploy: {:?}",
        cmp1.plan.items
    );

    let plan = build_structure_deploy_plan(
        &cmp1.plan.items,
        dst_dialect.clone(),
        dst_scope.clone(),
        driver_name.into(),
        server_version.into(),
        options.clone(),
    );
    assert!(!plan.statements.is_empty());

    let d_exec = open_dst().await;
    let outcome = execute_structure_deploy(
        d_exec,
        plan,
        StructureDeployOptions::default(),
        false,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        PauseController::new(),
        |_| {},
    )
    .await;
    match outcome {
        StructureDeployOutcome::Completed(rep) => {
            assert_eq!(rep.failed, 0, "{rep:?}");
            assert!(rep.succeeded > 0, "{rep:?}");
        }
        other => panic!("unexpected baseline/outcome: {other:?}"),
    }

    let s2 = open_src().await;
    let d2 = open_dst().await;
    let cmp2 = run_structure_compare(
        StructureSyncCompareJob {
            source_session: s2,
            target_session: d2,
            source_dialect: src_dialect.clone(),
            target_dialect: dst_dialect.clone(),
            source_scope: src_scope.clone(),
            target_scope: dst_scope.clone(),
            source_driver: driver_name.into(),
            source_version: server_version.into(),
            target_driver: driver_name.into(),
            target_version: server_version.into(),
            options: options.clone(),
            include_system: false,
        },
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(None)),
        |_| {},
    )
    .await;
    assert!(cmp2.fatal_error.is_none(), "{:?}", cmp2.fatal_error);
    let has_sqlite_backup = cmp2
        .plan
        .items
        .iter()
        .any(|it| it.op == SchemaDiffOp::Delete && it.name.contains("_old_"));
    for it in &cmp2.plan.items {
        if it.op == SchemaDiffOp::Delete && it.name.contains("_old_") {
            continue;
        }
        assert_eq!(
            it.op,
            SchemaDiffOp::Same,
            "expected Same after structure sync for {:?} `{}`, got {:?} (stmts: {:?}, err: {:?})",
            it.kind,
            it.name,
            it.op,
            it.statements,
            it.parse_error
        );
    }
    if has_sqlite_backup {
        // Deploying once more drops the SQLite rebuild backup table so recompare is 100% Same.
        let cleanup_plan = build_structure_deploy_plan(
            &cmp2.plan.items,
            dst_dialect.clone(),
            dst_scope.clone(),
            driver_name.into(),
            server_version.into(),
            options.clone(),
        );
        let d_clean = open_dst().await;
        let _ = execute_structure_deploy(
            d_clean,
            cleanup_plan,
            StructureDeployOptions::default(),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            PauseController::new(),
            |_| {},
        )
        .await;
        let cmp3 = run_structure_compare(
            StructureSyncCompareJob {
                source_session: open_src().await,
                target_session: open_dst().await,
                source_dialect: src_dialect,
                target_dialect: dst_dialect,
                source_scope: src_scope,
                target_scope: dst_scope,
                source_driver: driver_name.into(),
                source_version: server_version.into(),
                target_driver: driver_name.into(),
                target_version: server_version.into(),
                options,
                include_system: false,
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;
        assert!(
            cmp3.plan.items.iter().all(|it| it.op == SchemaDiffOp::Same),
            "{:?}",
            cmp3.plan.items
        );
    }
}

#[test]
fn sqlite_structure_sync_handles_tables_fk_indexes_views_and_trigger_only_edits() {
    naviduck_db::runtime::runtime().block_on(async {
        let dir = std::env::temp_dir().join(format!("naviduck-live-ss-{}", std::process::id()));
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
                    "CREATE TABLE authors (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
                     CREATE TABLE books (id INTEGER PRIMARY KEY, author_id INTEGER REFERENCES authors(id), title TEXT);
                     CREATE INDEX idx_books_title ON books(title);
                     CREATE TRIGGER tr_books_ins AFTER INSERT ON books BEGIN UPDATE authors SET name = name; END;
                     CREATE VIEW v_books AS SELECT id, title FROM books;",
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = s1.lock().await.take() {
            raw.close().await.unwrap();
        }

        let d1 = open(&dst_path).await;
        sessions::run_on(d1.clone(), |rel| {
            async move {
                rel.execute(
                    "CREATE TABLE authors (id INTEGER PRIMARY KEY, name VARCHAR(40));
                     CREATE TABLE obsolete_tbl (id INTEGER PRIMARY KEY);
                     CREATE VIEW v_books AS SELECT id FROM authors;",
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = d1.lock().await.take() {
            raw.close().await.unwrap();
        }

        let dialect = Arc::new(SqliteDialect);
        let src_scope = Scope::new("s", "main", None);
        let dst_scope = Scope::new("d", "main", None);

        compare_deploy_and_verify_same(
            || open(&src_path),
            || open(&dst_path),
            dialect.clone(),
            dialect.clone(),
            src_scope.clone(),
            dst_scope.clone(),
            "sqlite",
            "3",
            StructureCompareOptions::default(),
        )
        .await;

        // Now modify ONLY the trigger on source and confirm SQLite updates the trigger
        // without rebuilding the whole `books` table.
        let s_mod = open(&src_path).await;
        sessions::run_on(s_mod.clone(), |rel| {
            async move {
                rel.execute(
                    "DROP TRIGGER tr_books_ins;
                     CREATE TRIGGER tr_books_ins AFTER INSERT ON books BEGIN UPDATE authors SET name = upper(name); END;",
                )
                .await
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();
        if let Some(raw) = s_mod.lock().await.take() {
            raw.close().await.unwrap();
        }

        let cmp_trig = run_structure_compare(
            StructureSyncCompareJob {
                source_session: open(&src_path).await,
                target_session: open(&dst_path).await,
                source_dialect: dialect.clone(),
                target_dialect: dialect.clone(),
                source_scope: src_scope.clone(),
                target_scope: dst_scope.clone(),
                source_driver: "sqlite".into(),
                source_version: "3".into(),
                target_driver: "sqlite".into(),
                target_version: "3".into(),
                options: StructureCompareOptions::default(),
                include_system: false,
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        )
        .await;
        let books_diff = cmp_trig
            .plan
            .items
            .iter()
            .find(|i| i.kind == SchemaItemKind::Table && i.name == "books")
            .unwrap();
        assert_eq!(books_diff.op, SchemaDiffOp::Modify);
        assert!(
            books_diff
                .statements
                .iter()
                .all(|s| !s.to_ascii_uppercase().contains("RENAME TO")),
            "trigger-only diff must not rebuild SQLite table: {:?}",
            books_diff.statements
        );

        compare_deploy_and_verify_same(
            || open(&src_path),
            || open(&dst_path),
            dialect.clone(),
            dialect,
            src_scope,
            dst_scope,
            "sqlite",
            "3",
            StructureCompareOptions::default(),
        )
        .await;

        let _ = std::fs::remove_dir_all(&dir);
    });
}
