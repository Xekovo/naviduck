//! SQLite driver (rusqlite, bundled). rusqlite is blocking, so calls run in `spawn_blocking`.

use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use futures::future::BoxFuture;
use rusqlite::types::ValueRef;
use rusqlite::{OpenFlags, params};
use tokio::sync::watch;

use naviduck_db::driver::{
    CancelHandle, Column, ColumnOrigin, DbError, DbResult, Driver, DriverInfo, Relational,
    ResultSet, Session, export_column_from_sql_type,
};
use naviduck_db::log::{Tag, logged};
use naviduck_db::params::ConnectParams;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{ExportQueryPage, ExportValue};

use naviduck_sql::Dialect as _;

use super::SqliteDialect;
use crate::metadata;
use rust_i18n::t;

pub struct SqliteDriver {
    info: DriverInfo,
}

impl Default for SqliteDriver {
    fn default() -> Self {
        Self {
            info: DriverInfo {
                default_port: naviduck_model::connection::driver_defaults("sqlite").port,
                icon: "icons/db/sqlite.svg".into(),
                file_based: true,
                ..DriverInfo::relational("sqlite", "SQLite", Arc::new(SqliteDialect))
            },
        }
    }
}

fn err(e: rusqlite::Error) -> DbError {
    match &e {
        rusqlite::Error::SqliteFailure(code, msg) => DbError::coded(
            code.extended_code,
            msg.clone().unwrap_or_else(|| code.to_string()),
        ),
        _ => DbError::msg(e.to_string()),
    }
}

type Shared = Arc<Mutex<rusqlite::Connection>>;

async fn blocking<T: Send + 'static>(
    conn: &Shared,
    workers: &watch::Sender<bool>,
    f: impl FnOnce(&mut rusqlite::Connection) -> DbResult<T> + Send + 'static,
) -> DbResult<T> {
    let conn = conn.clone();
    // Register before spawning. Dropping this async wait must not detach an untracked worker.
    let registration = workers.subscribe();
    tokio::task::spawn_blocking(move || {
        let result = {
            let mut guard = conn.lock().unwrap_or_else(|p| p.into_inner());
            let retired = *registration.borrow();
            if retired {
                Err(
                    DbError::msg(t!("database.sqlite_queued_session_closed").to_string())
                        .with_session_loss(false),
                )
            } else {
                f(&mut guard)
            }
        };
        drop(conn);
        drop(registration);
        result
    })
    .await
    .map_err(|e| DbError::msg(e.to_string()))?
}

fn worker_scope() -> watch::Sender<bool> {
    watch::channel(false).0
}

impl Driver for SqliteDriver {
    fn info(&self) -> &DriverInfo {
        &self.info
    }

    fn connect(&self, params: ConnectParams) -> BoxFuture<'static, DbResult<Box<dyn Session>>> {
        let tag = Tag::new(&params.name, &self.info.name);
        async move {
            let file = params.file.clone().ok_or_else(|| {
                DbError::coded(
                    "naviduck.no_database_file",
                    "No database file was selected.",
                )
            })?;
            let session = tokio::task::spawn_blocking(move || -> DbResult<SqliteSession> {
                if !params.create_new && !file.exists() {
                    return Err(DbError::coded(
                        "naviduck.database_missing",
                        file.display().to_string(),
                    ));
                }
                let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI;
                if params.create_new {
                    flags |= OpenFlags::SQLITE_OPEN_CREATE;
                }
                let conn = rusqlite::Connection::open_with_flags(&file, flags).map_err(err)?;
                for (name, path) in &params.attached {
                    conn.execute(
                        "ATTACH DATABASE ?1 AS ?2",
                        params![path.to_string_lossy(), name],
                    )
                    .map_err(err)?;
                }
                if !params.initial_queries.trim().is_empty() {
                    conn.execute_batch(&params.initial_queries).map_err(err)?;
                }
                let version: String = conn
                    .query_row("SELECT sqlite_version()", [], |r| r.get(0))
                    .map_err(err)?;
                let interrupt = Arc::new(conn.get_interrupt_handle());
                Ok(SqliteSession {
                    conn: Arc::new(Mutex::new(conn)),
                    interrupt,
                    version,
                    tag,
                    workers: worker_scope(),
                })
            })
            .await
            .map_err(|e| DbError::msg(e.to_string()))??;
            Ok(Box::new(session) as Box<dyn Session>)
        }
        .boxed()
    }
}

pub struct SqliteSession {
    conn: Shared,
    interrupt: Arc<rusqlite::InterruptHandle>,
    version: String,
    tag: Tag,
    workers: watch::Sender<bool>,
}

impl Session for SqliteSession {
    fn server_version(&self) -> &str {
        &self.version
    }

    fn ping(&mut self) -> BoxFuture<'_, DbResult<()>> {
        async move {
            blocking(&self.conn, &self.workers, |c| {
                c.execute_batch("SELECT 1").map_err(err)
            })
            .await
        }
        .boxed()
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let handle = self.interrupt.clone();
        Some(Arc::new(move || {
            handle.interrupt();
            async { Ok(()) }.boxed()
        }))
    }

    fn session_id(&self) -> Option<u64> {
        None
    }

    fn close(self: Box<Self>) -> BoxFuture<'static, DbResult<()>> {
        self.workers.send_replace(true);
        async move {
            // A canceled execute future can leave a queued/running spawn_blocking task. Wait
            // for its actual completion before the operation retirement fence is released.
            self.workers.closed().await;
            drop(self.conn);
            Ok(())
        }
        .boxed()
    }

    fn relational(&mut self) -> Option<&mut dyn Relational> {
        Some(self)
    }
}

impl Relational for SqliteSession {
    fn dialect(&self) -> std::sync::Arc<dyn naviduck_sql::Dialect> {
        // The dialect is stateless: one shared Arc, not one per call.
        static DIALECT: std::sync::OnceLock<std::sync::Arc<dyn naviduck_sql::Dialect>> =
            std::sync::OnceLock::new();
        DIALECT
            .get_or_init(|| std::sync::Arc::new(SqliteDialect))
            .clone()
    }

    fn execute<'a>(&'a mut self, sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
        let owned = sql.to_string();
        let conn = self.conn.clone();
        let tag = self.tag.clone();
        let workers = self.workers.clone();
        async move {
            logged(
                &tag,
                sql,
                blocking(&conn, &workers, move |c| execute_all(c, &owned)),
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
        let conn = self.conn.clone();
        let tag = self.tag.clone();
        let workers = self.workers.clone();
        async move {
            logged(
                &tag,
                sql,
                blocking(&conn, &workers, move |c| read_export_rows(c, &owned)),
            )
            .await
        }
        .boxed()
    }
}

fn read_export_rows(conn: &mut rusqlite::Connection, sql: &str) -> DbResult<ExportQueryPage> {
    let mut stmt = conn.prepare(sql).map_err(err)?;
    let columns = stmt
        .columns()
        .map(|c| export_column_from_sql_type(c.name(), c.decl_type()))
        .collect();
    let n = stmt.column_count();
    let mut rows = stmt.raw_query();
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(err)? {
        let mut cells = Vec::with_capacity(n);
        for i in 0..n {
            cells.push(value_export(row.get_ref_unwrap(i)));
        }
        out.push(cells);
    }
    Ok(ExportQueryPage { columns, rows: out })
}

fn value_export(v: ValueRef<'_>) -> ExportValue {
    match v {
        ValueRef::Null => ExportValue::Null,
        ValueRef::Integer(i) => ExportValue::Int(i),
        ValueRef::Real(f) => ExportValue::Numeric(f.to_string()),
        ValueRef::Text(t) => match std::str::from_utf8(t) {
            Ok(s) => ExportValue::Text(s.to_owned()),
            Err(_) => ExportValue::Bytes(t.to_vec()),
        },
        ValueRef::Blob(b) => ExportValue::Bytes(b.to_vec()),
    }
}

/// Runs a multi-statement script one statement at a time; each returns one result set.
fn execute_all(conn: &mut rusqlite::Connection, sql: &str) -> DbResult<Vec<ResultSet>> {
    let mut sets = Vec::new();
    for piece in naviduck_db::sql::split_statements(sql, SqliteDialect.lex()) {
        let mut stmt = conn.prepare(&piece).map_err(err)?;
        let origins = stmt.columns_with_metadata();
        let columns: Vec<Column> = stmt
            .columns()
            .zip(origins)
            .map(|(c, m)| Column {
                name: c.name().to_string(),
                type_name: c.decl_type().unwrap_or("").to_string(),
                origin: match (m.database_name(), m.table_name(), m.origin_name()) {
                    (Some(schema), Some(table), Some(column)) => Some(ColumnOrigin {
                        schema: schema.to_string(),
                        table: table.to_string(),
                        column: column.to_string(),
                    }),
                    _ => None,
                },
            })
            .collect();
        let mut set = ResultSet {
            columns,
            ..Default::default()
        };
        if set.columns.is_empty() {
            set.affected_rows = Some(stmt.raw_execute().map_err(err)? as u64);
        } else {
            let n = set.columns.len();
            let mut rows = stmt.raw_query();
            while let Some(row) = rows.next().map_err(err)? {
                set.rows
                    .push((0..n).map(|i| value_text(row.get_ref_unwrap(i))).collect());
            }
        }
        sets.push(set);
    }
    Ok(sets)
}

fn value_text(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Some(format!("(BLOB) {} bytes", b.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_drains_dropped_execute_and_skips_work_queued_behind_the_connection_lock() {
        naviduck_db::runtime::runtime().block_on(async {
            let connection = rusqlite::Connection::open_in_memory().unwrap();
            connection
                .execute_batch("CREATE TABLE audit (n INTEGER)")
                .unwrap();
            let interrupt = Arc::new(connection.get_interrupt_handle());
            let conn = Arc::new(Mutex::new(connection));
            let mut session = Box::new(SqliteSession {
                conn: conn.clone(),
                interrupt,
                version: "test".into(),
                tag: Tag::new("test", "SQLite"),
                workers: worker_scope(),
            });
            let workers = session.workers.clone();
            let (locked, locked_wait) = tokio::sync::oneshot::channel();
            let (release, release_wait) = std::sync::mpsc::channel();
            let held = conn.clone();
            let holder = std::thread::spawn(move || {
                let guard = held.lock().unwrap();
                locked.send(()).unwrap();
                release_wait.recv().unwrap();
                drop(guard);
            });
            locked_wait.await.unwrap();
            let cancel = session.cancel_handle().unwrap();
            let mut execute = session.execute("INSERT INTO audit VALUES (1)");
            assert!(futures::poll!(&mut execute).is_pending());
            assert_eq!(workers.receiver_count(), 1);
            drop(execute);
            // SQLite's interrupt does not stop a statement that has not started. close must
            // therefore revoke queued work and keep waiting for the actual worker to exit.
            cancel().await.unwrap();
            let mut close = session.close();
            assert!(futures::poll!(&mut close).is_pending());
            assert_eq!(workers.receiver_count(), 1);
            release.send(()).unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(5), close)
                .await
                .expect("close must complete after the queued worker exits")
                .unwrap();
            holder.join().unwrap();
            assert_eq!(workers.receiver_count(), 0);
            let rows: i64 = conn
                .lock()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM audit", [], |r| r.get(0))
                .unwrap();
            assert_eq!(rows, 0, "retired queued SQL must never start");
        });
    }

    #[test]
    fn read_export_batch_preserves_blob_bytes_and_scalars() {
        naviduck_db::runtime::runtime().block_on(async {
            let connection = rusqlite::Connection::open_in_memory().unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, score REAL, raw BLOB);
                     INSERT INTO t VALUES (1, 'hello', 3.5, X'00FFDEAD');
                     INSERT INTO t VALUES (2, NULL, NULL, X'');",
                )
                .unwrap();
            let interrupt = Arc::new(connection.get_interrupt_handle());
            let mut session = SqliteSession {
                conn: Arc::new(Mutex::new(connection)),
                interrupt,
                version: "test".into(),
                tag: Tag::new("test", "SQLite"),
                workers: worker_scope(),
            };
            let scope = Scope::new("c", "main", None);
            let rows = session
                .read_export_batch(&scope, "t", "\"id\"", 10, 0)
                .await
                .unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(
                rows[0],
                vec![
                    ExportValue::Int(1),
                    ExportValue::Text("hello".into()),
                    ExportValue::Numeric("3.5".into()),
                    ExportValue::Bytes(vec![0x00, 0xFF, 0xDE, 0xAD]),
                ]
            );
            assert_eq!(
                rows[1],
                vec![
                    ExportValue::Int(2),
                    ExportValue::Null,
                    ExportValue::Null,
                    ExportValue::Bytes(vec![]),
                ]
            );

            let page = session
                .read_export_query("SELECT id, name, raw FROM t WHERE id = 1 ORDER BY id")
                .await
                .unwrap();
            assert_eq!(page.columns.len(), 3);
            assert_eq!(page.columns[0].name, "id");
            assert_eq!(page.columns[0].sql_type.as_deref(), Some("INTEGER"));
            assert_eq!(
                page.columns[0].kind,
                naviduck_model::transfer::ExportColumnKind::Integer
            );
            assert_eq!(page.columns[2].name, "raw");
            assert_eq!(
                page.columns[2].kind,
                naviduck_model::transfer::ExportColumnKind::Binary
            );
            assert_eq!(
                page.rows,
                vec![vec![
                    ExportValue::Int(1),
                    ExportValue::Text("hello".into()),
                    ExportValue::Bytes(vec![0x00, 0xFF, 0xDE, 0xAD]),
                ]]
            );
        });
    }
}
