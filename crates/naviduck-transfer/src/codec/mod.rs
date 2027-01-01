//! Built-in transfer format codecs (`txt`, `csv`, `xlsx`, `json`, `xml`, `html`, `markdown`, `sql`),
//! delegating all pure codec logic to [`naviduck_transfer_core::codec`] and adding i18n/GPUI
//! [`TransferFormat`] adapters.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportColumn, ExportDataset, ExportValue, FormatMeta, FormatOptions,
    ImportInspection, SqlSyntax, TransferError, TransferStats,
};
use naviduck_transfer_core::codec::TransferCodec;
use naviduck_transfer_core::codec::xml::XML_NESTED_WARNING_CODE;
use naviduck_transfer_core::pipeline::PipelineExporter;
use rust_i18n::t;

pub use naviduck_transfer_core::codec::{DialectSqlSyntax, OwnedDialectSqlSyntax, value_format};

struct PipelineToStreamExporter(Box<dyn PipelineExporter>);

impl StreamExporter for PipelineToStreamExporter {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        self.0.begin_object(name, columns)
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        self.0.write_rows(rows)
    }

    fn end_object(&mut self) -> Result<(), TransferError> {
        self.0.end_object()
    }

    fn finish(self: Box<Self>) -> Result<TransferStats, TransferError> {
        self.0.finish()
    }
}

macro_rules! format_module {
    ($mod_name:ident, $wrapper:ident, $core:ident, $display_name:expr) => {
        pub mod $mod_name {
            use super::*;
            pub use naviduck_transfer_core::codec::$mod_name::*;

            #[derive(Default)]
            pub struct $wrapper(naviduck_transfer_core::codec::$mod_name::$core);

            impl $wrapper {
                pub fn new() -> Self {
                    Self(naviduck_transfer_core::codec::$mod_name::$core::new())
                }
            }

            impl TransferFormat for $wrapper {
                fn meta(&self) -> &FormatMeta {
                    self.0.meta()
                }

                fn display_name(&self) -> SharedString {
                    $display_name
                }

                fn export_result_set(
                    &self,
                    dataset: &ExportDataset,
                    options: &FormatOptions,
                    encoding_label: &str,
                    sql_syntax: Option<&dyn SqlSyntax>,
                    writer: ByteSink<'_>,
                    cancel: &CancelFlag,
                ) -> Result<TransferStats, TransferError> {
                    self.0.export_result_set(
                        dataset,
                        options,
                        encoding_label,
                        sql_syntax,
                        writer,
                        cancel,
                    )
                }

                fn begin_export_file(
                    &self,
                    target_path: &Path,
                    options: &FormatOptions,
                    encoding_label: &str,
                    sql_syntax: Option<Arc<dyn SqlSyntax>>,
                    cancel: &CancelFlag,
                ) -> Result<Box<dyn StreamExporter>, TransferError> {
                    let inner = self.0.begin_export_file(
                        target_path,
                        options,
                        encoding_label,
                        sql_syntax,
                        cancel,
                    )?;
                    Ok(Box::new(PipelineToStreamExporter(inner)))
                }

                fn inspect_import_path(
                    &self,
                    path: &Path,
                    options: &FormatOptions,
                    encoding_label: &str,
                ) -> Result<ImportInspection, TransferError> {
                    let mut inspection =
                        self.0.inspect_import_path(path, options, encoding_label)?;
                    for warning in &mut inspection.warnings {
                        if warning == XML_NESTED_WARNING_CODE {
                            *warning = t!("transfer.wizard.xml_nested_warning").to_string();
                        }
                    }
                    Ok(inspection)
                }

                fn stream_import_source(
                    &self,
                    path: &Path,
                    source_id: &str,
                    options: &FormatOptions,
                    encoding_label: &str,
                    chunk_size: usize,
                    cancel: &CancelFlag,
                    on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
                ) -> Result<u64, TransferError> {
                    self.0.stream_import_source(
                        path,
                        source_id,
                        options,
                        encoding_label,
                        chunk_size,
                        cancel,
                        on_chunk,
                    )
                }
            }
        }
    };
}

format_module!(
    csv,
    CsvFormat,
    CsvFormat,
    t!("transfer.format.csv").to_string().into()
);
format_module!(
    txt,
    TxtFormat,
    TxtFormat,
    t!("transfer.format.txt").to_string().into()
);
format_module!(
    xlsx,
    XlsxFormat,
    XlsxFormat,
    t!("transfer.format.xlsx").to_string().into()
);
format_module!(
    json,
    JsonFormat,
    JsonFormat,
    t!("transfer.format.json").to_string().into()
);
format_module!(
    xml,
    XmlFormat,
    XmlFormat,
    t!("transfer.format.xml").to_string().into()
);
format_module!(
    html,
    HtmlFormat,
    HtmlFormat,
    t!("transfer.format.html").to_string().into()
);
format_module!(
    markdown,
    MarkdownFormat,
    MarkdownFormat,
    t!("transfer.format.markdown").to_string().into()
);
format_module!(
    sql,
    SqlFormat,
    SqlFormat,
    t!("transfer.format.sql").to_string().into()
);
