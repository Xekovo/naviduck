//! Plugin host, manifest validation, permission authorization, and isolated JS runtime.

rust_i18n::i18n!("locales", fallback = "en");
const _: &str = include_str!("../locales/plugin.yml");

pub mod bridge;
pub mod drivers;
pub mod formats;
pub mod host;
pub mod manifest;
pub mod panel;
pub mod runtime;
pub mod shortcuts;
pub mod ui;

use std::path::PathBuf;

use gpui_kit::{App, Window};

pub use host::{PluginHost, PluginRecord, PluginStatus};
pub use manifest::{DiscoveredEntry, RequestedCapabilities, ValidatedPlugin};
pub use panel::{
    PluginPanel, build_plugin_panel_handle, find_open_plugin_panel, intern_panel_name,
    register_panel_builder, register_saved_panel_placeholders,
};
pub use runtime::{PluginNotification, PluginResponse};
pub use ui::{PluginsPage, open_authorization_dialog};

/// Initializes the global [`PluginHost`] and discovers plugins in `<config_dir>/plugins`.
pub fn init(cx: &mut App) {
    let _ = _rust_i18n_backend();
    PluginHost::init(cx);
}

/// Initializes [`PluginHost`] against an explicit configuration directory (primarily for tests).
pub fn init_in(config_dir: PathBuf, cx: &mut App) {
    let _ = _rust_i18n_backend();
    PluginHost::init_in(config_dir, cx);
}

/// Attaches a newly opened main window so enabled plugins mount and paused plugins resume.
pub fn attach_window(window: &mut Window, cx: &mut App) {
    if let Some(host) = PluginHost::try_global(cx) {
        host.update(cx, |host, cx| host.attach_window(window, cx));
    }
}

/// Notifies [`PluginHost`] that a main window has closed; pauses plugins when the last window closes.
pub fn detach_window(window: gpui_kit::AnyWindowHandle, cx: &mut App) {
    if let Some(host) = PluginHost::try_global(cx) {
        host.update(cx, |host, cx| host.detach_window(window, cx));
    }
}

/// Dispatches a `RunPluginCommand` invocation to the active plugin JS runtime.
pub fn dispatch_command(plugin_id: &str, command_id: &str, cx: &mut App) -> Result<String, String> {
    let Some(host) = PluginHost::try_global(cx) else {
        return Err("plugin host is not initialized".to_owned());
    };
    host.update(cx, |host, cx| {
        host.dispatch_command(plugin_id, command_id, cx)
    })
}

/// Stops all active plugin runtimes cleanly on application exit.
pub fn shutdown_all(cx: &mut App) {
    if let Some(host) = PluginHost::try_global(cx) {
        host.update(cx, |host, cx| host.shutdown_all(cx));
    }
}
