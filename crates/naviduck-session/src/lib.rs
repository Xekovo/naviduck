//! Runtime state of open connections, the metadata cache and the completion
//! outline. These need GPUI; the drivers themselves live in `naviduck-db`.

pub mod outline;
mod registry;
pub mod scope_cache;
pub mod sessions;

pub use registry::DriverRegistry;

use gpui_kit::App;

use naviduck_app_state::registry::Source;

pub fn init(cx: &mut App) {
    let mut registry = DriverRegistry::default();
    for driver in naviduck_drivers::builtin_drivers() {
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
