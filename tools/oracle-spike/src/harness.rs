use std::{env, time::Duration};

use anyhow::{Context, Result, ensure};
use oracledb::{Config, Connection, ToDbValue};

pub struct Harness {
    pub host: String,
    pub port: u16,
    pub service: String,
    pub table: String,
    pub child: String,
    pub view: String,
    pub sequence: String,
    pub function: String,
    pub procedure: String,
    pub trigger: String,
    pub chinese: String,
    password: String,
}

impl Harness {
    pub fn from_env() -> Result<Self> {
        let prefix = format!("ND_SP_{}", std::process::id());
        Ok(Self {
            host: env::var("NAVIDUCK_ORACLE_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
            port: env::var("NAVIDUCK_ORACLE_PORT")
                .unwrap_or_else(|_| "15240".into())
                .parse()?,
            service: env::var("NAVIDUCK_ORACLE_SERVICE").unwrap_or_else(|_| "FREEPDB1".into()),
            password: env::var("NAVIDUCK_ORACLE_PASSWORD")
                .context("Set NAVIDUCK_ORACLE_PASSWORD for the disposable test database")?,
            table: format!("{prefix}_T"),
            child: format!("{prefix}_C"),
            view: format!("{prefix}_V"),
            sequence: format!("{prefix}_S"),
            function: format!("{prefix}_F"),
            procedure: format!("{prefix}_P"),
            trigger: format!("{prefix}_TR"),
            chinese: format!("中文_{}", std::process::id()),
        })
    }

    pub fn connect_string(&self) -> String {
        format!("{}:{}/{}", self.host, self.port, self.service)
    }

    pub fn config(&self, user: &str, connect_string: &str) -> Result<Config> {
        Ok(Config::default()
            .set_credentials(user, &self.password)
            .set_transport_connect_timeout(Some(Duration::from_secs(5)))
            .set_connect_string(connect_string)?)
    }

    pub fn connect(&self) -> Result<Connection> {
        self.connect_as("NAVIDUCK_SPIKE")
    }

    pub fn connect_as(&self, user: &str) -> Result<Connection> {
        let conn = oracledb::connect(self.config(user, &self.connect_string())?)?;
        conn.set_call_timeout(Some(Duration::from_secs(15)))?;
        Ok(conn)
    }

    pub fn prepare(&self) -> Result<()> {
        let conn = self.connect()?;
        ensure!(
            string(&conn, "SELECT USER FROM DUAL", &[])? == "NAVIDUCK_SPIKE",
            "The probe requires the dedicated NAVIDUCK_SPIKE user"
        );
        for sql in [
            format!(
                "CREATE TABLE {} (id NUMBER PRIMARY KEY, txt VARCHAR2(1000 CHAR), \
                num NUMBER(38), dt DATE, ts TIMESTAMP(9), tz TIMESTAMP(9) WITH TIME ZONE, \
                raw_value RAW(2000), c CLOB, nc NCLOB, b BLOB, short_value VARCHAR2(4 CHAR))",
                self.table
            ),
            format!(
                "CREATE TABLE {} (id NUMBER PRIMARY KEY, parent_id NUMBER \
                REFERENCES {}(id))",
                self.child, self.table
            ),
            format!(
                "CREATE VIEW {} AS SELECT id, txt FROM {}",
                self.view, self.table
            ),
            format!(
                "CREATE SEQUENCE {} START WITH 1 INCREMENT BY 1",
                self.sequence
            ),
            format!(
                "CREATE FUNCTION {}(n NUMBER) RETURN NUMBER IS \
                BEGIN RETURN n + 1; END;",
                self.function
            ),
            format!("CREATE PROCEDURE {} IS BEGIN NULL; END;", self.procedure),
            format!(
                "CREATE TRIGGER {} BEFORE INSERT ON {} FOR EACH ROW \
                BEGIN IF :NEW.id IS NULL THEN :NEW.id := {}.NEXTVAL; END IF; END;",
                self.trigger, self.child, self.sequence
            ),
            format!(
                "CREATE TABLE \"{}\" (\"编号\" NUMBER PRIMARY KEY, \"内容\" VARCHAR2(1000 CHAR))",
                self.chinese
            ),
            format!("COMMENT ON TABLE {} IS '中文表注释'", self.table),
            format!("COMMENT ON COLUMN {}.txt IS '中文字段注释'", self.table),
        ] {
            conn.execute(&sql, &[]).with_context(|| sql)?;
        }
        Ok(())
    }

    pub fn cleanup(&self) -> Result<()> {
        let conn = self.connect()?;
        // A closed timed-out session may still be unwinding its bounded server call.
        conn.execute("ALTER SESSION SET DDL_LOCK_TIMEOUT=10", &[])?;
        let mut failures = Vec::new();
        for (kind, name, suffix) in [
            ("VIEW", &self.view, ""),
            ("FUNCTION", &self.function, ""),
            ("PROCEDURE", &self.procedure, ""),
            ("SEQUENCE", &self.sequence, ""),
            ("TABLE", &self.child, " CASCADE CONSTRAINTS PURGE"),
            ("TABLE", &self.table, " CASCADE CONSTRAINTS PURGE"),
            ("TABLE", &self.chinese, " CASCADE CONSTRAINTS PURGE"),
        ] {
            let sql = format!("DROP {kind} \"{name}\"{suffix}");
            if let Err(error) = conn.execute(&sql, &[])
                && !matches!(error.db_error_code(), Some(942 | 4043 | 2289))
            {
                failures.push(format!("{sql}: {error}"));
            }
        }
        ensure!(
            failures.is_empty(),
            "Cleanup failed: {}",
            failures.join("; ")
        );
        Ok(())
    }
}

pub fn string(conn: &Connection, sql: &str, params: &[&dyn ToDbValue]) -> Result<String> {
    Ok(conn.query_row(sql, params)?.get(0)?)
}

pub fn number(conn: &Connection, sql: &str, params: &[&dyn ToDbValue]) -> Result<i64> {
    Ok(conn.query_row(sql, params)?.get(0)?)
}
