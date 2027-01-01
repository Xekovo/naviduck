//! Shared non-GPUI session execution helpers (`SharedSession`, `run_on`, `prepare_database`).

use std::sync::Arc;

use futures::future::BoxFuture;
use naviduck_sql::dialect::Dialect;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::{CancelHandle, DbError, DbResult, Document, KeyValue, Relational, Session, runtime};

/// Closing takes the session out; other holders get `None` afterwards.
pub type SharedSession = Arc<Mutex<Option<Box<dyn Session>>>>;

/// Wraps a freshly connected session in a [`SharedSession`] handle.
pub fn shared(session: Box<dyn Session>) -> SharedSession {
    Arc::new(Mutex::new(Some(session)))
}

fn closed() -> DbError {
    DbError::coded("naviduck.session_closed", "The database session is closed.")
}

pub fn not_relational() -> DbError {
    DbError::coded(
        "naviduck.not_relational",
        "This connection is not a relational database.",
    )
}

fn not_key_value() -> DbError {
    DbError::coded(
        "naviduck.not_key_value",
        "This connection is not a key-value database.",
    )
}

fn not_document() -> DbError {
    DbError::coded(
        "naviduck.not_document",
        "This connection is not a document database.",
    )
}

/// MySQL sessions start in the server's default database. Point one at `database` before an
/// application write. PostgreSQL already connected to that database via `new_session`.
pub async fn prepare_database(
    rel: &mut dyn Relational,
    dialect: &dyn Dialect,
    database: &str,
) -> DbResult<()> {
    if let Some(sql) = dialect.prepare_database_sql(database) {
        rel.execute(&sql).await?;
    }
    Ok(())
}

/// Runs on a session the caller holds (table viewer, query editor, transfer/automation pipeline).
pub fn run_on<T: Send + 'static>(
    shared: SharedSession,
    f: impl for<'a> FnOnce(&'a mut dyn Relational) -> BoxFuture<'a, DbResult<T>> + Send + 'static,
) -> JoinHandle<DbResult<T>> {
    runtime::spawn(async move { with_rel(&shared, f).await })
}

/// Runs key-value work on a session the caller holds (key editor, query console).
pub fn run_on_kv<T: Send + 'static>(
    shared: SharedSession,
    f: impl for<'a> FnOnce(&'a mut dyn KeyValue) -> BoxFuture<'a, DbResult<T>> + Send + 'static,
) -> JoinHandle<DbResult<T>> {
    runtime::spawn(async move { with_kv(&shared, f).await })
}

/// Grabs the cancel handle of a session the caller owns before locking it for a batch run.
pub async fn session_cancel_handle(shared: &SharedSession) -> Option<CancelHandle> {
    let guard = shared.lock().await;
    guard.as_ref().and_then(|s| s.cancel_handle())
}

/// Runs document work on a session the caller holds (collection viewer, doc console).
pub fn run_on_doc<T: Send + 'static>(
    shared: SharedSession,
    f: impl for<'a> FnOnce(&'a mut dyn Document) -> BoxFuture<'a, DbResult<T>> + Send + 'static,
) -> JoinHandle<DbResult<T>> {
    runtime::spawn(async move { with_doc(&shared, f).await })
}

pub async fn with_doc<T>(
    shared: &SharedSession,
    f: impl for<'a> FnOnce(&'a mut dyn Document) -> BoxFuture<'a, DbResult<T>>,
) -> DbResult<T> {
    let mut guard = shared.lock().await;
    let session = guard.as_mut().ok_or_else(closed)?;
    let doc = session.document().ok_or_else(not_document)?;
    f(doc).await
}

pub async fn with_kv<T>(
    shared: &SharedSession,
    f: impl for<'a> FnOnce(&'a mut dyn KeyValue) -> BoxFuture<'a, DbResult<T>>,
) -> DbResult<T> {
    let mut guard = shared.lock().await;
    let session = guard.as_mut().ok_or_else(closed)?;
    let kv = session.key_value().ok_or_else(not_key_value)?;
    f(kv).await
}

pub async fn with_rel<T>(
    shared: &SharedSession,
    f: impl for<'a> FnOnce(&'a mut dyn Relational) -> BoxFuture<'a, DbResult<T>>,
) -> DbResult<T> {
    let mut guard = shared.lock().await;
    let session = guard.as_mut().ok_or_else(closed)?;
    let rel = session.relational().ok_or_else(not_relational)?;
    f(rel).await
}
