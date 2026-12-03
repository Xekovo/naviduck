//! Format registry and command palette registration (`F-IO-004`).

use gpui_kit::{App, BorrowAppContext as _};
use naviduck_app_state::actions::{DumpSqlFile, ExportConnections, ImportConnections, RunSqlFile};
use naviduck_app_state::registry::{
    CommandGroup, CommandInfo, CommandRegistry, CommandTitle, FormatEntry, FormatRegistry, Source,
};
use rust_i18n::t;

use crate::codec::csv::CsvFormat;
use crate::codec::sql::SqlFormat;

/// Registers the built-in transfer formats (`csv`, `sql`) and global transfer commands.
pub fn init(cx: &mut App) {
    register_builtin_formats(cx);
    register_commands(cx);
}

fn register_builtin_formats(cx: &mut App) {
    cx.update_global::<FormatRegistry, _>(|reg, _| {
        reg.unregister_source(&Source::Builtin);
        if let Err(err) = reg.register("csv", Source::Builtin, FormatEntry::new(CsvFormat::new())) {
            tracing::warn!("failed to register built-in CSV format: {err}");
        }
        if let Err(err) = reg.register("sql", Source::Builtin, FormatEntry::new(SqlFormat::new())) {
            tracing::warn!("failed to register built-in SQL format: {err}");
        }
    });
}

fn register_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        let cmds: Vec<(&str, CommandInfo)> = vec![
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
