//! Streaming SQL file execution engine (`F-QRY-015`).
//! Decodes and splits the script incrementally via [`naviduck_sql::splitter::ScriptSplitter`]
//! and executes on a dedicated session without duplicating cancellation or recovery logic.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use futures::FutureExt as _;
use naviduck_db::session_exec::{self as sessions, SharedSession};
use naviduck_db::{CancelHandle, DbError, Relational, sql::session_setup};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::span::{self, SpanKind};
use naviduck_sql::splitter::{ScriptSplitter, ScriptStatement};

use crate::encoding::{StreamingDecoder, TextEncoding};

/// Configuration for running a `.sql` file against one relational session.
#[derive(Clone, Debug)]
pub struct RunSqlConfig {
    pub path: PathBuf,
    pub encoding: TextEncoding,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub batch_size: usize,
    pub continue_on_error: bool,
    pub multi_query: bool,
    pub autocommit_off: bool,
}

impl Default for RunSqlConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            encoding: TextEncoding::Auto,
            database: None,
            schema: None,
            batch_size: 50,
            continue_on_error: false,
            multi_query: false,
            autocommit_off: false,
        }
    }
}

/// Incremental progress & log events streamed to UI or CLI callers.
#[derive(Clone, Debug)]
pub enum RunSqlEvent {
    Progress {
        bytes_read: u64,
        total_bytes: u64,
        statements_executed: u64,
        error_count: u64,
    },
    StatementError {
        index: u64,
        snippet: String,
        code: Option<String>,
        message: String,
    },
    LogLine(String),
}

/// Final outcome of [`execute_sql_file`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunSqlReport {
    pub statements_executed: u64,
    pub error_count: u64,
    pub bytes_read: u64,
    pub total_bytes: u64,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub outcome_unknown: bool,
    pub session_lost: bool,
    /// True if `autocommit_off` opened a transaction that was neither committed nor rolled back
    /// (for example because execution stopped early or hit errors and the user must decide).
    pub pending_transaction: bool,
    pub fatal_error: Option<String>,
}

/// Runs a `.sql` file on a dedicated [`SharedSession`] using `naviduck-db` runtime.
pub async fn execute_sql_file<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    config: RunSqlConfig,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    mut on_event: F,
) -> RunSqlReport
where
    F: FnMut(RunSqlEvent) + Send + 'static,
{
    let total_bytes = std::fs::metadata(&config.path).map_or(0, |m| m.len());
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<StreamItem, String>>(64);

    let reader_path = config.path.clone();
    let reader_encoding = config.encoding;
    let reader_lex = dialect.lex();
    let reader_cancel = cancel.clone();
    let reader_handle = std::thread::spawn(move || {
        stream_script_file(reader_path, reader_encoding, reader_lex, reader_cancel, tx);
    });

    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
    }

    let report = sessions::run_on(session, move |rel| {
        async move {
            let r = execute_stream_on_relational(
                rel,
                dialect.as_ref(),
                &config,
                total_bytes,
                &cancel,
                &mut rx,
                &mut on_event,
            )
            .await;
            Ok(r)
        }
        .boxed()
    })
    .await;

    let _ = reader_handle.join();

    match report {
        Ok(Ok(report)) => report,
        Ok(Err(err)) => RunSqlReport {
            fatal_error: Some(err.to_string()),
            session_lost: err.is_session_lost(),
            outcome_unknown: err.is_outcome_unknown(),
            total_bytes,
            ..Default::default()
        },
        Err(join_err) => RunSqlReport {
            fatal_error: Some(format!("script execution task failed: {join_err}")),
            total_bytes,
            ..Default::default()
        },
    }
}

/// Runs COMMIT or ROLLBACK on the dedicated script session when `pending_transaction` is true.
pub async fn finish_pending_transaction(
    session: SharedSession,
    commit: bool,
) -> Result<(), DbError> {
    let sql = if commit { "COMMIT" } else { "ROLLBACK" };
    let res = sessions::run_on(session, move |rel| {
        async move {
            rel.execute(sql).await?;
            Ok(())
        }
        .boxed()
    })
    .await;
    match res {
        Ok(r) => r,
        Err(e) => Err(DbError::msg(format!("transaction task failed: {e}"))),
    }
}

enum StreamItem {
    Statement {
        stmt: ScriptStatement,
        bytes_read: u64,
    },
    End {
        bytes_read: u64,
    },
}

fn stream_script_file(
    path: PathBuf,
    encoding: TextEncoding,
    lex: naviduck_sql::Lex,
    cancel: Arc<AtomicBool>,
    tx: tokio::sync::mpsc::Sender<Result<StreamItem, String>>,
) {
    let mut file = match File::open(&path) {
        Ok(f) => f,
        Err(err) => {
            let _ = tx.blocking_send(Err(err.to_string()));
            return;
        }
    };
    let mut decoder = StreamingDecoder::new(encoding);
    let mut splitter = ScriptSplitter::new(lex);
    let mut buf = vec![0u8; 64 * 1024];
    let mut bytes_read = 0u64;

    loop {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) => {
                let _ = tx.blocking_send(Err(err.to_string()));
                return;
            }
        };
        bytes_read += n as u64;
        let mut stmts = Vec::new();
        if let Err(err) = decoder.push_bytes(&buf[..n], false, |text| {
            stmts.extend(splitter.push_chunk(text));
            Ok(())
        }) {
            let _ = tx.blocking_send(Err(err.to_string()));
            return;
        }
        for stmt in stmts {
            if tx
                .blocking_send(Ok(StreamItem::Statement { stmt, bytes_read }))
                .is_err()
            {
                return;
            }
        }
    }

    let mut stmts = Vec::new();
    if let Err(err) = decoder.push_bytes(&[], true, |text| {
        stmts.extend(splitter.push_chunk(text));
        Ok(())
    }) {
        let _ = tx.blocking_send(Err(err.to_string()));
        return;
    }
    stmts.extend(splitter.finish());
    for stmt in stmts {
        if tx
            .blocking_send(Ok(StreamItem::Statement { stmt, bytes_read }))
            .is_err()
        {
            return;
        }
    }
    let _ = tx.blocking_send(Ok(StreamItem::End { bytes_read }));
}

async fn execute_stream_on_relational(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    config: &RunSqlConfig,
    total_bytes: u64,
    cancel: &AtomicBool,
    rx: &mut tokio::sync::mpsc::Receiver<Result<StreamItem, String>>,
    on_event: &mut (dyn FnMut(RunSqlEvent) + Send),
) -> RunSqlReport {
    let started = Instant::now();
    let lex = dialect.lex();
    let features = dialect.features();
    let mut report = RunSqlReport {
        total_bytes,
        ..Default::default()
    };
    let mut in_tx = false;

    if let Some(schema) = config.schema.as_deref().filter(|s| !s.is_empty())
        && let Some(sql) = dialect.set_search_path_sql(schema)
        && let Err(err) = rel.execute(&sql).await
    {
        report.error_count = 1;
        report.session_lost = err.is_session_lost();
        report.outcome_unknown = err.is_outcome_unknown();
        report.fatal_error = Some(err.to_string());
        report.elapsed_ms = started.elapsed().as_millis() as u64;
        return report;
    }

    if config.autocommit_off {
        let begin_sql = dialect.script_autocommit_off_sql();
        if let Err(err) = rel.execute(begin_sql).await {
            report.error_count = 1;
            report.session_lost = err.is_session_lost();
            report.outcome_unknown = err.is_outcome_unknown();
            report.fatal_error = Some(err.to_string());
            report.elapsed_ms = started.elapsed().as_millis() as u64;
            return report;
        }
        in_tx = true;
    }

    let allow_batch =
        config.multi_query && !config.continue_on_error && features.supports_multi_statement_batch;
    let batch_limit = config.batch_size.max(1);
    let mut batch: Vec<String> = Vec::new();
    let mut eof_reached = false;

    while !eof_reached {
        if cancel.load(Ordering::Acquire) {
            report.cancelled = true;
            break;
        }
        let Some(item) = rx.recv().await else {
            break;
        };
        if cancel.load(Ordering::Acquire) {
            report.cancelled = true;
            break;
        }
        let stmt = match item {
            Ok(StreamItem::Statement { stmt, bytes_read }) => {
                report.bytes_read = bytes_read;
                stmt
            }
            Ok(StreamItem::End { bytes_read }) => {
                report.bytes_read = bytes_read;
                eof_reached = true;
                break;
            }
            Err(err) => {
                report.fatal_error = Some(err);
                report.error_count += 1;
                break;
            }
        };

        let tx_ctrl = is_tx_control(&stmt.text, lex);
        let setup_stmt = session_setup(&stmt.text).is_some();

        if allow_batch && !stmt.custom_delimiter && !tx_ctrl && !setup_stmt {
            batch.push(stmt.text);
            if batch.len() >= batch_limit
                && !run_batch(rel, &mut batch, &mut report, total_bytes, on_event).await
            {
                break;
            }
            continue;
        }

        if !batch.is_empty()
            && !run_batch(rel, &mut batch, &mut report, total_bytes, on_event).await
        {
            break;
        }

        let use_savepoint =
            in_tx && config.continue_on_error && features.errors_abort_transaction && !tx_ctrl;
        if use_savepoint
            && let Err(err) = rel.execute("SAVEPOINT naviduck_run_sql_sp").await
            && (err.is_session_lost() || err.is_outcome_unknown())
        {
            report.session_lost = err.is_session_lost();
            report.outcome_unknown = err.is_outcome_unknown();
            report.fatal_error = Some(err.to_string());
            report.error_count += 1;
            break;
        }

        let exec_res = rel.execute(&stmt.text).await;
        match exec_res {
            Ok(_) => {
                report.statements_executed += 1;
                if use_savepoint {
                    let _ = rel.execute("RELEASE SAVEPOINT naviduck_run_sql_sp").await;
                }
                if report.statements_executed.is_multiple_of(25) {
                    on_event(RunSqlEvent::Progress {
                        bytes_read: report.bytes_read,
                        total_bytes,
                        statements_executed: report.statements_executed,
                        error_count: report.error_count,
                    });
                }
            }
            Err(err) => {
                report.error_count += 1;
                let snippet = summarize_sql(&stmt.text);
                let code = err.code.clone();
                let message = err.message.clone();
                let lost = err.is_session_lost();
                let unknown = err.is_outcome_unknown();
                on_event(RunSqlEvent::StatementError {
                    index: report.statements_executed + 1,
                    snippet,
                    code,
                    message: message.clone(),
                });

                if lost || unknown {
                    report.session_lost = lost;
                    report.outcome_unknown = unknown;
                    report.fatal_error = Some(message);
                    break;
                }
                if cancel.load(Ordering::Acquire) {
                    report.cancelled = true;
                    break;
                }
                if use_savepoint {
                    if let Err(rb_err) = rel
                        .execute("ROLLBACK TO SAVEPOINT naviduck_run_sql_sp")
                        .await
                    {
                        if rb_err.is_session_lost() || rb_err.is_outcome_unknown() {
                            report.session_lost = rb_err.is_session_lost();
                            report.outcome_unknown = rb_err.is_outcome_unknown();
                            report.fatal_error = Some(rb_err.to_string());
                            break;
                        }
                    } else {
                        let _ = rel.execute("RELEASE SAVEPOINT naviduck_run_sql_sp").await;
                    }
                }
                if !config.continue_on_error {
                    report.fatal_error = Some(message);
                    break;
                }
            }
        }
    }

    if !batch.is_empty() && !report.cancelled && report.fatal_error.is_none() {
        let _ = run_batch(rel, &mut batch, &mut report, total_bytes, on_event).await;
    }

    if in_tx && !report.session_lost && !report.outcome_unknown {
        let clean = eof_reached
            && !report.cancelled
            && report.fatal_error.is_none()
            && report.error_count == 0;
        if clean {
            if let Err(err) = rel.execute("COMMIT").await {
                report.error_count += 1;
                report.session_lost = err.is_session_lost();
                report.outcome_unknown = err.is_outcome_unknown();
                report.fatal_error = Some(err.to_string());
            }
        } else {
            report.pending_transaction = true;
        }
    }

    on_event(RunSqlEvent::Progress {
        bytes_read: report.bytes_read,
        total_bytes,
        statements_executed: report.statements_executed,
        error_count: report.error_count,
    });
    report.elapsed_ms = started.elapsed().as_millis() as u64;
    report
}

async fn run_batch(
    rel: &mut dyn Relational,
    batch: &mut Vec<String>,
    report: &mut RunSqlReport,
    total_bytes: u64,
    on_event: &mut (dyn FnMut(RunSqlEvent) + Send),
) -> bool {
    let count = batch.len() as u64;
    let joined = batch.join(";\n");
    let first_snippet = summarize_sql(batch.first().map(String::as_str).unwrap_or(""));
    batch.clear();
    match rel.execute(&joined).await {
        Ok(_) => {
            report.statements_executed += count;
            on_event(RunSqlEvent::Progress {
                bytes_read: report.bytes_read,
                total_bytes,
                statements_executed: report.statements_executed,
                error_count: report.error_count,
            });
            true
        }
        Err(err) => {
            report.error_count += 1;
            report.session_lost = err.is_session_lost();
            report.outcome_unknown = err.is_outcome_unknown();
            let message = err.message.clone();
            report.fatal_error = Some(message.clone());
            on_event(RunSqlEvent::StatementError {
                index: report.statements_executed + 1,
                snippet: first_snippet,
                code: err.code.clone(),
                message,
            });
            false
        }
    }
}

fn is_tx_control(sql: &str, lex: naviduck_sql::Lex) -> bool {
    let words: Vec<String> = span::spans(sql, lex)
        .into_iter()
        .filter(|s| s.kind == SpanKind::Word)
        .take(2)
        .map(|s| s.text(sql).to_ascii_uppercase())
        .collect();
    match words.first().map(String::as_str) {
        Some("BEGIN" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "END") => true,
        Some("START") => words.get(1).is_some_and(|w| w == "TRANSACTION"),
        Some("SET") => words.get(1).is_some_and(|w| w == "TRANSACTION"),
        Some("RELEASE") => words.get(1).is_some_and(|w| w == "SAVEPOINT"),
        _ => false,
    }
}

fn summarize_sql(sql: &str) -> String {
    let flat: String = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= 96 {
        flat
    } else {
        let mut s: String = flat.chars().take(93).collect();
        s.push_str("...");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_db::{ConnectParams, DbResult, Driver, ResultSet, Secrets};
    use naviduck_model::connection::Connection;
    use naviduck_sqlite::SqliteDriver;
    use std::path::Path;
    use std::sync::atomic::AtomicU64;

    fn temp_path(name: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join("naviduck-runner-tests");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!("{name}-{}", SEQ.fetch_add(1, Ordering::Relaxed)))
    }

    async fn open_sqlite_session(db_path: &Path) -> (SharedSession, Arc<dyn Dialect>) {
        if !db_path.exists() {
            std::fs::File::create(db_path).unwrap();
        }
        let mut conn = Connection::new("sqlite");
        conn.name = "test".into();
        conn.general.file = Some(db_path.to_string_lossy().into());
        conn.general.database = Some("main".into());
        let driver = SqliteDriver::default();
        let dialect = driver.info().dialect.clone().unwrap();
        let params = ConnectParams::from_connection(&conn, Secrets::default(), driver.info());
        let session = driver.connect(params).await.unwrap();
        (Arc::new(tokio::sync::Mutex::new(Some(session))), dialect)
    }

    #[test]
    fn sqlite_run_sql_file_executes_continue_on_error_and_autocommit() {
        let db_path = temp_path("test.db");
        let sql_path = temp_path("script.sql");
        std::fs::write(
            &sql_path,
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);\n\
             INSERT INTO items VALUES (1, 'a');\n\
             INSERT INTO missing_table VALUES (99);\n\
             INSERT INTO items VALUES (2, 'b');\n",
        )
        .unwrap();

        let (session, dialect) =
            naviduck_db::runtime::runtime().block_on(open_sqlite_session(&db_path));

        // First run with continue_on_error = true and autocommit_off = false
        let config = RunSqlConfig {
            path: sql_path.clone(),
            continue_on_error: true,
            ..Default::default()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_slot = Arc::new(Mutex::new(None));
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_cb = events.clone();

        let report = naviduck_db::runtime::runtime().block_on(execute_sql_file(
            session.clone(),
            dialect,
            config,
            cancel,
            cancel_slot,
            move |ev| {
                events_cb.lock().unwrap().push(ev);
            },
        ));
        assert_eq!(report.statements_executed, 3);
        assert_eq!(report.error_count, 1);
        assert!(!report.pending_transaction);

        // Verify both rows 1 and 2 exist
        let rows: Vec<ResultSet> = naviduck_db::runtime::runtime().block_on(async {
            sessions::run_on(session, |rel| {
                rel.execute("SELECT id, name FROM items ORDER BY id")
            })
            .await
            .unwrap()
            .unwrap()
        });
        assert_eq!(rows[0].rows.len(), 2);

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&sql_path);
    }

    #[test]
    fn sqlite_autocommit_off_prompts_and_rolls_back_on_error() {
        let db_path = temp_path("tx_test.db");
        let sql_path = temp_path("tx_script.sql");
        let (session, dialect) =
            naviduck_db::runtime::runtime().block_on(open_sqlite_session(&db_path));

        naviduck_db::runtime::runtime().block_on(async {
            sessions::run_on(session.clone(), |rel| {
                rel.execute("CREATE TABLE items (id INTEGER PRIMARY KEY)")
            })
            .await
            .unwrap()
            .unwrap();
        });

        std::fs::write(
            &sql_path,
            "INSERT INTO items VALUES (10);\nINSERT INTO missing_table VALUES (20);\n",
        )
        .unwrap();

        let config = RunSqlConfig {
            path: sql_path.clone(),
            autocommit_off: true,
            continue_on_error: false,
            ..Default::default()
        };
        let report = naviduck_db::runtime::runtime().block_on(execute_sql_file(
            session.clone(),
            dialect,
            config,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        ));
        assert_eq!(report.statements_executed, 1);
        assert_eq!(report.error_count, 1);
        assert!(report.pending_transaction);

        naviduck_db::runtime::runtime()
            .block_on(finish_pending_transaction(session.clone(), false))
            .unwrap();

        let rows: Vec<ResultSet> = naviduck_db::runtime::runtime().block_on(async {
            sessions::run_on(session, |rel| rel.execute("SELECT id FROM items"))
                .await
                .unwrap()
                .unwrap()
        });
        assert!(rows[0].rows.is_empty(), "rolled back rows must not persist");

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&sql_path);
    }

    #[test]
    fn outcome_unknown_stops_immediately_without_replay() {
        struct ScriptedRel {
            dialect: Arc<dyn Dialect>,
            calls: Arc<Mutex<Vec<String>>>,
        }
        impl naviduck_db::Relational for ScriptedRel {
            fn dialect(&self) -> Arc<dyn Dialect> {
                self.dialect.clone()
            }
            fn execute<'a>(
                &'a mut self,
                sql: &'a str,
            ) -> futures::future::BoxFuture<'a, DbResult<Vec<ResultSet>>> {
                self.calls.lock().unwrap().push(sql.to_string());
                async move {
                    if sql.contains("stmt2") {
                        Err(DbError::msg("lost TCP connection").with_session_loss(true))
                    } else {
                        Ok(vec![])
                    }
                }
                .boxed()
            }
            naviduck_db::unsupported_catalog!();
        }
        struct FakeSession(ScriptedRel);
        impl naviduck_db::Session for FakeSession {
            fn server_version(&self) -> &str {
                "17"
            }
            fn ping(&mut self) -> futures::future::BoxFuture<'_, DbResult<()>> {
                async { Ok(()) }.boxed()
            }
            fn cancel_handle(&self) -> Option<CancelHandle> {
                None
            }
            fn session_id(&self) -> Option<u64> {
                None
            }
            fn close(self: Box<Self>) -> futures::future::BoxFuture<'static, DbResult<()>> {
                async { Ok(()) }.boxed()
            }
            fn relational(&mut self) -> Option<&mut dyn Relational> {
                Some(&mut self.0)
            }
        }

        let sql_path = temp_path("unknown.sql");
        std::fs::write(&sql_path, "SELECT 'stmt1'; SELECT 'stmt2'; SELECT 'stmt3';").unwrap();

        let dialect: Arc<dyn Dialect> = Arc::new(naviduck_postgres::PostgresDialect);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let session: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(Box::new(
            FakeSession(ScriptedRel {
                dialect: dialect.clone(),
                calls: calls.clone(),
            }),
        ))));
        let config = RunSqlConfig {
            path: sql_path.clone(),
            continue_on_error: true,
            ..Default::default()
        };
        let report = naviduck_db::runtime::runtime().block_on(execute_sql_file(
            session,
            dialect,
            config,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        ));
        assert!(report.outcome_unknown);
        assert!(report.session_lost);
        assert_eq!(report.statements_executed, 1);
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            ["SELECT 'stmt1'", "SELECT 'stmt2'"]
        );

        let _ = std::fs::remove_file(&sql_path);
    }

    #[test]
    fn postgres_errors_abort_transaction_uses_savepoints_under_continue_on_error() {
        struct SavepointRel {
            dialect: Arc<dyn Dialect>,
            calls: Arc<Mutex<Vec<String>>>,
        }
        impl naviduck_db::Relational for SavepointRel {
            fn dialect(&self) -> Arc<dyn Dialect> {
                self.dialect.clone()
            }
            fn execute<'a>(
                &'a mut self,
                sql: &'a str,
            ) -> futures::future::BoxFuture<'a, DbResult<Vec<ResultSet>>> {
                self.calls.lock().unwrap().push(sql.to_string());
                async move {
                    if sql.contains("bad") {
                        Err(DbError::coded("42P01", "relation bad does not exist"))
                    } else {
                        Ok(vec![])
                    }
                }
                .boxed()
            }
            naviduck_db::unsupported_catalog!();
        }
        struct FakeSession(SavepointRel);
        impl naviduck_db::Session for FakeSession {
            fn server_version(&self) -> &str {
                "17"
            }
            fn ping(&mut self) -> futures::future::BoxFuture<'_, DbResult<()>> {
                async { Ok(()) }.boxed()
            }
            fn cancel_handle(&self) -> Option<CancelHandle> {
                None
            }
            fn session_id(&self) -> Option<u64> {
                None
            }
            fn close(self: Box<Self>) -> futures::future::BoxFuture<'static, DbResult<()>> {
                async { Ok(()) }.boxed()
            }
            fn relational(&mut self) -> Option<&mut dyn Relational> {
                Some(&mut self.0)
            }
        }

        let sql_path = temp_path("savepoint.sql");
        std::fs::write(
            &sql_path,
            "INSERT INTO good VALUES (1); INSERT INTO bad VALUES (2); INSERT INTO good VALUES (3);",
        )
        .unwrap();
        let dialect: Arc<dyn Dialect> = Arc::new(naviduck_postgres::PostgresDialect);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let session: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(Box::new(
            FakeSession(SavepointRel {
                dialect: dialect.clone(),
                calls: calls.clone(),
            }),
        ))));
        let config = RunSqlConfig {
            path: sql_path.clone(),
            continue_on_error: true,
            autocommit_off: true,
            ..Default::default()
        };
        let report = naviduck_db::runtime::runtime().block_on(execute_sql_file(
            session,
            dialect,
            config,
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(None)),
            |_| {},
        ));
        assert_eq!(report.statements_executed, 2);
        assert_eq!(report.error_count, 1);
        assert!(report.pending_transaction);
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded[0], "BEGIN");
        assert!(recorded.contains(&"SAVEPOINT naviduck_run_sql_sp".to_string()));
        assert!(recorded.contains(&"ROLLBACK TO SAVEPOINT naviduck_run_sql_sp".to_string()));
        assert!(recorded.contains(&"RELEASE SAVEPOINT naviduck_run_sql_sp".to_string()));

        let _ = std::fs::remove_file(&sql_path);
    }
}
