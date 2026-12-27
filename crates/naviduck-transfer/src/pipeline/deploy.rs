//! Shared ordered SQL deployment script executor (`F-XFER-001`..`003`, §6.7).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use naviduck_db::CancelHandle;
use naviduck_model::object::Scope;
use naviduck_model::transfer::TransferError;
use naviduck_session::sessions::{self, SharedSession};
use naviduck_sql::dialect::Dialect;

use super::export::PauseController;
use super::row_writer::{SqlOutcome, exec_with_guard};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeployStatement {
    pub label: String,
    pub sql: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeployRunOptions {
    pub use_transaction: bool,
    pub continue_on_error: bool,
    pub batch_multiple: bool,
    pub log_queries: bool,
}

impl Default for DeployRunOptions {
    fn default() -> Self {
        Self {
            use_transaction: true,
            continue_on_error: false,
            batch_multiple: false,
            log_queries: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum DeployEvent {
    Progress {
        done: usize,
        total: usize,
        succeeded: usize,
        failed: usize,
        elapsed_ms: u64,
        current_label: String,
    },
    LogLine(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeployReport {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub aborted_unknown: bool,
    pub rolled_back: bool,
    pub fatal_error: Option<String>,
}

/// Joins enabled deployment statements into a single SQL script preview string.
pub fn compose_script_text(statements: &[DeployStatement]) -> String {
    let mut out = String::new();
    for stmt in statements {
        if !stmt.enabled {
            continue;
        }
        let sql = stmt.sql.trim();
        if sql.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(sql);
        if !sql.ends_with(';') {
            out.push(';');
        }
    }
    out
}

/// Executes an ordered list of deployment SQL statements on a dedicated target session.
#[allow(clippy::too_many_arguments)]
pub async fn run_deploy_script<F>(
    session: SharedSession,
    dialect: Arc<dyn Dialect>,
    scope: Scope,
    statements: Vec<DeployStatement>,
    options: DeployRunOptions,
    cancel: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<CancelHandle>>>,
    pause: Arc<PauseController>,
    mut on_event: F,
) -> DeployReport
where
    F: FnMut(DeployEvent) + Send + 'static,
{
    let started = std::time::Instant::now();
    let active: Vec<DeployStatement> = statements.into_iter().filter(|s| s.enabled).collect();
    let total = active.len();
    if total == 0 {
        return DeployReport::default();
    }

    if let Some(handle) = sessions::session_cancel_handle(&session).await {
        *cancel_slot.lock().expect("cancel mutex") = Some(handle);
    }

    let cancel_c = cancel.clone();
    let exec_res = sessions::run_on(session.clone(), move |rel| {
        async move {
            let mut report = DeployReport {
                total,
                ..DeployReport::default()
            };
            sessions::prepare_database(rel, dialect.as_ref(), &scope.database).await?;
            if let Some(schema) = scope.schema.as_deref()
                && let Some(sql) = dialect.set_search_path_sql(schema)
            {
                let _ = rel.execute(&sql).await?;
            }

            let mut tx_open = false;
            if options.use_transaction {
                if let Err(err) = rel.execute(dialect.begin_transaction()).await {
                    report.aborted_unknown = err.is_outcome_unknown();
                    report.fatal_error = Some(err.to_string());
                    return Ok(report);
                }
                tx_open = true;
            }

            let use_savepoints =
                tx_open && options.continue_on_error && dialect.features().errors_abort_transaction;
            let batch_allowed =
                options.batch_multiple && dialect.features().supports_multi_statement_batch;
            let mut sp_seq = 0u64;
            let mut idx = 0usize;

            while idx < active.len() {
                if cancel_c.load(Ordering::Relaxed) {
                    report.cancelled = true;
                    break;
                }
                if let Err(TransferError::Cancelled) = pause.wait_if_paused(&cancel_c).await {
                    report.cancelled = true;
                    break;
                }

                let (batch_sql, batch_len, label) = if batch_allowed {
                    let mut combined = String::new();
                    let mut count = 0usize;
                    let first_label = active[idx].label.clone();
                    while idx + count < active.len() && count < 100 {
                        let stmt_sql = active[idx + count].sql.trim().trim_end_matches(';');
                        if count > 0 && combined.len() + stmt_sql.len() + 2 > 256 * 1024 {
                            break;
                        }
                        if count > 0 {
                            combined.push_str("; ");
                        }
                        combined.push_str(stmt_sql);
                        count += 1;
                    }
                    (combined, count, first_label)
                } else {
                    (active[idx].sql.clone(), 1, active[idx].label.clone())
                };

                if options.log_queries {
                    on_event(DeployEvent::LogLine(batch_sql.clone()));
                }

                match exec_with_guard(
                    rel,
                    dialect.as_ref(),
                    &batch_sql,
                    use_savepoints,
                    &mut sp_seq,
                )
                .await
                {
                    SqlOutcome::Ok(_) => {
                        report.succeeded += batch_len;
                    }
                    SqlOutcome::RowError(msg) => {
                        report.failed += batch_len;
                        if !options.log_queries {
                            on_event(DeployEvent::LogLine(format!("SQL: {batch_sql}")));
                        }
                        on_event(DeployEvent::LogLine(format!("ERROR [{label}]: {msg}")));
                        if !options.continue_on_error {
                            report.fatal_error = Some(msg);
                            break;
                        }
                    }
                    SqlOutcome::Fatal(msg, unknown) => {
                        report.failed += batch_len;
                        report.aborted_unknown = unknown;
                        report.fatal_error = Some(msg.clone());
                        on_event(DeployEvent::LogLine(format!("FATAL [{label}]: {msg}")));
                        break;
                    }
                }

                idx += batch_len;
                report.elapsed_ms = started.elapsed().as_millis() as u64;
                on_event(DeployEvent::Progress {
                    done: idx,
                    total,
                    succeeded: report.succeeded,
                    failed: report.failed,
                    elapsed_ms: report.elapsed_ms,
                    current_label: label,
                });
            }

            if tx_open && !report.aborted_unknown {
                if report.cancelled || (report.fatal_error.is_some() && !options.continue_on_error)
                {
                    if rel.execute("ROLLBACK").await.is_ok() {
                        report.rolled_back = true;
                    }
                } else if let Err(err) = rel.execute("COMMIT").await {
                    report.aborted_unknown = err.is_outcome_unknown();
                    report.fatal_error = Some(format!("COMMIT failed: {err}"));
                }
            }
            report.elapsed_ms = started.elapsed().as_millis() as u64;
            Ok(report)
        }
        .boxed()
    })
    .await;

    *cancel_slot.lock().expect("cancel mutex") = None;
    if let Some(raw) = session.lock().await.take() {
        let _ = raw.close().await;
    }

    match exec_res {
        Ok(Ok(r)) => r,
        Ok(Err(err)) => DeployReport {
            total,
            aborted_unknown: err.is_outcome_unknown(),
            fatal_error: Some(err.to_string()),
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..DeployReport::default()
        },
        Err(join_err) => DeployReport {
            total,
            fatal_error: Some(join_err.to_string()),
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..DeployReport::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_db::{ConnectParams, connect};
    use naviduck_sqlite::{SqliteDialect, SqliteDriver};
    use std::path::Path;

    #[test]
    fn deploy_script_rolls_back_on_error_when_continue_is_off() {
        naviduck_db::runtime::runtime().block_on(async {
            let dir = std::env::temp_dir().join(format!("naviduck-deploy-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let db_path = dir.join("test.db");
            std::fs::write(&db_path, b"").unwrap();

            let driver = Arc::new(SqliteDriver::default());
            let params = ConnectParams {
                file: Some(db_path.clone()),
                ..ConnectParams::default()
            };
            let sess = connect(driver.clone(), params.clone()).await.unwrap();
            let shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(sess)));
            sessions::run_on(shared.clone(), |rel| {
                async move {
                    rel.execute("CREATE TABLE items (id INTEGER PRIMARY KEY)")
                        .await
                }
                .boxed()
            })
            .await
            .unwrap()
            .unwrap();
            if let Some(raw) = shared.lock().await.take() {
                let _ = raw.close().await;
            }

            let sess2 = connect(driver, params).await.unwrap();
            let shared2: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(sess2)));
            let report = run_deploy_script(
                shared2,
                Arc::new(SqliteDialect),
                Scope::new("c", "main", None),
                vec![
                    DeployStatement {
                        label: "insert 1".into(),
                        sql: "INSERT INTO \"items\" VALUES (1)".into(),
                        enabled: true,
                    },
                    DeployStatement {
                        label: "bad sql".into(),
                        sql: "INSERT INTO \"missing_tbl\" VALUES (2)".into(),
                        enabled: true,
                    },
                ],
                DeployRunOptions {
                    use_transaction: true,
                    continue_on_error: false,
                    batch_multiple: false,
                    log_queries: true,
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                PauseController::new(),
                |_| {},
            )
            .await;

            assert!(report.rolled_back);
            assert_eq!(report.succeeded, 1);
            assert_eq!(report.failed, 1);
            assert!(report.fatal_error.is_some());

            let check_sess = connect(
                Arc::new(SqliteDriver::default()),
                ConnectParams {
                    file: Some(db_path.clone()),
                    ..ConnectParams::default()
                },
            )
            .await
            .unwrap();
            let check_shared: SharedSession = Arc::new(tokio::sync::Mutex::new(Some(check_sess)));
            let rs = sessions::run_on(check_shared.clone(), |rel| {
                async move { rel.execute("SELECT COUNT(*) FROM items").await }.boxed()
            })
            .await
            .unwrap()
            .unwrap();
            assert_eq!(
                rs[0].rows[0][0].as_deref(),
                Some("0"),
                "transaction must have rolled back"
            );
            if let Some(raw) = check_shared.lock().await.take() {
                let _ = raw.close().await;
            }
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn outcome_unknown_aborts_immediately_even_when_continue_on_error_is_true() {
        use futures::future::BoxFuture;
        use naviduck_db::{DbError, DbResult, ResultSet};

        struct LossSession(usize);
        impl naviduck_db::Session for LossSession {
            fn server_version(&self) -> &str {
                "1"
            }
            fn ping(&mut self) -> BoxFuture<'_, DbResult<()>> {
                async { Ok(()) }.boxed()
            }
            fn cancel_handle(&self) -> Option<CancelHandle> {
                None
            }
            fn session_id(&self) -> Option<u64> {
                None
            }
            fn close(self: Box<Self>) -> BoxFuture<'static, DbResult<()>> {
                async { Ok(()) }.boxed()
            }
            fn relational(&mut self) -> Option<&mut dyn naviduck_db::Relational> {
                Some(self)
            }
        }
        impl naviduck_db::Relational for LossSession {
            naviduck_db::unsupported_catalog!();
            fn dialect(&self) -> Arc<dyn Dialect> {
                Arc::new(SqliteDialect)
            }
            fn execute<'a>(&'a mut self, _sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
                self.0 += 1;
                let call = self.0;
                async move {
                    if call == 1 {
                        Err(DbError::msg("connection dropped").with_session_loss(true))
                    } else {
                        Ok(Vec::new())
                    }
                }
                .boxed()
            }
        }

        let _ = Path::new(".");
        naviduck_db::runtime::runtime().block_on(async {
            let shared: SharedSession =
                Arc::new(tokio::sync::Mutex::new(Some(Box::new(LossSession(0)))));
            let report = run_deploy_script(
                shared,
                Arc::new(SqliteDialect),
                Scope::new("c", "main", None),
                vec![
                    DeployStatement {
                        label: "s1".into(),
                        sql: "INSERT INTO t VALUES (1)".into(),
                        enabled: true,
                    },
                    DeployStatement {
                        label: "s2".into(),
                        sql: "INSERT INTO t VALUES (2)".into(),
                        enabled: true,
                    },
                ],
                DeployRunOptions {
                    use_transaction: false,
                    continue_on_error: true,
                    batch_multiple: false,
                    log_queries: false,
                },
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(None)),
                PauseController::new(),
                |_| {},
            )
            .await;
            assert!(report.aborted_unknown);
            assert_eq!(report.succeeded, 0);
            assert_eq!(report.failed, 1);
        });
    }
}
