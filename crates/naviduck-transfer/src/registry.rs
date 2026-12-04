//! Format registry and command palette registration (`F-IO-004`).

use gpui_kit::{App, BorrowAppContext as _};
use naviduck_app_state::actions::{
    DumpSqlFile, ExportConnections, ImportConnections, OpenExportWizard, OpenImportWizard,
    RunSqlFile,
};
use naviduck_app_state::registry::{
    CommandGroup, CommandInfo, CommandRegistry, CommandTitle, FormatEntry, FormatRegistry, Source,
    TransferFormat,
};
use rust_i18n::t;

use crate::codec::csv::CsvFormat;
use crate::codec::html::HtmlFormat;
use crate::codec::json::JsonFormat;
use crate::codec::markdown::MarkdownFormat;
use crate::codec::sql::SqlFormat;
use crate::codec::txt::TxtFormat;
use crate::codec::xlsx::XlsxFormat;
use crate::codec::xml::XmlFormat;

/// Registers all 8 built-in transfer formats (`txt`, `csv`, `xlsx`, `html`, `xml`, `json`,
/// `sql`, `markdown`) and global transfer commands.
pub fn init(cx: &mut App) {
    register_builtin_formats(cx);
    register_commands(cx);
}

fn register_builtin_formats(cx: &mut App) {
    cx.update_global::<FormatRegistry, _>(|reg, _| {
        reg.unregister_source(&Source::Builtin);
        let builtins: Vec<(&str, Box<dyn TransferFormat>)> = vec![
            ("csv", Box::new(CsvFormat::new())),
            ("txt", Box::new(TxtFormat::new())),
            ("xlsx", Box::new(XlsxFormat::new())),
            ("json", Box::new(JsonFormat::new())),
            ("xml", Box::new(XmlFormat::new())),
            ("html", Box::new(HtmlFormat::new())),
            ("sql", Box::new(SqlFormat::new())),
            ("markdown", Box::new(MarkdownFormat::new())),
        ];
        for (id, fmt) in builtins {
            let entry = FormatEntry(std::sync::Arc::from(fmt));
            if let Err(err) = reg.register(id, Source::Builtin, entry) {
                tracing::warn!("failed to register built-in {id} format: {err}");
            }
        }
    });
}

fn register_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        let cmds: Vec<(&str, CommandInfo)> = vec![
            (
                "transfer.import_wizard",
                CommandInfo::new(
                    CommandGroup::File,
                    CommandTitle::localized("transfer.command.import_wizard", |_| {
                        t!("transfer.command.import_wizard").to_string().into()
                    }),
                    || Box::new(OpenImportWizard::default()),
                )
                .keywords(&["import", "wizard", "csv", "xlsx", "json", "xml", "txt"]),
            ),
            (
                "transfer.export_wizard",
                CommandInfo::new(
                    CommandGroup::File,
                    CommandTitle::localized("transfer.command.export_wizard", |_| {
                        t!("transfer.command.export_wizard").to_string().into()
                    }),
                    || Box::new(OpenExportWizard::default()),
                )
                .keywords(&[
                    "export", "wizard", "csv", "xlsx", "json", "xml", "html", "markdown",
                ]),
            ),
            (
                "transfer.run_sql_file",
                CommandInfo::new(
                    CommandGroup::File,
                    CommandTitle::localized("transfer.command.run_sql_file", |_| {
                        t!("transfer.command.run_sql_file").to_string().into()
                    }),
                    || Box::new(RunSqlFile::default()),
                )
                .keywords(&["sql", "script", "import", "execute", "run"]),
            ),
            (
                "transfer.dump_sql_file",
                CommandInfo::new(
                    CommandGroup::File,
                    CommandTitle::localized("transfer.command.dump_sql_file", |_| {
                        t!("transfer.command.dump_sql_file").to_string().into()
                    }),
                    || {
                        Box::new(DumpSqlFile {
                            scope: None,
                            tables: Vec::new(),
                            include_data: true,
                        })
                    },
                )
                .keywords(&["sql", "dump", "backup", "export", "schema"]),
            ),
            (
                "transfer.export_connections",
                CommandInfo::new(
                    CommandGroup::File,
                    CommandTitle::localized("transfer.command.export_connections", |_| {
                        t!("transfer.command.export_connections").to_string().into()
                    }),
                    || Box::new(ExportConnections),
                )
                .keywords(&["connection", "export", "backup", "ndconn"]),
            ),
            (
                "transfer.import_connections",
                CommandInfo::new(
                    CommandGroup::File,
                    CommandTitle::localized("transfer.command.import_connections", |_| {
                        t!("transfer.command.import_connections").to_string().into()
                    }),
                    || Box::new(ImportConnections),
                )
                .keywords(&["connection", "import", "ncx", "navicat", "ndconn"]),
            ),
        ];
        for (id, info) in cmds {
            if let Err(err) = reg.register(id, Source::Builtin, info) {
                tracing::warn!("failed to register {id} command: {err}");
            }
        }
    });
}
