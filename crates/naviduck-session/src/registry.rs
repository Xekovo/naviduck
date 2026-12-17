//! Registered drivers, shared by built-in drivers and plugin JS drivers (M5).

use std::sync::Arc;

use gpui_kit::{App, Global, SharedString};
use naviduck_app_state::registry::{Registry, Source};
use naviduck_db::Driver;
use naviduck_model::connection::{Connection, driver_defaults};
use naviduck_sql::dialect::Dialect;

#[derive(Default)]
pub struct DriverRegistry(pub Registry<Arc<dyn Driver>>);

impl Global for DriverRegistry {}

impl DriverRegistry {
    pub fn get(cx: &App, id: &str) -> Option<Arc<dyn Driver>> {
        cx.try_global::<Self>()
            .and_then(|reg| reg.0.get(id).cloned())
    }

    pub fn icon(cx: &App, id: &str) -> SharedString {
        Self::get(cx, id)
            .map(|driver| SharedString::from(driver.info().icon.clone()))
            .unwrap_or_else(|| SharedString::from("icons/db/mysql.svg"))
    }

    pub fn dialect(cx: &App, id: &str) -> Option<Arc<dyn Dialect>> {
        Self::get(cx, id).and_then(|driver| driver.info().dialect.clone())
    }

    pub fn name(cx: &App, id: &str) -> SharedString {
        Self::get(cx, id)
            .map(|driver| driver.info().name.clone().into())
            .unwrap_or_else(|| id.to_string().into())
    }

    pub fn supports_network(cx: &App, conn: &Connection) -> bool {
        Self::get(cx, &conn.driver)
            .map(|driver| driver.info().supports_network)
            .unwrap_or_else(|| conn.supports_network())
    }

    pub fn file_based(cx: &App, id: &str) -> bool {
        Self::get(cx, id)
            .map(|driver| driver.info().file_based)
            .unwrap_or_else(|| driver_defaults(id).file_based)
    }

    pub fn is_plugin_driver(cx: &App, id: &str) -> bool {
        cx.try_global::<Self>().is_some_and(|reg| {
            reg.0
                .iter()
                .any(|(key, source, _)| key.as_ref() == id && matches!(source, Source::Plugin(_)))
        })
    }

    /// Whether the connection form renders this General-tab field for the driver.
    pub fn shows_general_field(cx: &App, id: &str, field: &str) -> bool {
        Self::get(cx, id).is_some_and(|driver| {
            driver
                .info()
                .visible_fields
                .as_ref()
                .is_none_or(|fields| fields.iter().any(|f| f == field))
        })
    }

    /// Creates a new `Connection` prefilled from the registered `DriverInfo` defaults (falling
    /// back to `naviduck_model::connection::driver_defaults` for built-in drivers).
    pub fn new_connection(cx: &App, id: &str) -> Connection {
        let Some(driver) = Self::get(cx, id) else {
            return Connection::new(id);
        };
        let info = driver.info();
        let fallback = driver_defaults(&info.id);
        // Plugin JS drivers populate `default_host` explicitly; built-in drivers leave it `None`
        // so they continue reading Navicat's built-in defaults table.
        let has_explicit_defaults = info.default_host.is_some();
        let host = info.default_host.as_deref().unwrap_or(if info.file_based {
            ""
        } else {
            fallback.host
        });
        let port = if has_explicit_defaults {
            info.default_port
        } else {
            info.default_port.or(fallback.port)
        };
        let user = info.default_user.as_deref().unwrap_or(fallback.user);
        let database = info.default_database.as_deref().or(fallback.database);
        Connection::new_with_defaults(id, host, port, user, database, info.file_based)
    }

    pub fn all(cx: &App) -> Vec<Arc<dyn Driver>> {
        cx.try_global::<Self>()
            .map(|reg| reg.0.iter().map(|(_, _, driver)| driver.clone()).collect())
            .unwrap_or_default()
    }
}
