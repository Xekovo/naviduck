//! Import, export, SQL script execution and format registry (M6).
//!
//! Pure data codecs, character encoding detection and streaming execution live in
//! [`codec`], [`encoding`], [`io`] and [`runner`]; GPUI dialogs live in [`ui`].

extern crate gpui_kit as gpui;

rust_i18n::i18n!("locales", fallback = "en");
const _: &str = include_str!("../locales/transfer.yml");

pub mod codec;
pub mod encoding;
pub mod io;
pub mod registry;
pub mod runner;
pub mod ui;

pub use registry::init;
pub use ui::{open_export_result_dialog, open_run_sql_dialog};
