//! Import, export, SQL script execution and format registry (M6).
//!
//! Pure data codecs, character encoding detection and streaming execution live in
//! [`codec`], [`encoding`], [`io`] and [`runner`]; GPUI dialogs live in [`ui`].

extern crate gpui_kit as gpui;

rust_i18n::i18n!("locales", fallback = "en");
const _: &str = include_str!("../locales/transfer.yml");

pub mod codec;
pub mod conn_bundle;
pub mod dump;
pub mod encoding;
pub mod io;
pub mod ncx;
pub mod pipeline;
pub mod profile;
pub mod registry;
pub mod runner;
pub mod ui;

pub use registry::init;
pub use ui::{
    open_data_dictionary_window, open_data_sync_window, open_data_transfer_window,
    open_dump_sql_dialog, open_export_connections_dialog, open_export_result_dialog,
    open_export_wizard, open_import_connections_dialog, open_import_connections_dialog_with_path,
    open_import_wizard, open_run_sql_dialog, open_structure_sync_window,
    register_main_window_forwarder,
};
