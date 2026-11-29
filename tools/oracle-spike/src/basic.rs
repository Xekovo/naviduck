use std::time::Duration;

use anyhow::{Context, Result, ensure};
use oracledb::{Config, Connection, Cursor, ErrorKind};

use crate::harness::{Harness, number, string};

pub fn connection(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    conn.ping()?;
    let version = conn.version()?.to_string();
    let banner = string(
        &conn,
        "SELECT banner_full FROM v$version WHERE banner LIKE 'Oracle%'",
        &[],
    )?;
    let charset = string(
        &conn,
        "SELECT value FROM nls_database_parameters \
        WHERE parameter = 'NLS_CHARACTERSET'",
        &[],
    )?;
    let national_charset = string(
        &conn,
        "SELECT value FROM nls_database_parameters \
        WHERE parameter = 'NLS_NCHAR_CHARACTERSET'",
        &[],
    )?;
    let wrong = h
        .config("NAVIDUCK_SPIKE", &h.connect_string())?
        .set_password("deliberately-incorrect-password");
    let error = oracledb::connect(wrong).expect_err("Incorrect password must fail");
    ensure!(
        error.db_error_code() == Some(1017),
        "Unexpected authentication error: {error}"
    );
    let invalid = h.config(
        "NAVIDUCK_SPIKE",
        &format!("{}:{}/ND_NONEXISTENT_SERVICE", h.host, h.port),
    )?;
    let error = oracledb::connect(invalid).expect_err("Unknown service must fail");
    ensure!(
        matches!(error.kind(), ErrorKind::InvalidServiceName(..)),
        "{error}"
    );
    ensure!(conn.session_id()? > 0 && conn.serial_num()? > 0);
    Ok(format!(
        "server={version} ({banner}), service={}, SID={}, serial={}, charset={charset}/{national_charset}; \
        bad password=ORA-01017; missing service={error}",
        conn.service_name()?,
        conn.session_id()?,
        conn.serial_num()?
    ))
}

pub fn connection_forms(h: &Harness) -> Result<String> {
    let descriptor = format!(
        "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST={})(PORT={}))\
        (CONNECT_DATA=(SERVICE_NAME={})))",
        h.host, h.port, h.service
    );
    let conn = oracledb::connect(h.config("NAVIDUCK_SPIKE", &descriptor)?)?;
    conn.ping()?;
    // The checked-in alias deliberately targets the default local fixture.
    ensure!(
        h.host == "127.0.0.1" && h.port == 15240 && h.service == "FREEPDB1",
        "Update the TNS fixture before using a non-default endpoint"
    );
    let config = Config::default()
        .set_config_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tns"))
        .set_transport_connect_timeout(Some(Duration::from_secs(5)))
        .set_connect_string("NAVIDUCK_SPIKE")?;
    // Reuse the credentials without exposing the password or formatting Config in output.
    let config = h.config("NAVIDUCK_SPIKE", &config.get_connect_descriptor())?;
    oracledb::connect(config)?.ping()?;
    let sid = format!(
        "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST={})(PORT={}))\
        (CONNECT_DATA=(SID=FREE)))",
        h.host, h.port
    );
    let root = oracledb::connect(h.config("SYSTEM", &sid)?)?;
    ensure!(
        string(
            &root,
            "SELECT SYS_CONTEXT('USERENV','CON_NAME') FROM DUAL",
            &[]
        )? == "CDB$ROOT"
    );
    let sys = h
        .config("SYS", &h.connect_string())?
        .set_auth_mode(oracledb::AUTH_MODE_SYSDBA);
    let admin = oracledb::connect(sys)?;
    ensure!(string(&admin, "SELECT USER FROM DUAL", &[])? == "SYS");
    Ok(
        "service descriptor, tnsnames.ora alias, SYSTEM SID=FREE and SYSDBA authentication passed"
            .into(),
    )
}

pub fn catalog(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    let owner = "NAVIDUCK_SPIKE";
    for (name, sql, parameter) in [
        (
            "ALL_USERS",
            "SELECT COUNT(*) FROM all_users WHERE username=:1",
            owner,
        ),
        (
            "ALL_OBJECTS",
            "SELECT COUNT(*) FROM all_objects WHERE owner=USER AND object_name=:1",
            h.table.as_str(),
        ),
        (
            "ALL_TABLES",
            "SELECT COUNT(*) FROM all_tables WHERE owner=USER AND table_name=:1",
            h.table.as_str(),
        ),
        (
            "ALL_TAB_COLUMNS",
            "SELECT COUNT(*) FROM all_tab_columns WHERE owner=USER AND table_name=:1",
            h.table.as_str(),
        ),
        (
            "ALL_CONSTRAINTS",
            "SELECT COUNT(*) FROM all_constraints WHERE owner=USER AND table_name=:1 AND constraint_type='R'",
            h.child.as_str(),
        ),
        (
            "ALL_CONS_COLUMNS",
            "SELECT COUNT(*) FROM all_cons_columns WHERE owner=USER AND table_name=:1",
            h.child.as_str(),
        ),
        (
            "ALL_INDEXES",
            "SELECT COUNT(*) FROM all_indexes WHERE owner=USER AND table_name=:1",
            h.table.as_str(),
        ),
        (
            "ALL_IND_COLUMNS",
            "SELECT COUNT(*) FROM all_ind_columns WHERE index_owner=USER AND table_name=:1",
            h.table.as_str(),
        ),
        (
            "ALL_TRIGGERS",
            "SELECT COUNT(*) FROM all_triggers WHERE owner=USER AND trigger_name=:1",
            h.trigger.as_str(),
        ),
        (
            "ALL_VIEWS",
            "SELECT COUNT(*) FROM all_views WHERE owner=USER AND view_name=:1",
            h.view.as_str(),
        ),
        (
            "ALL_PROCEDURES",
            "SELECT COUNT(*) FROM all_procedures WHERE owner=USER AND object_name=:1",
            h.procedure.as_str(),
        ),
        (
            "ALL_SEQUENCES",
            "SELECT COUNT(*) FROM all_sequences WHERE sequence_owner=USER AND sequence_name=:1",
            h.sequence.as_str(),
        ),
        (
            "ALL_SOURCE",
            "SELECT COUNT(*) FROM all_source WHERE owner=USER AND name=:1",
            h.function.as_str(),
        ),
    ] {
        ensure!(
            number(&conn, sql, &[&parameter]).with_context(|| name)? > 0,
            "Empty {name}"
        );
    }
    ensure!(
        string(
            &conn,
            "SELECT comments FROM all_tab_comments WHERE owner=USER AND table_name=:1",
            &[&h.table]
        )? == "中文表注释"
    );
    ensure!(
        string(
            &conn,
            "SELECT comments FROM all_col_comments WHERE owner=USER AND table_name=:1 AND column_name='TXT'",
            &[&h.table]
        )? == "中文字段注释"
    );
    // Allow a separate budget for metadata extraction, which was slow in both runs.
    conn.set_call_timeout(Some(Duration::from_secs(60)))?;
    let ddl = string(
        &conn,
        "SELECT DBMS_METADATA.GET_DDL('TABLE', :1, USER) FROM DUAL",
        &[&h.table],
    )
    .context("DBMS_METADATA.GET_DDL (60s metadata allowance)")?;
    ensure!(
        ddl.contains(&h.table) && ddl.contains("PRIMARY KEY") && ddl.contains("NCLOB"),
        "Incomplete DDL: {ddl}"
    );
    let foreign_key = conn.query_row("SELECT c.column_name, r.table_name, rc.column_name \
        FROM all_constraints fk JOIN all_cons_columns c ON c.owner=fk.owner AND c.constraint_name=fk.constraint_name \
        JOIN all_constraints r ON r.owner=fk.r_owner AND r.constraint_name=fk.r_constraint_name \
        JOIN all_cons_columns rc ON rc.owner=r.owner AND rc.constraint_name=r.constraint_name AND rc.position=c.position \
        WHERE fk.owner=USER AND fk.table_name=:1 AND fk.constraint_type='R'", &[&h.child])?;
    ensure!(foreign_key.get::<String>(0)? == "PARENT_ID");
    ensure!(foreign_key.get::<String>(1)? == h.table);
    ensure!(foreign_key.get::<String>(2)? == "ID");
    let column = conn.query_row(
        "SELECT data_type, char_length, char_used, nullable FROM all_tab_columns \
        WHERE owner=USER AND table_name=:1 AND column_name='TXT'",
        &[&h.table],
    )?;
    ensure!(column.get::<String>(0)? == "VARCHAR2");
    ensure!(column.get::<i64>(1)? == 1000);
    ensure!(column.get::<String>(2)? == "C" && column.get::<String>(3)? == "Y");
    ensure!(
        number(
            &conn,
            "SELECT COUNT(*) FROM all_constraints WHERE owner=USER AND table_name=:1 AND constraint_type='P'",
            &[&h.table]
        )? == 1
    );
    let source: Vec<String> = conn
        .query(
            "SELECT text FROM all_source WHERE owner=USER AND name=:1 ORDER BY line",
            &[&h.function],
        )?
        .map(|r| Ok(r?.get::<String>(0)?))
        .collect::<Result<_>>()?;
    ensure!(source.join("").contains("RETURN n + 1"));
    ensure!(number(&conn, &format!("SELECT {}(41) FROM DUAL", h.function), &[])? == 42);
    conn.execute(&format!("BEGIN {}; END;", h.procedure), &[])?;
    Ok(format!(
        "13 catalog views, column semantics, PK/FK, comments and executable source passed; DBMS_METADATA CLOB={} bytes",
        ddl.len()
    ))
}

pub fn explain_context(h: &Harness) -> Result<String> {
    let conn = h.connect()?;
    conn.execute(
        &format!(
            "EXPLAIN PLAN SET STATEMENT_ID='{}' FOR SELECT * FROM {} WHERE id=1",
            h.table, h.table
        ),
        &[],
    )?;
    let mut lines = Vec::new();
    for row in conn.query(
        "SELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY('PLAN_TABLE', :1, 'BASIC'))",
        &[&h.table],
    )? {
        lines.push(row?.get::<Option<String>>(0)?.unwrap_or_default());
    }
    let plan = lines.join("\n");
    ensure!(
        plan.contains("SELECT STATEMENT") && plan.contains("INDEX UNIQUE SCAN"),
        "{plan}"
    );
    conn.execute("ALTER SESSION SET CURRENT_SCHEMA = SYSTEM", &[])?;
    ensure!(
        string(
            &conn,
            "SELECT SYS_CONTEXT('USERENV','CURRENT_SCHEMA') FROM DUAL",
            &[]
        )? == "SYSTEM"
    );
    conn.execute("ALTER SESSION SET CURRENT_SCHEMA = NAVIDUCK_SPIKE", &[])?;
    ensure!(
        string(
            &conn,
            "SELECT SYS_CONTEXT('USERENV','CURRENT_SCHEMA') FROM DUAL",
            &[]
        )? == "NAVIDUCK_SPIKE"
    );
    Ok(format!(
        "EXPLAIN PLAN + DBMS_XPLAN: {} lines; schema switched and restored",
        lines.len()
    ))
}

pub fn blocking_worker(h: &Harness) -> Result<String> {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Connection>();
    send_sync::<Cursor>();
    let conn = h.connect()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let value = runtime.block_on(async {
        tokio::task::spawn_blocking(move || -> Result<i64> {
            number(&conn, "SELECT 42 FROM DUAL", &[])
        })
        .await?
    })?;
    ensure!(value == 42);
    Ok("Connection/Cursor are Send + Sync; connection moved to tokio::spawn_blocking and executed successfully".into())
}

pub fn tls_configuration(_h: &Harness) -> Result<String> {
    // Parse and compile-check configuration only; no TLS listener is configured here.
    let config = Config::default()
        .set_wallet_location("/tmp/naviduck-oracle-example-wallet")
        .set_wallet_password("example-only")
        .set_connect_string(
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=oracle.example)(PORT=1522))\
            (CONNECT_DATA=(SERVICE_NAME=example))\
            (SECURITY=(SSL_SERVER_DN_MATCH=ON)(SSL_SERVER_CERT_DN=CN=oracle.example)))",
        )?;
    let descriptor = config.get_connect_descriptor().to_ascii_uppercase();
    ensure!(descriptor.contains("(PROTOCOL=TCPS)"));
    ensure!(descriptor.contains("(SSL_SERVER_DN_MATCH=ON)"));
    ensure!(descriptor.contains("(SSL_SERVER_CERT_DN=CN=ORACLE.EXAMPLE)"));
    ensure!(config.wallet_location() == Some("/tmp/naviduck-oracle-example-wallet"));
    Ok("CONFIGURATION ONLY: TCPS, DN options and PEM wallet API compile/parse; TLS/SSH handshake not tested. Published transport uses ADDRESS HOST for socket and TLS name; no public independent SSH target-name override found".into())
}
