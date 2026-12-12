//! Format registry and command palette registration (`F-IO-004`).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, BorrowAppContext as _};
use naviduck_app_state::actions::{
    DumpSqlFile, ExportConnections, ImportConnections, OpenExportWizard, OpenImportWizard,
    RunSqlFile,
};
use naviduck_app_state::registry::{
    CommandGroup, CommandInfo, CommandRegistry, CommandTitle, FormatEntry, FormatRegistry, Source,
    StreamExporter, TransferFormat,
};
use naviduck_model::transfer::{
    CancelFlag, ExportColumn, ExportValue, FormatOptions, TransferError, TransferStats,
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
use crate::pipeline::{PipelineExporter, PipelineImportSource};

pub struct StreamExporterBridge {
    pub inner: Box<dyn StreamExporter>,
}

impl PipelineExporter for StreamExporterBridge {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        self.inner.begin_object(name, columns)
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        self.inner.write_rows(rows)
    }

    fn end_object(&mut self) -> Result<(), TransferError> {
        self.inner.end_object()
    }

    fn finish(self: Box<Self>) -> Result<TransferStats, TransferError> {
        self.inner.finish()
    }
}

pub struct FormatImportBridge {
    pub format: Arc<dyn TransferFormat>,
    pub path: PathBuf,
    pub source_id: String,
    pub options: FormatOptions,
    pub encoding_label: String,
}

impl PipelineImportSource for FormatImportBridge {
    fn stream_rows(
        &mut self,
        chunk_size: usize,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError> {
        self.format.stream_import_source(
            &self.path,
            &self.source_id,
            &self.options,
            &self.encoding_label,
            chunk_size,
            cancel,
            on_chunk,
        )
    }
}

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
