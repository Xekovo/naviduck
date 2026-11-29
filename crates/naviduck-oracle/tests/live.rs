//! Run explicitly against tools/oracle-spike/compose.yml:
//! NAVIDUCK_ORACLE_PASSWORD=... cargo test -p naviduck-oracle --test live -- --ignored

use std::time::Duration;

use futures::FutureExt as _;
use naviduck_db::{
    ConnectParams, Driver, Relational, Session,
    commit::{self, Commit},
    runtime,
};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_oracle::OracleDriver;
use naviduck_sql::dialect::{ChangeSet, RowKey, RowUpdate, Written};

fn params() -> ConnectParams {
    ConnectParams {
        host: "127.0.0.1".into(),
        port: std::env::var("NAVIDUCK_ORACLE_PORT")
            .unwrap_or_else(|_| "15240".into())
            .parse()
            .unwrap(),
        user: "NAVIDUCK_SPIKE".into(),
        password: Some(std::env::var("NAVIDUCK_ORACLE_PASSWORD").expect("set fixture password")),
        database: Some("FREEPDB1".into()),
        connect_timeout: Some(Duration::from_secs(5)),
        ..ConnectParams::default()
    }
}

async fn session() -> Box<dyn Session> {
    OracleDriver::default().connect(params()).await.unwrap()
}

async fn scalar(r: &mut dyn Relational, sql: &str) -> String {
    r.execute(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))[0]
        .rows[0][0]
        .clone()
        .unwrap()
}

async fn cleanup(prefix: &str) {
    let mut s = session().await;
    let r = s.relational().unwrap();
    for (kind, suffix, tail) in [
        ("VIEW", "V", ""),
        ("FUNCTION", "F", ""),
        ("PROCEDURE", "P", ""),
        ("SEQUENCE", "S", ""),
        ("TABLE", "C", " CASCADE CONSTRAINTS PURGE"),
        ("TABLE", "T", " CASCADE CONSTRAINTS PURGE"),
    ] {
        if let Err(e) = r
            .execute(&format!("DROP {kind} {prefix}_{suffix}{tail}"))
            .await
        {
            assert!(
                matches!(
                    e.code.as_deref(),
                    Some("ORA-00942" | "ORA-04043" | "ORA-02289")
                ),
                "cleanup: {e}"
            );
        }
    }
    s.close().await.unwrap();
}

#[test]
#[ignore = "requires the disposable Oracle fixture and NAVIDUCK_ORACLE_PASSWORD"]
fn public_driver_catalog_values_and_commit_path() {
    runtime::runtime().block_on(async {
        let prefix = format!("ND_IT_{}", std::process::id());
        let result = std::panic::AssertUnwindSafe(check(&prefix))
            .catch_unwind()
            .await;
        cleanup(&prefix).await;
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    });
}

async fn check(prefix: &str) {
    let driver = OracleDriver::default();
    let mut bad = params();
    bad.password = Some("incorrect-fixture-password".into());
    let error = driver.connect(bad).await.err().unwrap();
    assert_eq!(error.code.as_deref(), Some("ORA-01017"));
    assert!(!error.disconnected);
    let mut s = session().await;
    assert!(
        s.server_version().starts_with("23."),
        "{}",
        s.server_version()
    );
    assert!(s.session_id().unwrap() > 0);
    assert!(s.cancel_handle().is_none());
    s.ping().await.unwrap();
    let r = s.relational().unwrap();
    let scope = Scope::new("oracle-it", "FREEPDB1", Some("NAVIDUCK_SPIKE".into()));
    let table = format!("{prefix}_T");
    for sql in [
        format!(
            "CREATE TABLE {table} (ID NUMBER PRIMARY KEY, TXT VARCHAR2(100 CHAR), N NUMBER(38), D DATE, TS TIMESTAMP(9), TZ TIMESTAMP(9) WITH TIME ZONE, B BLOB, C CLOB, NC NCLOB, R RAW(20))"
        ),
        format!(
            "CREATE TABLE {prefix}_C (ID NUMBER PRIMARY KEY, PID NUMBER REFERENCES {table}(ID))"
        ),
        format!("CREATE INDEX {prefix}_I ON {table}(TXT)"),
        format!("CREATE VIEW {prefix}_V AS SELECT ID, TXT FROM {table}"),
        format!("CREATE SEQUENCE {prefix}_S START WITH 1"),
        format!("CREATE FUNCTION {prefix}_F RETURN NUMBER IS BEGIN RETURN 3; END;\n/"),
        format!("CREATE PROCEDURE {prefix}_P IS BEGIN NULL; END;\n/"),
        format!(
            "CREATE TRIGGER {prefix}_TR BEFORE INSERT ON {prefix}_C FOR EACH ROW BEGIN NULL; END;\n/"
        ),
        format!("COMMENT ON TABLE {table} IS '中文表注释'"),
        format!("COMMENT ON COLUMN {table}.TXT IS '中文字段注释'"),
    ] {
        r.execute(&sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    assert!(
        r.list_databases()
            .await
            .unwrap()
            .iter()
            .any(|s| s.eq_ignore_ascii_case("FREEPDB1"))
    );
    assert!(
        r.list_schemas()
            .await
            .unwrap()
            .contains(&"NAVIDUCK_SPIKE".into())
    );
    for (kind, suffix) in [
        (ObjectKind::Table, "T"),
        (ObjectKind::View, "V"),
        (ObjectKind::Function, "F"),
        (ObjectKind::Function, "P"),
        (ObjectKind::Sequence, "S"),
        (ObjectKind::Index, "I"),
        (ObjectKind::Trigger, "TR"),
    ] {
        let name = format!("{prefix}_{suffix}");
        assert!(
            r.list_objects(&scope, kind)
                .await
                .unwrap()
                .iter()
                .any(|o| o.name == name)
        );
        assert!(
            r.object_ddl(&scope, kind, &name)
                .await
                .unwrap()
                .contains(&name)
        );
    }
    let obj = r
        .list_objects(&scope, ObjectKind::Table)
        .await
        .unwrap()
        .into_iter()
        .find(|o| o.name == table)
        .unwrap();
    assert_eq!(obj.comment.as_deref(), Some("中文表注释"));
    let cols = r.table_columns(&scope, &table).await.unwrap();
    assert!(cols[0].primary_key && !cols[0].nullable);
    assert_eq!(cols[1].type_name, "VARCHAR2(100 CHAR)");
    assert_eq!(cols[1].comment.as_deref(), Some("中文字段注释"));
    assert!(
        r.table_children(&scope, &table)
            .await
            .unwrap()
            .indexes
            .contains(&format!("{prefix}_I"))
    );
    let child = format!("{prefix}_C");
    assert_eq!(
        r.table_children(&scope, &child).await.unwrap().triggers,
        [format!("{prefix}_TR")]
    );
    assert_eq!(
        r.foreign_keys(&scope, &child).await.unwrap()[0].table,
        table
    );
    let outline = r.outline(&scope, false).await.unwrap();
    assert!(
        outline
            .tables
            .iter()
            .any(|t| t.name == table && t.columns.len() == 10)
    );
    assert!(outline.functions.contains(&format!("{prefix}_F")));

    let number = "12345678901234567890123456789012345678";
    r.execute(&format!("INSERT INTO {table}(ID,TXT,N,D,TS,TZ,R) VALUES(1,q'[中文 ' ; / 🦆]',{number},TO_DATE('2026-11-28 12:34:56','YYYY-MM-DD HH24:MI:SS'),TIMESTAMP '2026-11-28 12:34:56.123456789',TO_TIMESTAMP_TZ('2026-11-28 12:34:56.123456789 +08:00','YYYY-MM-DD HH24:MI:SS.FF9 TZH:TZM'),HEXTORAW('00ff'))")).await.unwrap();
    r.execute("COMMIT").await.unwrap();
    let set = r
        .execute(&format!("SELECT TXT,N,D,TS,TZ,R FROM {table} WHERE ID=1"))
        .await
        .unwrap()
        .remove(0);
    let row = &set.rows[0];
    assert_eq!(row[0].as_deref(), Some("中文 ' ; / 🦆"));
    assert_eq!(row[1].as_deref(), Some(number));
    assert_eq!(row[2].as_deref(), Some("2026-11-28T12:34:56"));
    assert_eq!(row[3].as_deref(), Some("2026-11-28T12:34:56.123456789"));
    assert_eq!(row[4].as_deref(), Some("2026-11-28T04:34:56.123456789Z"));
    assert_eq!(row[5].as_deref(), Some("0x00ff"));
    assert!(set.columns.iter().all(|c| c.origin.is_none()));
    let d = r.dialect();
    let writes = [
        ("TXT", "text 0x00ff", "VARCHAR2"),
        ("D", "2026-11-29 10:11:12", "DATE"),
        ("TS", "2026-11-29T10:11:12.987654321", "TIMESTAMP(9)"),
        (
            "TZ",
            "2026-11-29T10:11:12.123456789Z",
            "TIMESTAMP(9) WITH TIME ZONE",
        ),
        ("R", "0x01abcd", "RAW(20)"),
    ];
    let changes = ChangeSet {
        updates: vec![RowUpdate {
            key: RowKey(vec![("ID".into(), Some("1".into()))]),
            values: writes
                .iter()
                .map(|(n, v, _)| (n.to_string(), Written::text(Some(v.to_string()))))
                .collect(),
        }],
        ..ChangeSet::default()
    };
    let types = writes
        .iter()
        .map(|(n, _, t)| (n.to_string(), t.to_string()))
        .collect::<Vec<_>>();
    commit::apply(
        r,
        Commit::new(
            d.clone(),
            d.render_typed_changes(&scope, &table, &changes, true, &types),
        ),
        false,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        scalar(r, &format!("SELECT TXT FROM {table} WHERE ID=1")).await,
        "text 0x00ff"
    );
    assert_eq!(
        scalar(r, &format!("SELECT D FROM {table} WHERE ID=1")).await,
        "2026-11-29T10:11:12"
    );
    assert_eq!(
        scalar(r, &format!("SELECT R FROM {table} WHERE ID=1")).await,
        "0x01abcd"
    );
    assert_eq!(
        scalar(r, &format!("SELECT TZ FROM {table} WHERE ID=1")).await,
        "2026-11-29T10:11:12.123456789Z"
    );
    let insert = |id| format!("INSERT INTO {table}(ID,TXT) VALUES({id},'batch')");
    assert!(
        commit::apply(
            r,
            Commit::new(d.clone(), vec![insert(2), insert(1)]),
            false,
            false
        )
        .await
        .is_err()
    );
    assert_eq!(
        scalar(r, &format!("SELECT COUNT(*) FROM {table} WHERE ID=2")).await,
        "0"
    );
    r.execute(d.begin_transaction()).await.unwrap();
    r.execute(&insert(3)).await.unwrap();
    assert!(
        commit::apply(
            r,
            Commit::new(d.clone(), vec![insert(4), insert(1)]),
            true,
            false
        )
        .await
        .is_err()
    );
    assert_eq!(
        scalar(r, &format!("SELECT COUNT(*) FROM {table} WHERE ID=4")).await,
        "0"
    );
    commit::apply(r, Commit::new(d.clone(), vec![insert(5)]), true, false)
        .await
        .unwrap();
    r.execute("ROLLBACK").await.unwrap();
    assert_eq!(
        scalar(r, &format!("SELECT COUNT(*) FROM {table}")).await,
        "1"
    );
    commit::apply(
        r,
        Commit::new(d.clone(), vec![insert(2), insert(3)]),
        false,
        true,
    )
    .await
    .unwrap();
    let page = d.select_page(&scope, &table, "ID > 0", "ID", Some(1), 1, false);
    assert_eq!(
        r.execute(&page).await.unwrap()[0].rows[0][0].as_deref(),
        Some("2")
    );
    assert_eq!(scalar(r, &d.count(&scope, &table, "ID > 0")).await, "3");
    r.execute(&d.set_search_path_sql("NAVIDUCK_SPIKE").unwrap())
        .await
        .unwrap();
    let context = r.execute(d.session_context_sql().unwrap()).await.unwrap();
    assert_eq!(context[0].rows[0][1].as_deref(), Some("NAVIDUCK_SPIKE"));
    r.execute("BEGIN NULL; END;\n/\nSELECT nq'!a; 'b' /!' FROM DUAL;")
        .await
        .unwrap();
    let e = r
        .execute("SELECT * FROM ND_TABLE_DOES_NOT_EXIST")
        .await
        .unwrap_err();
    assert_eq!(e.code.as_deref(), Some("ORA-00942"));
    assert!(!e.disconnected);
    s.close().await.unwrap();

    // Parameter binding is fixture setup only; the production path must read the full LOBs.
    let p = params();
    let mut conn = oracledb::connect(
        oracledb::Config::default()
            .set_credentials(&p.user, p.password.as_deref().unwrap())
            .set_connect_string(&format!("{}:{}/FREEPDB1", p.host, p.port))
            .unwrap(),
    )
    .unwrap();
    let text = "中文繁體🦆𠮷 'LOB'\n".repeat(16_000);
    let bytes: Vec<u8> = (0..200_000).map(|i| (i % 256) as u8).collect();
    conn.execute(
        &format!("UPDATE {table} SET C=:1,NC=:2,B=:3 WHERE ID=1"),
        &[&text, &text, &bytes],
    )
    .unwrap();
    conn.commit().unwrap();
    let mut reader = session().await;
    let sets = reader
        .relational()
        .unwrap()
        .execute(&format!("SELECT C,NC,B FROM {table} WHERE ID=1"))
        .await
        .unwrap();
    assert_eq!(sets[0].rows[0][0].as_deref(), Some(text.as_str()));
    assert_eq!(sets[0].rows[0][1].as_deref(), Some(text.as_str()));
    assert_eq!(
        sets[0].rows[0][2].as_deref(),
        Some(format!("0x{}", hex::encode(bytes)).as_str())
    );
    reader.close().await.unwrap();
    let mut retiring = session().await;
    let wait = tokio::time::timeout(
        Duration::from_millis(100),
        retiring
            .relational()
            .unwrap()
            .execute("BEGIN DBMS_SESSION.SLEEP(0.8); END;\n/"),
    )
    .await;
    assert!(
        wait.is_err(),
        "the async wait must expire before the blocking call"
    );
    let closing = std::time::Instant::now();
    retiring.close().await.unwrap();
    assert!(
        closing.elapsed() >= Duration::from_millis(400),
        "close must wait for the registered protocol worker"
    );
    let mut timed = params();
    timed.read_timeout = Some(Duration::from_millis(200));
    let mut timed = driver.connect(timed).await.unwrap();
    let e = timed
        .relational()
        .unwrap()
        .execute("BEGIN DBMS_SESSION.SLEEP(1); END;\n/")
        .await
        .unwrap_err();
    assert!(e.disconnected && e.outcome_unknown, "{e:?}");
    let _ = timed.close().await;
    conn.close().unwrap();
}
