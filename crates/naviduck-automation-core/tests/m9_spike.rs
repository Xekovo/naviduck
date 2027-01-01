//! 100k-row Data Generation streaming benchmark (`NAVIDUCK_M9_SPIKE=1`, `91-data-generation.md` §5.1).
//! Run with:
//! `NAVIDUCK_M9_SPIKE=1 cargo test -p naviduck-automation-core --test m9_spike --locked -- --nocapture`

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use naviduck_automation_core::datagen::{
    DataGenerationConfig, TableGenerationSpec, load_table_columns_meta, run_data_generation,
};
use naviduck_db::session_exec::SharedSession;
use naviduck_db::{ConnectParams, Driver, connect, runtime};
use naviduck_model::datagen::DataGenerationOptions;
use naviduck_model::object::Scope;
use naviduck_sqlite::SqliteDriver;

#[test]
fn datagen_100k_rows_streaming_sqlite_benchmark() {
    if std::env::var("NAVIDUCK_M9_SPIKE").as_deref() != Ok("1") {
        return;
    }

    let dir = std::env::temp_dir().join(format!("naviduck-m9-spike-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("spike.db");
    std::fs::File::create(&db_path).unwrap();

    runtime::runtime().block_on(async {
        let drv: Arc<dyn Driver> = Arc::new(SqliteDriver::default());
        let dialect = drv.info().dialect.clone().unwrap();
        let params = ConnectParams {
            file: Some(db_path.clone()),
            ..Default::default()
        };
        let scope = Scope::new("spike", "main", None);

        let mut setup = connect(drv.clone(), params.clone()).await.unwrap();
        setup
            .relational()
            .unwrap()
            .execute(
                "CREATE TABLE bench_rows (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    email TEXT NOT NULL,
                    full_name TEXT NOT NULL,
                    amount NUMERIC(10, 2) NOT NULL,
                    created_at TEXT NOT NULL
                )",
            )
            .await
            .unwrap();
        let cols = load_table_columns_meta(
            setup.relational().unwrap(),
            dialect.as_ref(),
            &scope,
            "bench_rows",
        )
        .await
        .unwrap();
        setup.close().await.unwrap();

        let mut spec = TableGenerationSpec::from_metadata("bench_rows".into(), cols);
        spec.number_of_rows = 100_000;
        spec.seed = Some(777);

        let session: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(
            connect(drv.clone(), params.clone()).await.unwrap(),
        )));

        let started = Instant::now();
        let report = run_data_generation(
            session,
            dialect,
            DataGenerationConfig {
                scope,
                tables: vec![spec],
                table_order: vec!["bench_rows".into()],
                options: DataGenerationOptions {
                    batch_size: 1_000,
                    use_transaction: true,
                    extended_insert: true,
                    ..Default::default()
                },
                fallback_seed: 777,
            },
            Arc::new(AtomicBool::new(false)),
            Arc::new(std::sync::Mutex::new(None)),
            |_| {},
        )
        .await;
        let elapsed = started.elapsed();

        assert_eq!(report.fatal_error, None);
        assert_eq!(report.transferred_rows, 100_000);
        println!(
            "[m9_spike] generated & inserted 100,000 rows in {:.2}ms ({:.0} rows/sec)",
            elapsed.as_secs_f64() * 1000.0,
            100_000.0 / elapsed.as_secs_f64()
        );

        let mut verify = connect(drv, params).await.unwrap();
        let sets = verify
            .relational()
            .unwrap()
            .execute("SELECT COUNT(*) FROM bench_rows")
            .await
            .unwrap();
        assert_eq!(sets[0].rows[0][0].as_deref(), Some("100000"));
        verify.close().await.unwrap();
    });

    let _ = std::fs::remove_dir_all(&dir);
}
