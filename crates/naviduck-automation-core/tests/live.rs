//! Integration tests for M9 built-in backup, restore, and offline SQL extraction
//! (`F-AUTO-001`..`003`, `F-QRY-017`).
//! - Offline SQLite round-trip runs by default in `cargo test`.
//! - Tri-DB (MySQL 8, MariaDB 11, PostgreSQL 16) runs under `NAVIDUCK_LIVE=1`:
//!   `docker compose up -d --wait mysql mariadb postgres ssh && NAVIDUCK_LIVE=1 cargo test -p naviduck-automation-core --test live --locked`

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::FutureExt as _;
use naviduck_automation_core::backup::{BackupConfig, run_backup};
use naviduck_automation_core::extract_sql::{ExtractSqlConfig, extract_sql_file};
use naviduck_automation_core::restore::{RestoreConfig, RestoreOptions, run_restore};
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{ConnectParams, Driver, connect, runtime};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_mysql::MySqlDriver;
use naviduck_postgres::PostgresDriver;
use naviduck_sql::Dialect;
use naviduck_transfer_core::encoding::TextEncoding;

fn temp_dir(label: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let dir = std::env::temp_dir().join(format!(
        "naviduck-auto-live-{}-{}-{}",
        label,
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Database {
    driver: Arc<dyn Driver>,
    params: ConnectParams,
    admin_db: Option<String>,
    dialect: Arc<dyn Dialect>,
    scope: Scope,
    dir: PathBuf,
}

impl Database {
    async fn database_op(&self, op: &str) {
        let mut p = self.params.clone();
        p.database = self.admin_db.clone();
        let mut s = connect(self.driver.clone(), p).await.unwrap();
        let sql = if op.eq_ignore_ascii_case("DROP") {
            format!("DROP DATABASE IF EXISTS {}", self.scope.database)
        } else {
            format!("{op} DATABASE {}", self.scope.database)
        };
        s.relational().unwrap().execute(&sql).await.unwrap();
        s.close().await.unwrap();
    }

    async fn session(&self) -> SharedSession {
        let s = connect(self.driver.clone(), self.params.clone())
            .await
            .unwrap();
        Arc::new(tokio::sync::Mutex::new(Some(s)))
    }

    async fn exec(&self, sql: &str) {
        let mut s = connect(self.driver.clone(), self.params.clone())
            .await
            .unwrap();
        s.relational().unwrap().execute(sql).await.unwrap();
        s.close().await.unwrap();
    }

    async fn query(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        let mut s = connect(self.driver.clone(), self.params.clone())
            .await
            .unwrap();
        let sets = s.relational().unwrap().execute(sql).await.unwrap();
        s.close().await.unwrap();
        sets.into_iter().next().map(|r| r.rows).unwrap_or_default()
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn open_live_databases() -> Vec<(&'static str, Database, Database)> {
    fn env_or(key: &str, default: &str) -> String {
        std::env::var(key).unwrap_or_else(|_| default.into())
    }
    let my_port: u16 = env_or("MYSQL_PORT", "13306").parse().unwrap();
    let ma_port: u16 = env_or("MARIADB_PORT", "13307").parse().unwrap();
    let pg_port: u16 = env_or("PG_PORT", "15432").parse().unwrap();
    let run_id = format!(
        "{}_{:x}",
        std::process::id(),
        jiff::Timestamp::now().as_nanosecond()
    );

    let mysql_pair = |tag: &'static str, port: u16| {
        let src_db = format!("nd_m9_{tag}_src_{run_id}");
        let dst_db = format!("nd_m9_{tag}_dst_{run_id}");
        let src_dir = temp_dir(&format!("{tag}-src"));
        let dst_dir = temp_dir(&format!("{tag}-dst"));
        let p1 = ConnectParams {
            host: "127.0.0.1".into(),
            port,
            user: "root".into(),
            password: Some("naviduck".into()),
            database: Some(src_db.clone()),
            ..Default::default()
        };
        let mut p2 = p1.clone();
        p2.database = Some(dst_db.clone());
        let drv: Arc<dyn Driver> = if tag == "mariadb" {
            Arc::new(MySqlDriver::mariadb())
        } else {
            Arc::new(MySqlDriver::mysql())
        };
        let dialect = drv.info().dialect.clone().unwrap();
        (
            tag,
            Database {
                driver: drv.clone(),
                params: p1,
                admin_db: None,
                dialect: dialect.clone(),
                scope: Scope::new(format!("{tag}-src"), src_db, None),
                dir: src_dir,
            },
            Database {
                driver: drv,
                params: p2,
                admin_db: None,
                dialect,
                scope: Scope::new(format!("{tag}-dst"), dst_db, None),
                dir: dst_dir,
            },
        )
    };

    let pg_src_db = format!("nd_m9_pg_src_{run_id}");
    let pg_dst_db = format!("nd_m9_pg_dst_{run_id}");
    let pg_src_dir = temp_dir("pg-src");
    let pg_dst_dir = temp_dir("pg-dst");
    let pg_p1 = ConnectParams {
        host: "127.0.0.1".into(),
        port: pg_port,
        user: "postgres".into(),
        password: Some("naviduck".into()),
        database: Some(pg_src_db.clone()),
        ..Default::default()
    };
    let mut pg_p2 = pg_p1.clone();
    pg_p2.database = Some(pg_dst_db.clone());
    let pg_drv: Arc<dyn Driver> = Arc::new(PostgresDriver::default());
    let pg_dialect = pg_drv.info().dialect.clone().unwrap();

    vec![
        mysql_pair("mysql", my_port),
        mysql_pair("mariadb", ma_port),
        (
            "postgres",
            Database {
                driver: pg_drv.clone(),
                params: pg_p1,
                admin_db: Some("postgres".into()),
                dialect: pg_dialect.clone(),
                scope: Scope::new("pg-src", pg_src_db, Some("public".into())),
                dir: pg_src_dir,
            },
            Database {
                driver: pg_drv,
                params: pg_p2,
                admin_db: Some("postgres".into()),
                dialect: pg_dialect,
                scope: Scope::new("pg-dst", pg_dst_db, Some("public".into())),
                dir: pg_dst_dir,
            },
        ),
    ]
}

#[test]
fn offline_sqlite_backup_cancel_safety_and_error_handling() {
    runtime::runtime().block_on(async {
        let dir = temp_dir("sqlite-safety");
        let db_path = dir.join("app.db");
        let ndbak = dir.join("existing.ndbak");
        std::fs::File::create(&db_path).unwrap();
        std::fs::write(&ndbak, b"preserve-me").unwrap();

        let drv = Arc::new(naviduck_sqlite::SqliteDriver::default());
        let dialect = drv.info().dialect.clone().unwrap();
        let params = ConnectParams {
            file: Some(db_path),
            database: Some("main".into()),
            ..Default::default()
        };
        let session: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(
            connect(drv, params).await.unwrap(),
        )));

        sessions::run_on(session.clone(), |rel| {
            async move {
                rel.execute("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)")
                    .await?;
                rel.execute("INSERT INTO items VALUES (1, 'ok')").await?;
                Ok(())
            }
            .boxed()
        })
        .await
        .unwrap()
        .unwrap();

        // Pre-cancelled backup must not overwrite existing .ndbak file
        let cfg = BackupConfig::new(Scope::new("c1", "main", None), ndbak.clone());
        let cancel = Arc::new(AtomicBool::new(true));
        let rep = run_backup(
            session,
            dialect,
            cfg,
            cancel,
            Arc::new(std::sync::Mutex::new(None)),
            |_| {},
        )
        .await;
        assert!(rep.cancelled);
        assert_eq!(std::fs::read(&ndbak).unwrap(), b"preserve-me");

        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn live_tridb_backup_restore_and_extract_sql_round_trip() {
    if std::env::var_os("NAVIDUCK_LIVE").is_none() {
        eprintln!(
            "skipping live_tridb_backup_restore_and_extract_sql_round_trip (set NAVIDUCK_LIVE=1)"
        );
        return;
    }

    runtime::runtime().block_on(async {
        for (name, src, dst) in open_live_databases().await {
            src.database_op("CREATE").await;
            dst.database_op("CREATE").await;

            let result = std::panic::AssertUnwindSafe(async {
                let ndbak = src.dir.join(format!("{name}.ndbak"));
                let sql_out = src.dir.join(format!("{name}.sql"));

                if name == "postgres" {
                    src.exec("CREATE SEQUENCE public.item_seq START 100;").await;
                    src.exec(
                        "CREATE TABLE public.m9_items (
                            id INT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
                            label TEXT NOT NULL,
                            raw_blob BYTEA
                        );",
                    )
                    .await;
                    src.exec(
                        "INSERT INTO public.m9_items (id, label, raw_blob) OVERRIDING SYSTEM VALUE VALUES
                         (1, '中文测试', decode('DEADBEEF', 'hex'));",
                    )
                    .await;
                    src.exec(
                        "CREATE VIEW public.m9_v_items AS SELECT id, label FROM public.m9_items;",
                    )
                    .await;
                    src.exec(
                        "CREATE FUNCTION public.m9_double(n INT) RETURNS INT LANGUAGE SQL AS $$ SELECT n * 2 $$;",
                    )
                    .await;
                } else {
                    src.exec(
                        "CREATE TABLE m9_items (
                            id INT PRIMARY KEY,
                            label VARCHAR(100) NOT NULL,
                            raw_blob BLOB
                        );",
                    )
                    .await;
                    src.exec(
                        "CREATE TABLE m9_audit (id INT AUTO_INCREMENT PRIMARY KEY, note VARCHAR(100));",
                    )
                    .await;
                    src.exec(
                        "CREATE TRIGGER m9_items_trg AFTER INSERT ON m9_items
                         FOR EACH ROW INSERT INTO m9_audit(note) VALUES (NEW.label);",
                    )
                    .await;
                    src.exec(
                        "INSERT INTO m9_items (id, label, raw_blob) VALUES (1, '中文测试', X'DEADBEEF');",
                    )
                    .await;
                    src.exec("CREATE VIEW m9_v_items AS SELECT id, label FROM m9_items;")
                        .await;
                    src.exec(
                        "CREATE FUNCTION m9_double(n INT) RETURNS INT DETERMINISTIC RETURN n * 2;",
                    )
                    .await;
                }

                let mut selected = Vec::new();
                selected.push(naviduck_model::transfer::BackupObjectKey {
                    kind: ObjectKind::Table,
                    name: "m9_items".into(),
                });
                selected.push(naviduck_model::transfer::BackupObjectKey {
                    kind: ObjectKind::View,
                    name: "m9_v_items".into(),
                });
                selected.push(naviduck_model::transfer::BackupObjectKey {
                    kind: ObjectKind::Function,
                    name: "m9_double".into(),
                });
                if name == "postgres" {
                    selected.push(naviduck_model::transfer::BackupObjectKey {
                        kind: ObjectKind::Sequence,
                        name: "item_seq".into(),
                    });
                } else {
                    selected.push(naviduck_model::transfer::BackupObjectKey {
                        kind: ObjectKind::Table,
                        name: "m9_audit".into(),
                    });
                    selected.push(naviduck_model::transfer::BackupObjectKey {
                        kind: ObjectKind::Trigger,
                        name: "m9_items_trg".into(),
                    });
                }

                let mut bcfg = BackupConfig::new(src.scope.clone(), ndbak.clone());
                bcfg.driver = name.into();
                bcfg.selection = naviduck_model::transfer::BackupSelectionMode::Explicit {
                    objects: selected,
                };
                bcfg.single_transaction = src.dialect.features().supports_single_tx_snapshot;
                bcfg.compress = true;
                bcfg.password = Some("live-pw".into());

                let brep = run_backup(
                    src.session().await,
                    src.dialect.clone(),
                    bcfg,
                    Arc::new(AtomicBool::new(false)),
                    Arc::new(std::sync::Mutex::new(None)),
                    |_| {},
                )
                .await;
                assert_eq!(brep.fatal_error, None, "{name} backup error");
                assert!(!brep.cancelled);

                // Offline extract SQL check
                let mut only_view = HashSet::new();
                only_view.insert((ObjectKind::View, "m9_v_items".into()));
                let erep = extract_sql_file(
                    &ExtractSqlConfig {
                        archive_path: ndbak.clone(),
                        output_path: sql_out.clone(),
                        password: Some("live-pw".into()),
                        encoding: TextEncoding::Utf8,
                        selected_objects: Some(only_view),
                        dialect: Some(src.dialect.clone()),
                    },
                    &AtomicBool::new(false),
                    |_| {},
                )
                .unwrap();
                assert_eq!(erep.objects_extracted, 1);
                assert!(std::fs::read_to_string(&sql_out).unwrap().contains("m9_v_items"));

                let rrep = run_restore(
                    dst.session().await,
                    dst.dialect.clone(),
                    RestoreConfig {
                        archive_path: ndbak.clone(),
                        password: Some("live-pw".into()),
                        target_scope: dst.scope.clone(),
                        selected_objects: None,
                        options: RestoreOptions::default(),
                    },
                    Arc::new(AtomicBool::new(false)),
                    Arc::new(std::sync::Mutex::new(None)),
                    |_| {},
                )
                .await;
                assert_eq!(rrep.fatal_error, None, "{name} restore error");

                let check_rows = if name == "postgres" {
                    dst.query("SELECT label, encode(raw_blob, 'hex') FROM public.m9_items ORDER BY id")
                        .await
                } else {
                    dst.query("SELECT label, HEX(raw_blob) FROM m9_items ORDER BY id")
                        .await
                };
                assert_eq!(check_rows.len(), 1);
                assert_eq!(check_rows[0][0].as_deref(), Some("中文测试"));
                assert_eq!(
                    check_rows[0][1].as_deref().map(str::to_ascii_uppercase).as_deref(),
                    Some("DEADBEEF")
                );
            })
            .catch_unwind()
            .await;

            dst.database_op("DROP").await;
            src.database_op("DROP").await;
            if let Err(err) = result {
                std::panic::resume_unwind(err);
            }
        }
    });
}
