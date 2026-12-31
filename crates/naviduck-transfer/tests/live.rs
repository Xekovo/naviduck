//! M6 integration tests. Only use the local docker-compose servers, never a saved connection.
//! NAVIDUCK_LIVE=1 cargo test -p naviduck-transfer --test live --locked

#[path = "live/data_dictionary.rs"]
mod data_dictionary;
#[path = "live/data_sync.rs"]
mod data_sync;
#[path = "live/data_transfer.rs"]
mod data_transfer;
#[path = "live/structure_sync.rs"]
mod structure_sync;
#[path = "live/wizard.rs"]
mod wizard;

use std::io::Write;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::FutureExt;
use naviduck_db::{ConnectParams, Driver, connect, runtime};
use naviduck_model::object::Scope;
use naviduck_mysql::MySqlDriver;
use naviduck_postgres::PostgresDriver;
use naviduck_session::sessions::SharedSession;
use naviduck_sql::Dialect;
use naviduck_transfer::dump::{DumpMode, DumpSqlConfig, dump_sql_file};
use naviduck_transfer::runner::{
    RunSqlConfig, RunSqlEvent, execute_sql_file, finish_pending_transaction,
};

struct Database {
    driver: Arc<dyn Driver>,
    params: ConnectParams,
    dialect: Arc<dyn Dialect>,
    scope: Scope,
    dir: PathBuf,
}

impl Database {
    async fn session(&self) -> SharedSession {
        let s = connect(self.driver.clone(), self.params.clone())
            .await
            .unwrap();
        Arc::new(tokio::sync::Mutex::new(Some(s)))
    }

    async fn query(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        let mut s = connect(self.driver.clone(), self.params.clone())
            .await
            .unwrap();
        let rows = s
            .relational()
            .unwrap()
            .execute(sql)
            .await
            .unwrap()
            .into_iter()
            .next()
            .map(|set| set.rows)
            .unwrap_or_default();
        s.close().await.unwrap();
        rows
    }

    async fn database_op(&self, op: &str) {
        let mut params = self.params.clone();
        params.database = self.scope.schema.as_ref().map(|_| "postgres".into());
        let mut admin = connect(self.driver.clone(), params).await.unwrap();
        let sql = format!("{op} DATABASE {}", self.scope.database);
        admin.relational().unwrap().execute(&sql).await.unwrap();
        admin.close().await.unwrap();
    }

    async fn replay(&self, path: PathBuf) {
        let report = execute_sql_file(
            self.session().await,
            self.dialect.clone(),
            RunSqlConfig {
                path,
                ..Default::default()
            },
            Default::default(),
            Default::default(),
            |event| {
                if let RunSqlEvent::StatementError {
                    snippet, message, ..
                } = event
                {
                    eprintln!("{snippet}: {message}");
                }
            },
        )
        .await;
        assert_eq!(report.error_count, 0, "{report:?}");
        assert!(
            !report.cancelled && report.fatal_error.is_none(),
            "{report:?}"
        );
        assert_eq!(report.bytes_read, report.total_bytes);
    }
}

fn run(driver: Arc<dyn Driver>, port: u16, test: impl AsyncFnOnce(&Database)) {
    if std::env::var("NAVIDUCK_LIVE").as_deref() != Ok("1") {
        return;
    }
    let dialect = driver.info().dialect.clone().unwrap();
    let pg = dialect.features().has_schemas;
    let name = format!(
        "nd_m6_{port}_{}_{:x}",
        std::process::id(),
        jiff::Timestamp::now().as_nanosecond()
    );
    let db = Database {
        driver,
        dialect,
        params: ConnectParams {
            host: "127.0.0.1".into(),
            port,
            user: if pg { "postgres" } else { "root" }.into(),
            password: Some("naviduck".into()),
            database: Some(name.clone()),
            ..Default::default()
        },
        scope: Scope::new("live", &name, pg.then(|| "public".into())),
        dir: std::env::temp_dir().join(&name),
    };
    runtime::runtime().block_on(async {
        std::fs::create_dir(&db.dir).unwrap();
        db.database_op("CREATE").await;
        let result = AssertUnwindSafe(test(&db)).catch_unwind().await;
        db.database_op("DROP").await;
        std::fs::remove_dir_all(&db.dir).unwrap();
        if let Err(err) = result {
            std::panic::resume_unwind(err);
        }
    });
}

#[test]
fn mysql() {
    run(Arc::new(MySqlDriver::mysql()), 13306, suite);
}
#[test]
fn mariadb() {
    run(Arc::new(MySqlDriver::mariadb()), 13307, suite);
}
#[test]
fn postgres() {
    run(Arc::new(PostgresDriver::default()), 15432, suite);
}

async fn suite(db: &Database) {
    dump_and_restore(db).await;
    script_transactions(db).await;
    wizard::round_trip(db).await;
    transfer_round_trip(db).await;
    data_sync_round_trip(db).await;
    structure_sync_round_trip(db).await;
    data_dictionary::data_dictionary_round_trip(db).await;
    lost_connection(db).await;
}

async fn data_sync_round_trip(db: &Database) {
    let target_name = format!("{}_ds", db.scope.database);
    let mut dst_params = db.params.clone();
    dst_params.database = Some(target_name.clone());
    let dst = Database {
        driver: db.driver.clone(),
        params: dst_params,
        dialect: db.dialect.clone(),
        scope: Scope::new("live_ds_dst", &target_name, db.scope.schema.clone()),
        dir: db.dir.join("ds"),
    };
    dst.database_op("CREATE").await;
    let result = AssertUnwindSafe(async {
        let create_sql = "CREATE TABLE ds_items (id INTEGER PRIMARY KEY, label VARCHAR(64), amount DECIMAL(10, 2));";
        db.query(create_sql).await;
        dst.query(create_sql).await;
        db.query(
            "INSERT INTO ds_items VALUES (1, 'same', 10.50), (2, 'upd_src', 20.00), (3, 'ins_src', 30.25);",
        )
        .await;
        dst.query(
            "INSERT INTO ds_items VALUES (1, 'same', 10.5), (2, 'upd_dst', 99.00), (4, 'del_dst', 40.00);",
        )
        .await;

        data_sync::compare_deploy_and_verify_zero(
            || db.session(),
            || dst.session(),
            db.dialect.clone(),
            dst.dialect.clone(),
            db.scope.clone(),
            dst.scope.clone(),
            &["ds_items".into()],
        )
        .await;

        // Verify PostgreSQL savepoint isolation under use_transaction + continue_on_error.
        if db.dialect.features().errors_abort_transaction {
            let stmts = vec![
                naviduck_transfer::pipeline::deploy::DeployStatement {
                    label: "good 1".into(),
                    sql: format!(
                        "INSERT INTO {} (id, label, amount) VALUES (10, 'sp_ok', 1.0)",
                        dst.dialect.qualified(&dst.scope, "ds_items")
                    ),
                    enabled: true,
                },
                naviduck_transfer::pipeline::deploy::DeployStatement {
                    label: "bad dup".into(),
                    sql: format!(
                        "INSERT INTO {} (id, label, amount) VALUES (1, 'dup', 1.0)",
                        dst.dialect.qualified(&dst.scope, "ds_items")
                    ),
                    enabled: true,
                },
                naviduck_transfer::pipeline::deploy::DeployStatement {
                    label: "good 2".into(),
                    sql: format!(
                        "INSERT INTO {} (id, label, amount) VALUES (11, 'sp_ok2', 2.0)",
                        dst.dialect.qualified(&dst.scope, "ds_items")
                    ),
                    enabled: true,
                },
            ];
            let rep = naviduck_transfer::pipeline::deploy::run_deploy_script(
                dst.session().await,
                dst.dialect.clone(),
                dst.scope.clone(),
                stmts,
                naviduck_transfer::pipeline::deploy::DeployRunOptions {
                    use_transaction: true,
                    continue_on_error: true,
                    batch_multiple: false,
                    log_queries: false,
                },
                Default::default(),
                Default::default(),
                naviduck_transfer::pipeline::export::PauseController::new(),
                |_| {},
            )
            .await;
            assert_eq!(rep.succeeded, 2, "{rep:?}");
            assert_eq!(rep.failed, 1, "{rep:?}");
        }
    })
    .catch_unwind()
    .await;
    dst.database_op("DROP").await;
    if let Err(err) = result {
        std::panic::resume_unwind(err);
    }
}

async fn transfer_round_trip(db: &Database) {
    let target_name = format!("{}_dt", db.scope.database);
    let mut dst_params = db.params.clone();
    dst_params.database = Some(target_name.clone());
    let dst = Database {
        driver: db.driver.clone(),
        params: dst_params,
        dialect: db.dialect.clone(),
        scope: Scope::new("live_dst", &target_name, db.scope.schema.clone()),
        dir: db.dir.join("dt"),
    };
    dst.database_op("CREATE").await;
    let result = AssertUnwindSafe(async {
        data_transfer::round_trip_database(
            db.session().await,
            dst.session().await,
            db.dialect.clone(),
            dst.dialect.clone(),
            db.scope.clone(),
            dst.scope.clone(),
        )
        .await;

        assert_eq!(
            dst.query("SELECT COUNT(*) FROM items").await,
            [vec![Some("100000".into())]]
        );
        assert_eq!(
            dst.query("SELECT n FROM item_view ORDER BY id").await,
            [vec![Some("8".into())], vec![Some("9".into())]]
        );
        assert_eq!(
            dst.query("SELECT COUNT(*) FROM z_owner").await,
            [vec![Some("3".into())]]
        );
        let mut session = dst.session().await.lock().await.take().unwrap();
        let mut fk_counts = Vec::new();
        for table in ["a_item", "z_owner"] {
            let keys = session
                .relational()
                .unwrap()
                .foreign_keys(&dst.scope, table)
                .await;
            fk_counts.push((table, keys.map(|k| k.len())));
        }
        session.close().await.unwrap();
        for (table, count) in fk_counts {
            assert_eq!(count.unwrap(), 1, "missing FK on {table}");
        }
    })
    .catch_unwind()
    .await;
    dst.database_op("DROP").await;
    if let Err(err) = result {
        std::panic::resume_unwind(err);
    }
}

async fn structure_sync_round_trip(db: &Database) {
    let target_name = format!("{}_ss", db.scope.database);
    let mut dst_params = db.params.clone();
    dst_params.database = Some(target_name.clone());
    let dst = Database {
        driver: db.driver.clone(),
        params: dst_params,
        dialect: db.dialect.clone(),
        scope: Scope::new("live_ss_dst", &target_name, db.scope.schema.clone()),
        dir: db.dir.join("ss"),
    };
    dst.database_op("CREATE").await;
    let pg = db.scope.schema.is_some();
    let result = AssertUnwindSafe(async {
        let src_setup = if pg {
            "CREATE TABLE ss_authors (id INTEGER PRIMARY KEY, name VARCHAR(80) NOT NULL);
             CREATE TABLE ss_books (id INTEGER PRIMARY KEY, author_id INTEGER NOT NULL REFERENCES ss_authors(id), title TEXT NOT NULL);
             CREATE INDEX idx_ss_books_title ON ss_books (title);
             CREATE VIEW v_ss_books AS SELECT id, title FROM ss_books;
             CREATE SEQUENCE ss_seq START WITH 10 INCREMENT BY 2;
             CREATE FUNCTION ss_add(a integer, b integer) RETURNS integer LANGUAGE SQL AS $$ SELECT a + b; $$;"
        } else {
            "CREATE TABLE ss_authors (id INTEGER PRIMARY KEY, name VARCHAR(80) NOT NULL);
             CREATE TABLE ss_books (id INTEGER PRIMARY KEY, author_id INTEGER NOT NULL, title VARCHAR(120) NOT NULL, INDEX idx_ss_books_title (title), CONSTRAINT fk_ss_author FOREIGN KEY (author_id) REFERENCES ss_authors(id));
             CREATE VIEW v_ss_books AS SELECT id, title FROM ss_books;"
        };
        let dst_setup = "CREATE TABLE ss_authors (id INTEGER PRIMARY KEY, name VARCHAR(40));
                         CREATE TABLE ss_obsolete (id INTEGER PRIMARY KEY);";
        db.query(src_setup).await;
        dst.query(dst_setup).await;

        let driver_id = db.driver.info().id.clone();
        let ver = if pg {
            "16"
        } else if driver_id == "mariadb" {
            "11"
        } else {
            "8"
        };
        structure_sync::compare_deploy_and_verify_same(
            || db.session(),
            || dst.session(),
            db.dialect.clone(),
            dst.dialect.clone(),
            db.scope.clone(),
            dst.scope.clone(),
            &driver_id,
            ver,
            naviduck_model::transfer::StructureCompareOptions::default(),
        )
        .await;
    })
    .catch_unwind()
    .await;
    dst.database_op("DROP").await;
    if let Err(err) = result {
        std::panic::resume_unwind(err);
    }
}

async fn dump_and_restore(db: &Database) {
    let pg = db.scope.schema.is_some();
    let (binary, date, routines) = if pg {
        (
            "BYTEA",
            "TIMESTAMP(6)",
            r#"
CREATE FUNCTION bump() RETURNS trigger LANGUAGE plpgsql AS $fn$
BEGIN NEW.n := NEW.n + 1; RETURN NEW; END; $fn$;
CREATE TRIGGER inc BEFORE INSERT ON a_item FOR EACH ROW EXECUTE FUNCTION bump();"#,
        )
    } else {
        (
            "BLOB",
            "DATETIME(6)",
            r#"
DELIMITER ;;
CREATE PROCEDURE bump() BEGIN SELECT 1; END;;
CREATE TRIGGER inc BEFORE INSERT ON a_item FOR EACH ROW BEGIN SET NEW.n = NEW.n + 1; END;;
DELIMITER ;"#,
        )
    };
    let text = db.dialect.string_literal("雪'☃;\n\\path");
    let blob = db.dialect.blob_literal(&[0, 1, 255]);
    let empty = if pg { "''::bytea" } else { "X''" };
    let script = db.dir.join("schema.sql");
    std::fs::write(&script, format!("
CREATE TABLE z_owner (id INTEGER PRIMARY KEY, item_id INTEGER, label TEXT, amount DECIMAL(32,10), payload {binary}, stamp {date});
CREATE TABLE a_item (id INTEGER PRIMARY KEY, owner_id INTEGER, n INTEGER NOT NULL, CONSTRAINT item_owner FOREIGN KEY(owner_id) REFERENCES z_owner(id));
ALTER TABLE z_owner ADD CONSTRAINT owner_item FOREIGN KEY(item_id) REFERENCES a_item(id);
CREATE VIEW item_view AS SELECT id, n FROM a_item;
{routines}
INSERT INTO z_owner VALUES (1,NULL,{text},1234567890123456789012.0123456789,{blob},'2025-01-02 03:04:05.123456'),(2,NULL,'',0,{empty},NULL),(3,NULL,NULL,NULL,NULL,NULL);
INSERT INTO a_item VALUES (10,1,7);
UPDATE z_owner SET item_id = 10 WHERE id = 1;
")).unwrap();
    db.replay(script).await;
    let data = if pg {
        "SELECT id,item_id,label,amount::text,encode(payload,'hex'),stamp::text FROM z_owner ORDER BY id"
    } else {
        "SELECT id,item_id,label,amount,HEX(payload),stamp FROM z_owner ORDER BY id"
    };
    let expected = db.query(data).await;
    assert_eq!(
        expected[0][3].as_deref(),
        Some("1234567890123456789012.0123456789")
    );
    let path = db.dir.join("dump.sql");
    let mut config = DumpSqlConfig::new(db.scope.clone(), path.clone(), DumpMode::StructureAndData);
    config.batch_rows = 2;
    let report = dump_sql_file(
        db.session().await,
        db.dialect.clone(),
        config,
        Default::default(),
        Default::default(),
        |_| {},
    )
    .await;
    assert_eq!(report.rows_written, 4, "{report:?}");
    assert!(report.fatal_error.is_none(), "{report:?}");
    // Recreate an empty database; no source objects may mask missing definitions or data.
    db.database_op("DROP").await;
    db.database_op("CREATE").await;
    db.replay(path).await;
    assert_eq!(db.query(data).await, expected);
    if !pg {
        assert_eq!(db.query("CALL bump()").await, [vec![Some("1".into())]]);
    }
    db.query("INSERT INTO a_item VALUES (11,1,8)").await;
    assert_eq!(
        db.query("SELECT n FROM item_view ORDER BY id").await,
        [vec![Some("8".into())], vec![Some("9".into())]]
    );
    let mut session = db.session().await.lock().await.take().unwrap();
    for table in ["a_item", "z_owner"] {
        let keys = session
            .relational()
            .unwrap()
            .foreign_keys(&db.scope, table)
            .await
            .unwrap();
        assert_eq!(keys.len(), 1);
    }
    session.close().await.unwrap();
}

async fn script_transactions(db: &Database) {
    db.query("CREATE TABLE tx_test (id INTEGER PRIMARY KEY)")
        .await;
    for cancel in [false, true] {
        let path = db.dir.join("tx.sql");
        let insert = "INSERT INTO tx_test VALUES (1);\n";
        let sql = if cancel {
            (1..=100)
                .map(|i| format!("INSERT INTO tx_test VALUES ({i});\n"))
                .collect()
        } else {
            format!("{insert}{insert}INSERT INTO tx_test VALUES (2);")
        };
        std::fs::write(&path, sql).unwrap();
        let session = db.session().await;
        let flag = Arc::new(AtomicBool::new(false));
        let report = execute_sql_file(
            session.clone(),
            db.dialect.clone(),
            RunSqlConfig {
                path,
                autocommit_off: true,
                continue_on_error: true,
                ..Default::default()
            },
            flag.clone(),
            Default::default(),
            move |event| {
                if cancel
                    && matches!(
                        event,
                        RunSqlEvent::Progress {
                            statements_executed: 25,
                            ..
                        }
                    )
                {
                    flag.store(true, Ordering::Release);
                }
            },
        )
        .await;
        assert!(
            report.pending_transaction && report.fatal_error.is_none(),
            "{report:?}"
        );
        assert_eq!(report.cancelled, cancel);
        assert_eq!(report.error_count, u64::from(!cancel));
        assert_eq!(report.statements_executed, if cancel { 25 } else { 2 });
        finish_pending_transaction(session, false).await.unwrap();
        assert!(db.query("SELECT id FROM tx_test").await.is_empty());
    }
}

async fn lost_connection(db: &Database) {
    // Expire only this disposable script session, never another client's connection.
    let session = db.session().await;
    let timeout = if db.scope.schema.is_some() {
        "SET idle_session_timeout = '1s'"
    } else {
        "SET SESSION wait_timeout = 1"
    };
    session
        .lock()
        .await
        .as_mut()
        .unwrap()
        .relational()
        .unwrap()
        .execute(timeout)
        .await
        .unwrap();
    let path = db.dir.join("expired.sql");
    std::fs::write(
        &path,
        "INSERT INTO tx_test VALUES (1); INSERT INTO tx_test VALUES (2);",
    )
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let report = execute_sql_file(
        session,
        db.dialect.clone(),
        RunSqlConfig {
            path,
            continue_on_error: true,
            ..Default::default()
        },
        Default::default(),
        Default::default(),
        |_| {},
    )
    .await;
    assert!(
        report.session_lost && report.outcome_unknown && report.fatal_error.is_some(),
        "{report:?}"
    );
    assert_eq!(report.statements_executed, 0);
    assert_eq!(report.error_count, 1);
    assert!(db.query("SELECT id FROM tx_test").await.is_empty());
}

#[test]
fn large_script() {
    run(Arc::new(PostgresDriver::default()), 15432, async |db| {
        let path = db.dir.join("large.sql");
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        writeln!(file, "CREATE TABLE lengths (n INTEGER);").unwrap();
        let payload = "a;b".repeat(17 * 1024);
        for _ in 0..1024 {
            writeln!(
                file,
                "INSERT INTO lengths VALUES (length($txt${payload}$txt$));"
            )
            .unwrap();
        }
        file.flush().unwrap();
        assert!(path.metadata().unwrap().len() > 50 * 1024 * 1024);
        db.replay(path).await;
        assert_eq!(
            db.query("SELECT count(*), sum(n) FROM lengths").await,
            [vec![
                Some("1024".into()),
                Some((payload.len() * 1024).to_string())
            ]]
        );
    });
}
