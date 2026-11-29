//! Runtime state of open connections, the metadata cache and the completion
//! outline. These need GPUI; the drivers themselves live in `naviduck-db`.

pub mod outline;
mod registry;
pub mod scope_cache;
pub mod sessions;

pub use registry::DriverRegistry;

use gpui_kit::App;
use std::sync::Arc;

use naviduck_app_state::registry::Source;
use naviduck_dameng::DamengDriver;
use naviduck_db::Driver;
use naviduck_mongodb::MongoDriver;
use naviduck_mssql::MssqlDriver;
use naviduck_mysql::MySqlDriver;
use naviduck_oracle::OracleDriver;
use naviduck_postgres::PostgresDriver;
use naviduck_redis::RedisDriver;
use naviduck_sqlite::SqliteDriver;

pub fn init(cx: &mut App) {
    let mut registry = DriverRegistry::default();
    let builtin: [Arc<dyn Driver>; 9] = [
        Arc::new(MySqlDriver::mysql()),
        Arc::new(MySqlDriver::mariadb()),
        Arc::new(PostgresDriver::default()),
        Arc::new(SqliteDriver::default()),
        Arc::new(DamengDriver::default()),
        Arc::new(OracleDriver::default()),
        Arc::new(MssqlDriver::default()),
        Arc::new(RedisDriver::default()),
        Arc::new(MongoDriver::default()),
    ];
    for driver in builtin {
        let id = driver.info().id.clone();
        registry
            .0
            .register(id, Source::Builtin, driver)
            .expect("built-in driver IDs are unique");
    }
    cx.set_global(registry);
    sessions::init(cx);
    outline::init(cx);
}
