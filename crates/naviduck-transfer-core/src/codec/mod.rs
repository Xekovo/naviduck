//! Pure built-in transfer format codecs (`txt`, `csv`, `xlsx`, `json`, `xml`, `html`, `markdown`, `sql`).

pub mod csv;
pub mod html;
pub mod json;
pub mod markdown;
pub mod sql;
pub mod txt;
pub mod value_format;
pub mod xlsx;
pub mod xml;

use std::sync::Arc;

use naviduck_model::object::Scope;
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportDataset, FormatMeta, FormatOptions, ImportInspection, SqlSyntax,
    TransferError, TransferStats,
};
use naviduck_sql::dialect::{Dialect, encode_upper_hex};

use crate::pipeline::PipelineExporter;

/// Pure non-GPUI codec trait implemented by the 8 built-in formats.
/// `naviduck-transfer` adapts this to `naviduck_app_state::registry::TransferFormat`.
pub trait TransferCodec: Send + Sync {
    fn meta(&self) -> &FormatMeta;

    fn supports_result_set_export(&self, has_dialect: bool) -> bool {
        let caps = self.meta().capabilities;
        caps.result_set_export && (!caps.requires_dialect || has_dialect)
    }

    fn export_result_set(
        &self,
        dataset: &ExportDataset,
        options: &FormatOptions,
        encoding_label: &str,
        sql_syntax: Option<&dyn SqlSyntax>,
        writer: ByteSink<'_>,
        cancel: &CancelFlag,
    ) -> Result<TransferStats, TransferError>;

    fn begin_export_file(
        &self,
        _target_path: &std::path::Path,
        _options: &FormatOptions,
        _encoding_label: &str,
        _sql_syntax: Option<Arc<dyn SqlSyntax>>,
        _cancel: &CancelFlag,
    ) -> Result<Box<dyn PipelineExporter>, TransferError> {
        Err(TransferError::UnsupportedFeature(format!(
            "streaming file export is not implemented for {}",
            self.meta().id
        )))
    }

    fn inspect_import_path(
        &self,
        _path: &std::path::Path,
        _options: &FormatOptions,
        _encoding_label: &str,
    ) -> Result<ImportInspection, TransferError> {
        Err(TransferError::UnsupportedFeature(format!(
            "import inspection is not supported for {}",
            self.meta().id
        )))
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn stream_import_source(
        &self,
        _path: &std::path::Path,
        _source_id: &str,
        _options: &FormatOptions,
        _encoding_label: &str,
        _chunk_size: usize,
        _cancel: &CancelFlag,
        _on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError> {
        Err(TransferError::UnsupportedFeature(format!(
            "streaming import is not supported for {}",
            self.meta().id
        )))
    }
}

/// Looks up one of the 8 built-in pure codecs by format ID without GPUI.
pub fn builtin_codec(id: &str) -> Option<Arc<dyn TransferCodec>> {
    Some(match id {
        "csv" => Arc::new(csv::CsvFormat::new()),
        "txt" => Arc::new(txt::TxtFormat::new()),
        "xlsx" => Arc::new(xlsx::XlsxFormat::new()),
        "json" => Arc::new(json::JsonFormat::new()),
        "xml" => Arc::new(xml::XmlFormat::new()),
        "html" => Arc::new(html::HtmlFormat::new()),
        "markdown" => Arc::new(markdown::MarkdownFormat::new()),
        "sql" => Arc::new(sql::SqlFormat::new()),
        _ => return None,
    })
}

/// Adapts a `&dyn naviduck_sql::Dialect` to [`SqlSyntax`] so codecs remain decoupled from `naviduck-sql`.
pub struct DialectSqlSyntax<'a> {
    pub dialect: &'a dyn Dialect,
    pub connection_scope: Option<&'a Scope>,
}

/// Owned variant of [`DialectSqlSyntax`] used by boxed [`PipelineExporter`]s.
pub struct OwnedDialectSqlSyntax {
    pub dialect: Arc<dyn Dialect>,
}

impl SqlSyntax for OwnedDialectSqlSyntax {
    fn quote_ident(&self, name: &str) -> String {
        self.dialect.quote_ident(name)
    }

    fn string_literal(&self, value: &str) -> String {
        self.dialect.string_literal(value)
    }

    fn qualify_table(&self, schema: Option<&str>, table: &str) -> String {
        match schema.filter(|s| !s.trim().is_empty()) {
            Some(schema) => format!(
                "{}.{}",
                self.dialect.quote_ident(schema.trim()),
                self.dialect.quote_ident(table)
            ),
            None => self.dialect.quote_ident(table),
        }
    }

    fn begin_transaction(&self) -> &'static str {
        self.dialect.begin_transaction()
    }

    fn bool_literal(&self, value: bool) -> &'static str {
        self.dialect.bool_literal(value)
    }

    fn blob_literal(&self, bytes: &[u8]) -> Option<String> {
        Some(self.dialect.blob_literal(bytes))
    }
}

impl SqlSyntax for DialectSqlSyntax<'_> {
    fn quote_ident(&self, name: &str) -> String {
        self.dialect.quote_ident(name)
    }

    fn string_literal(&self, value: &str) -> String {
        self.dialect.string_literal(value)
    }

    fn qualify_table(&self, schema: Option<&str>, table: &str) -> String {
        match schema.filter(|s| !s.trim().is_empty()) {
            Some(schema) => format!(
                "{}.{}",
                self.dialect.quote_ident(schema.trim()),
                self.dialect.quote_ident(table)
            ),
            None => self.dialect.quote_ident(table),
        }
    }

    fn begin_transaction(&self) -> &'static str {
        self.dialect.begin_transaction()
    }

    fn blob_literal(&self, bytes: &[u8]) -> Option<String> {
        Some(self.dialect.blob_literal(bytes))
    }
}

pub(crate) fn hex_prefixed(bytes: &[u8]) -> String {
    format!("0x{}", encode_upper_hex(bytes))
}
