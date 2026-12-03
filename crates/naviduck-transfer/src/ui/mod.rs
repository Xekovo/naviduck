//! GPUI dialogs for Batch A (`RunSqlDialog` and `ExportResultDialog`).

mod export_result;
mod run_sql;

pub use export_result::open_export_result_dialog;
pub use run_sql::open_run_sql_dialog;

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
