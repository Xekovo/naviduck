use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{FutureExt as _, future::BoxFuture};
use naviduck_db::driver::export_column_from_sql_type;
use naviduck_db::log::{Tag, logged};
use naviduck_db::params::ConnectParams;
use naviduck_db::{
    CancelHandle, Column, DbError, DbResult, Driver, DriverInfo, Relational, ResultSet, Session,
};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{ExportQueryPage, ExportValue};
use naviduck_sql::Lex;
use oracledb::{
    Config, Connection, ErrorKind, OracleIntervalDS, OracleIntervalYM, OracleTimestamp,
};
use rust_i18n::t;
use tokio::sync::watch;

use crate::{OracleDialect, metadata};

pub struct OracleDriver {
    info: DriverInfo,
}

impl Default for OracleDriver {
    fn default() -> Self {
        Self {
            info: DriverInfo {
                default_port: Some(1521),
                icon: "icons/db/oracle.svg".into(),
                supports_network: true,
                service_name: true,
                ..DriverInfo::relational("oracle", "Oracle", Arc::new(OracleDialect))
            },
        }
    }
}

fn err(error: oracledb::Error) -> DbError {
    let lost = session_lost(error.kind(), error.db_error_code());
    let mut result = match error.db_error_code() {
        Some(code) => DbError::coded(format!("ORA-{code:05}"), error.to_string()),
        None => DbError::msg(error.to_string()),
    };
    result.disconnected = lost;
    result
}

fn session_lost(kind: &ErrorKind, code: Option<usize>) -> bool {
    matches!(
        kind,
        ErrorKind::DeadConnection
            | ErrorKind::NotConnected
            | ErrorKind::StreamOperation
            | ErrorKind::UnableToRecover
            | ErrorKind::LockPoisoned
    ) || matches!(
        code,
        Some(28 | 1012 | 3113 | 3114 | 3135 | 12537 | 12547 | 12570 | 12571)
    )
}

struct Client {
    conn: Connection,
    call_timeout: Option<Duration>,
}
type Shared = Arc<Mutex<Client>>;

async fn blocking<T: Send + 'static>(
    client: &Shared,
    workers: &watch::Sender<bool>,
    f: impl FnOnce(&mut Client) -> DbResult<T> + Send + 'static,
) -> DbResult<T> {
    let client = client.clone();
    // Register before spawning so a dropped async waiter cannot detach an untracked call.
    let registration = workers.subscribe();
    tokio::task::spawn_blocking(move || {
        let result = {
            let mut guard = client.lock().unwrap_or_else(|p| p.into_inner());
            if *registration.borrow() {
                Err(
                    DbError::msg(t!("database.oracle_session_closed").to_string())
                        .with_session_loss(false),
                )
            } else {
                f(&mut guard)
            }
        };
        drop(client);
        drop(registration);
        result
    })
    .await
    .map_err(|e| DbError::msg(e.to_string()).with_session_loss(true))?
}

fn config(params: &ConnectParams) -> DbResult<Config> {
    if params.ssl.is_some() || params.ssh.is_some() || params.tls_host.is_some() {
        return Err(DbError::msg(
            t!("database.oracle_transport_unsupported").to_string(),
        ));
    }
    let service = params
        .database
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| DbError::msg(t!("database.oracle_service_required").to_string()))?;
    let valid_host = !params.host.is_empty()
        && params
            .host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c));
    let valid_service = service
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._$#-".contains(c));
    if !valid_host || !valid_service {
        return Err(DbError::msg(
            t!("database.oracle_address_invalid").to_string(),
        ));
    }
    Config::default()
        .set_credentials(&params.user, params.password.as_deref().unwrap_or_default())
        .set_transport_connect_timeout(Some(params.timeout()))
        .set_connect_string(&format!("{}:{}/{service}", params.host, params.port))
        .map_err(err)
}

fn establish(params: &ConnectParams) -> DbResult<(Shared, String, u64)> {
    let conn = oracledb::connect(config(params)?).map_err(err)?;
    conn.set_call_timeout(params.read_timeout).map_err(err)?;
    for sql in [
        "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD\"T\"HH24:MI:SS'",
        "ALTER SESSION SET NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD\"T\"HH24:MI:SS.FF9'",
        "ALTER SESSION SET NLS_TIMESTAMP_TZ_FORMAT = 'YYYY-MM-DD\"T\"HH24:MI:SS.FF9TZH:TZM'",
        "ALTER SESSION SET NLS_NUMERIC_CHARACTERS = '.,'",
        "ALTER SESSION SET TIME_ZONE = '+00:00'",
    ] {
        conn.execute(sql, &[]).map_err(err)?;
    }
    let version = conn.version().map_err(err)?.to_string();
    let id = conn.session_id().map_err(err)? as u64;
    let mut client = Client {
        conn,
        call_timeout: params.read_timeout,
    };
    execute(&mut client, &params.initial_queries)?;
    Ok((Arc::new(Mutex::new(client)), version, id))
}

impl Driver for OracleDriver {
    fn info(&self) -> &DriverInfo {
        &self.info
    }
    fn connect(&self, params: ConnectParams) -> BoxFuture<'static, DbResult<Box<dyn Session>>> {
        let mut tag = Tag::new(&params.name, &self.info.name);
        async move {
            let (client, version, id) = tokio::task::spawn_blocking(move || establish(&params))
                .await
                .map_err(|e| DbError::msg(e.to_string()))??;
            tag.session = id;
            Ok(Box::new(OracleSession {
                client,
                version,
                id,
                tag,
                workers: watch::channel(false).0,
            }) as Box<dyn Session>)
        }
        .boxed()
    }
}

struct OracleSession {
    client: Shared,
    version: String,
    id: u64,
    tag: Tag,
    workers: watch::Sender<bool>,
}

impl Session for OracleSession {
    fn server_version(&self) -> &str {
        &self.version
    }
    fn session_id(&self) -> Option<u64> {
        Some(self.id)
    }
    fn cancel_handle(&self) -> Option<CancelHandle> {
        None
    }
    fn relational(&mut self) -> Option<&mut dyn Relational> {
        Some(self)
    }
    fn ping(&mut self) -> BoxFuture<'_, DbResult<()>> {
        blocking(&self.client, &self.workers, |c| c.conn.ping().map_err(err)).boxed()
    }
    fn close(self: Box<Self>) -> BoxFuture<'static, DbResult<()>> {
        self.workers.send_replace(true);
        async move {
            self.workers.closed().await;
            tokio::task::spawn_blocking(move || {
                self.client
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .conn
                    .close()
                    .map_err(err)
            })
            .await
            .map_err(|e| DbError::msg(e.to_string()))?
        }
        .boxed()
    }
}

impl Relational for OracleSession {
    fn dialect(&self) -> Arc<dyn naviduck_sql::Dialect> {
        Arc::new(OracleDialect)
    }
    fn execute<'a>(&'a mut self, sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
        let owned = sql.to_string();
        async move {
            logged(
                &self.tag,
                sql,
                blocking(&self.client, &self.workers, move |c| execute(c, &owned)),
            )
            .await
        }
        .boxed()
    }
    naviduck_db::relational_catalog!(metadata);

    fn read_export_batch<'a>(
        &'a mut self,
        scope: &'a Scope,
        table: &'a str,
        order_by: &'a str,
        limit: u64,
        offset: u64,
    ) -> BoxFuture<'a, DbResult<Vec<Vec<ExportValue>>>> {
        let sql =
            self.dialect()
                .select_page(scope, table, "", order_by, Some(limit), offset, false);
        async move {
            let page = self.read_export_query(&sql).await?;
            Ok(page.rows)
        }
        .boxed()
    }

    fn read_export_query<'a>(
        &'a mut self,
        sql: &'a str,
    ) -> BoxFuture<'a, DbResult<ExportQueryPage>> {
        let owned = sql.to_string();
        async move {
            logged(
                &self.tag,
                sql,
                blocking(&self.client, &self.workers, move |c| {
                    read_export_rows(&c.conn, &owned)
                }),
            )
            .await
        }
        .boxed()
    }
}

fn read_export_rows(conn: &Connection, sql: &str) -> DbResult<ExportQueryPage> {
    let stmt = conn.statement(sql).map_err(err)?.build().map_err(err)?;
    let mut cursor = stmt.query(&[]).map_err(err)?;
    let columns = cursor
        .columns()
        .iter()
        .map(|c| export_column_from_sql_type(c.name(), Some(&c.data_type())))
        .collect();
    let mut rows = Vec::new();
    for row in &mut cursor {
        let row = row.map_err(err)?;
        let mut cells = Vec::with_capacity(row.columns().len());
        for i in 0..row.columns().len() {
            cells.push(value_export(&row, i)?);
        }
        rows.push(cells);
    }
    Ok(ExportQueryPage { columns, rows })
}

fn value_export(row: &oracledb::Row, i: usize) -> DbResult<ExportValue> {
    let ty = row.columns()[i].db_type().name();
    match ty {
        "DB_TYPE_RAW" | "DB_TYPE_LONG_RAW" | "DB_TYPE_BLOB" => row
            .get::<Option<Vec<u8>>>(i)
            .map(|v| v.map_or(ExportValue::Null, ExportValue::Bytes))
            .map_err(err),
        "DB_TYPE_BINARY_FLOAT" => row
            .get::<Option<f32>>(i)
            .map(|v| v.map_or(ExportValue::Null, |x| ExportValue::Numeric(x.to_string())))
            .map_err(err),
        "DB_TYPE_BINARY_DOUBLE" => row
            .get::<Option<f64>>(i)
            .map(|v| v.map_or(ExportValue::Null, |x| ExportValue::Numeric(x.to_string())))
            .map_err(err),
        "DB_TYPE_BOOLEAN" => row
            .get::<Option<bool>>(i)
            .map(|v| v.map_or(ExportValue::Null, ExportValue::Bool))
            .map_err(err),
        "DB_TYPE_NUMBER" | "DB_TYPE_BINARY_INTEGER" => row
            .get::<Option<String>>(i)
            .map(|v| match v {
                None => ExportValue::Null,
                Some(s) => match s.parse::<i64>() {
                    Ok(n) => ExportValue::Int(n),
                    Err(_) => ExportValue::Numeric(s),
                },
            })
            .map_err(err),
        _ => value_text(row, i).map(|v| v.map_or(ExportValue::Null, ExportValue::Text)),
    }
}

fn execute(client: &mut Client, sql: &str) -> DbResult<Vec<ResultSet>> {
    let mut sets = Vec::new();
    for sql in naviduck_db::sql::split_statements(sql, Lex::ORACLE) {
        // This exact prefix belongs to our generated catalog query. Cold metadata package
        // initialization needs a larger budget than ordinary user-configured calls.
        let metadata_timeout = sql.starts_with("SELECT DBMS_METADATA.GET_DDL(")
            && client
                .call_timeout
                .is_some_and(|t| t < Duration::from_secs(60));
        if metadata_timeout {
            client
                .conn
                .set_call_timeout(Some(Duration::from_secs(60)))
                .map_err(err)?;
        }
        let result = execute_one(&client.conn, &sql);
        if metadata_timeout {
            let restored = client
                .conn
                .set_call_timeout(client.call_timeout)
                .map_err(err);
            if result.is_ok() {
                restored?;
            }
        }
        sets.push(result.map_err(|mut e| {
            if e.disconnected {
                e.outcome_unknown = true;
            }
            e
        })?);
    }
    Ok(sets)
}

fn execute_one(conn: &Connection, sql: &str) -> DbResult<ResultSet> {
    // Build classifies SQL locally. Parsing DDL just to classify it would execute it twice.
    let mut stmt = conn.statement(sql).map_err(err)?.build().map_err(err)?;
    if stmt.is_query() {
        let mut cursor = stmt.query(&[]).map_err(err)?;
        let columns = cursor
            .columns()
            .iter()
            .map(|c| Column {
                name: c.name().to_string(),
                type_name: c.data_type(),
                origin: None,
            })
            .collect();
        let mut rows = Vec::new();
        for row in &mut cursor {
            let row = row.map_err(err)?;
            rows.push(
                (0..row.columns().len())
                    .map(|i| value_text(&row, i))
                    .collect::<DbResult<_>>()?,
            );
        }
        Ok(ResultSet {
            columns,
            rows,
            ..ResultSet::default()
        })
    } else {
        let result = stmt.execute(&[]).map_err(err)?;
        Ok(ResultSet {
            affected_rows: Some(result.rows_affected()),
            ..ResultSet::default()
        })
    }
}

fn value_text(row: &oracledb::Row, i: usize) -> DbResult<Option<String>> {
    let ty = row.columns()[i].db_type().name();
    macro_rules! text {
        ($t:ty) => {
            row.get::<Option<$t>>(i)
                .map(|v| v.map(|v| v.to_string()))
                .map_err(err)
        };
    }
    match ty {
        "DB_TYPE_RAW" | "DB_TYPE_LONG_RAW" | "DB_TYPE_BLOB" => row
            .get::<Option<Vec<u8>>>(i)
            .map(|v| v.map(|v| format!("0x{}", hex::encode(v))))
            .map_err(err),
        "DB_TYPE_DATE" | "DB_TYPE_TIMESTAMP" | "DB_TYPE_TIMESTAMP_TZ" | "DB_TYPE_TIMESTAMP_LTZ" => {
            text!(OracleTimestamp)
        }
        "DB_TYPE_BINARY_FLOAT" => text!(f32),
        "DB_TYPE_BINARY_DOUBLE" => text!(f64),
        "DB_TYPE_BOOLEAN" => text!(bool),
        "DB_TYPE_INTERVAL_DS" => text!(OracleIntervalDS),
        "DB_TYPE_INTERVAL_YM" => text!(OracleIntervalYM),
        "DB_TYPE_NUMBER"
        | "DB_TYPE_BINARY_INTEGER"
        | "DB_TYPE_VARCHAR"
        | "DB_TYPE_NVARCHAR"
        | "DB_TYPE_CHAR"
        | "DB_TYPE_NCHAR"
        | "DB_TYPE_LONG"
        | "DB_TYPE_LONG_NVARCHAR"
        | "DB_TYPE_CLOB"
        | "DB_TYPE_NCLOB"
        | "DB_TYPE_ROWID"
        | "DB_TYPE_UROWID" => row.get::<Option<String>>(i).map_err(err),
        _ => Err(DbError::msg(
            t!("database.oracle_type_unsupported", type_name = ty).to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_fatal_transport_or_server_errors_retire_the_session() {
        assert!(session_lost(&ErrorKind::UnableToRecover, None));
        assert!(session_lost(&ErrorKind::StreamOperation, None));
        assert!(session_lost(&ErrorKind::DeadConnection, Some(3113)));
        assert!(!session_lost(&ErrorKind::CallTimeoutExceeded, None));
        assert!(!session_lost(&ErrorKind::UnexpectedResult, Some(942)));
        assert!(!session_lost(&ErrorKind::UnexpectedResult, Some(1017)));
    }
    #[test]
    fn unsupported_transports_and_missing_service_fail_before_connecting() {
        assert!(config(&ConnectParams::default()).is_err());
        assert!(
            config(&ConnectParams {
                host: "localhost".into(),
                port: 1521,
                database: Some("FREEPDB1".into()),
                ..ConnectParams::default()
            })
            .is_ok()
        );
        assert!(
            config(&ConnectParams {
                ssl: Some(Default::default()),
                ..ConnectParams::default()
            })
            .is_err()
        );
        assert!(
            config(&ConnectParams {
                host: "tcp://host".into(),
                database: Some("S?wallet=x".into()),
                ..ConnectParams::default()
            })
            .is_err()
        );
    }
}
