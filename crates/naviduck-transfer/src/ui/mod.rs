//! GPUI dialogs for transfer workflows (`RunSqlDialog`, `DumpSqlDialog`, `ExportResultDialog`,
//! `ExportConnectionsDialog`, `ImportConnectionsDialog`).

mod bridge;
mod compare_progress;
mod conn_export;
mod conn_import;
mod custom_options;
mod data_dictionary;
mod data_sync;
mod data_transfer;
mod ddl_diff_view;
mod deploy_panel;
mod dump_sql;
mod endpoint_picker;
mod export_result;
mod export_wizard;
mod import_wizard;
mod run_sql;
mod script_edit_dialog;
mod structure_sync;
mod xfer_window;

pub use conn_export::open_export_connections_dialog;
pub use conn_import::{open_import_connections_dialog, open_import_connections_dialog_with_path};
pub use data_dictionary::open_data_dictionary_window;
pub use data_sync::open_data_sync_window;
pub use data_transfer::open_data_transfer_window;
pub use dump_sql::open_dump_sql_dialog;
pub use export_result::open_export_result_dialog;
pub use export_wizard::open_export_wizard;
pub use import_wizard::open_import_wizard;
pub use run_sql::open_run_sql_dialog;
pub use structure_sync::open_structure_sync_window;
pub use xfer_window::register_main_window_forwarder;

use gpui_kit::SharedString;
use rust_i18n::t;

use crate::encoding::TextEncoding;

pub(crate) fn encoding_display_name(enc: TextEncoding) -> SharedString {
    match enc {
        TextEncoding::Auto => t!("transfer.encoding.auto").to_string().into(),
        TextEncoding::Utf8 => t!("transfer.encoding.utf8").to_string().into(),
        TextEncoding::Utf8Bom => t!("transfer.encoding.utf8_bom").to_string().into(),
        TextEncoding::Utf16Le => t!("transfer.encoding.utf16le").to_string().into(),
        TextEncoding::Utf16Be => t!("transfer.encoding.utf16be").to_string().into(),
        _ => enc.label().into(),
    }
}
