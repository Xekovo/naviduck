//! Non-GPUI built-in driver registry and headless session opener.
//! Used by `naviduck-session` (GPUI) as well as headless automation/CLI runners.

use std::sync::Arc;

use naviduck_dameng::DamengDriver;
use naviduck_db::{ConnectParams, DbError, DbResult, Driver, Secrets, SharedSession, connect};
use naviduck_model::connection::Connection;
use naviduck_mongodb::MongoDriver;
use naviduck_mssql::MssqlDriver;
use naviduck_mysql::MySqlDriver;
use naviduck_oracle::OracleDriver;
use naviduck_postgres::PostgresDriver;
use naviduck_redis::RedisDriver;
use naviduck_sqlite::SqliteDriver;
use tokio::sync::Mutex;

/// Returns all 9 built-in database drivers in canonical display order.
pub fn builtin_drivers() -> Vec<Arc<dyn Driver>> {
    vec![
        Arc::new(MySqlDriver::mysql()),
        Arc::new(MySqlDriver::mariadb()),
        Arc::new(PostgresDriver::default()),
        Arc::new(SqliteDriver::default()),
        Arc::new(DamengDriver::default()),
        Arc::new(OracleDriver::default()),
        Arc::new(MssqlDriver::default()),
        Arc::new(RedisDriver::default()),
        Arc::new(MongoDriver::default()),
    ]
}

/// Finds a built-in driver by its registry identifier (for example `"mysql"`, `"postgres"`, `"sqlite"`).
pub fn builtin_driver(id: &str) -> Option<Arc<dyn Driver>> {
    builtin_drivers()
        .into_iter()
        .find(|driver| driver.info().id == id)
}

/// Opens a standalone [`SharedSession`] for `conn` without GPUI, optionally overriding the
/// initial database for `per_database_sessions` engines such as PostgreSQL.
pub async fn open_shared_session(
    conn: &Connection,
    secrets: Secrets,
    database_override: Option<&str>,
) -> DbResult<(Arc<dyn Driver>, SharedSession)> {
    let driver = builtin_driver(&conn.driver)
        .ok_or_else(|| DbError::msg(format!("Unknown driver: {}", conn.driver)))?;
    let mut params = ConnectParams::from_connection(conn, secrets, driver.info());
    if driver.info().per_database_sessions
        && let Some(db) = database_override.filter(|db| !db.trim().is_empty())
    {
        params.database = Some(db.to_string());
    }
    let session = connect(driver.clone(), params).await?;
    Ok((driver, Arc::new(Mutex::new(Some(session)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_driver_ids_are_unique_and_complete() {
        let drivers = builtin_drivers();
        assert_eq!(drivers.len(), 9);
        let mut ids: Vec<&str> = drivers.iter().map(|d| d.info().id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 9);
        assert!(builtin_driver("mysql").is_some());
        assert!(builtin_driver("mariadb").is_some());
        assert!(builtin_driver("postgres").is_some());
        assert!(builtin_driver("sqlite").is_some());
        assert!(builtin_driver("dameng").is_some());
        assert!(builtin_driver("oracle").is_some());
        assert!(builtin_driver("mssql").is_some());
        assert!(builtin_driver("redis").is_some());
        assert!(builtin_driver("mongodb").is_some());
    }

    #[tokio::test]
    async fn open_shared_session_connects_sqlite_without_gpui() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let mut conn = Connection::new("sqlite");
        conn.general.file = Some(tmp.path().to_string_lossy().into_owned());
        let (_driver, shared) = open_shared_session(&conn, Secrets::default(), None)
            .await
            .expect("sqlite session opens headlessly");
        let dbs = naviduck_db::run_on(shared.clone(), |rel| rel.list_databases())
            .await
            .unwrap()
            .unwrap();
        assert!(dbs.iter().any(|d| d == "main"));
        if let Some(session) = shared.lock().await.take() {
            let _ = session.close().await;
        }
    }
}
