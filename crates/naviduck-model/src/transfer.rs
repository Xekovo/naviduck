//! Pure domain types for data import, export and SQL script execution (`F-QRY-015`,
//! `F-IO-003`, `F-IO-004`). Kept independent of GPUI and database drivers.

use std::fmt;
use std::io::Write;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable format identifier in `FormatRegistry` (for example `"csv"`, `"sql"`, `"<plugin_id>/<format_id>"`).
pub type FormatId = String;

/// What a transfer format supports in menus and wizards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatCapabilities {
    /// Can read structured rows from a file during import.
    pub import: bool,
    /// Can write table/object rows to a file during batch export.
    pub export: bool,
    /// Can export a query or table-viewer result grid (`F-IO-003`).
    pub result_set_export: bool,
    /// Requires a SQL dialect (true for SQL `INSERT`; rejected for NoSQL grids).
    pub requires_dialect: bool,
    /// Can write multiple source objects into a single target file (e.g. Excel sheets or SQL).
    #[serde(default)]
    pub multi_object_same_file: bool,
    /// Supports appending rows onto an existing file without breaking document structure.
    #[serde(default)]
    pub supports_append: bool,
    /// Uses configurable character encoding (false for binary container formats such as `.xlsx`).
    #[serde(default = "default_true")]
    pub supports_encoding: bool,
    /// Supports delimited and fixed-width plain-text record options in the Import Wizard.
    #[serde(default)]
    pub supports_fixed_width: bool,
    /// Supports selecting XML element tags or JSON record paths in the Import Wizard.
    #[serde(default)]
    pub supports_tagged_records: bool,
    /// Supports multi-sheet selection (`.xlsx` workbooks).
    #[serde(default)]
    pub supports_sheet_selection: bool,
}

const fn default_true() -> bool {
    true
}

const fn default_api_version() -> u32 {
    1
}

/// Option field type declared in a format plugin's `options_schema`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatOptionKind {
    Checkbox,
    Select,
    Text,
    Number,
}

/// Declarative option field exposed by a plugin [`TransferFormat`] in export/import dialogs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatOptionSchema {
    pub key: String,
    pub kind: FormatOptionKind,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub titles: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub choices: Vec<String>,
}

/// Metadata describing a registered transfer format.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatMeta {
    pub id: FormatId,
    /// Plugin format contract version (`1` for built-ins and current API v1 plugins).
    #[serde(default = "default_api_version")]
    pub api_version: u32,
    /// Fallback display name (localized UI titles live in crate locales for built-ins).
    pub name: String,
    /// File extensions without leading dots (first is the default on save).
    pub extensions: Vec<String>,
    pub capabilities: FormatCapabilities,
}

/// Which portion of a result grid to export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportScope {
    #[default]
    All,
    Selection,
}

/// Semantic kind of an exported column for CSV quoting and SQL literal formatting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportColumnKind {
    #[default]
    Text,
    Integer,
    Real,
    Boolean,
    Binary,
    DateTime,
    Json,
    Null,
}

/// A typed cell value ready for export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportValue {
    Null,
    Text(String),
    Int(i64),
    /// Numeric text (decimal, float, unsigned integer > `i64::MAX`) kept verbatim for precision.
    Numeric(String),
    Bool(bool),
    Bytes(Vec<u8>),
}

/// Column header metadata for a result dataset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportColumn {
    pub name: String,
    pub sql_type: Option<String>,
    pub kind: ExportColumnKind,
}

/// Rectangular cell range in a result grid (0-based, inclusive bounds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportSelection {
    pub row_start: usize,
    pub row_end: usize,
    pub col_start: usize,
    pub col_end: usize,
}

/// Snapshot of a grid or query result page passed to [`ExportResultSet`] handlers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportDataset {
    pub columns: Vec<ExportColumn>,
    pub rows: Vec<Vec<ExportValue>>,
    pub selection: Option<ExportSelection>,
    /// Count of SQLite-style `(BLOB) N bytes` display placeholders present in cells.
    pub blob_placeholder_count: usize,
}

impl ExportDataset {
    /// Returns the number of rows in the selected scope.
    pub fn row_count_for(&self, scope: ExportScope) -> usize {
        match (scope, self.selection) {
            (ExportScope::Selection, Some(sel)) if !self.rows.is_empty() => {
                let start = sel.row_start.min(self.rows.len());
                let end = (sel.row_end + 1).min(self.rows.len());
                end.saturating_sub(start)
            }
            _ => self.rows.len(),
        }
    }

    /// Slices columns and rows according to `scope`, clamping selection bounds safely.
    pub fn sliced(&self, scope: ExportScope) -> Self {
        match (scope, self.selection) {
            (ExportScope::Selection, Some(sel)) => {
                if self.columns.is_empty()
                    || self.rows.is_empty()
                    || sel.col_start >= self.columns.len()
                    || sel.row_start >= self.rows.len()
                    || sel.col_start > sel.col_end
                    || sel.row_start > sel.row_end
                {
                    return Self::default();
                }
                let col_end = sel.col_end.min(self.columns.len() - 1);
                let row_end = sel.row_end.min(self.rows.len() - 1);
                let columns = self.columns[sel.col_start..=col_end].to_vec();
                let rows = self.rows[sel.row_start..=row_end]
                    .iter()
                    .map(|row| {
                        let mut out = Vec::with_capacity(col_end - sel.col_start + 1);
                        for col_idx in sel.col_start..=col_end {
                            out.push(row.get(col_idx).cloned().unwrap_or(ExportValue::Null));
                        }
                        out
                    })
                    .collect();
                Self {
                    columns,
                    rows,
                    selection: None,
                    blob_placeholder_count: self.blob_placeholder_count,
                }
            }
            _ => Self {
                columns: self.columns.clone(),
                rows: self.rows.clone(),
                selection: None,
                blob_placeholder_count: self.blob_placeholder_count,
            },
        }
    }
}

/// Line ending style for exported text formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
    Cr,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// Ordering of date components for import parsing and export formatting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateOrder {
    Mdy,
    Dmy,
    #[default]
    Ymd,
    Ydm,
    Dym,
    Myd,
}

/// How binary payloads are encoded in text-oriented export/import formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryEncoding {
    Base64,
    #[default]
    HexPrefix,
    None,
}

/// Shared data formatting options configured in Export Step 4 / Import Step 4.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataFormatOptions {
    pub blank_on_zero: bool,
    pub zero_pad_date: bool,
    pub date_order: DateOrder,
    /// When true formats datetime as `<date> <time>`, otherwise `<time> <date>`.
    pub date_before_time: bool,
    pub four_digit_year: bool,
    pub date_separator: String,
    pub time_separator: String,
    pub decimal_symbol: String,
    pub binary_encoding: BinaryEncoding,
}

impl Default for DataFormatOptions {
    fn default() -> Self {
        Self {
            blank_on_zero: false,
            zero_pad_date: true,
            date_order: DateOrder::Ymd,
            date_before_time: true,
            four_digit_year: true,
            date_separator: "-".to_string(),
            time_separator: ":".to_string(),
            decimal_symbol: ".".to_string(),
            binary_encoding: BinaryEncoding::HexPrefix,
        }
    }
}

/// Options for RFC 4180 CSV export and import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CsvOptions {
    pub delimiter: u8,
    pub quote: Option<u8>,
    pub line_ending: LineEnding,
    pub include_headers: bool,
    pub null_marker: String,
    pub utf8_bom: bool,
    pub append: bool,
    /// 1-based field name row when importing with `include_headers`.
    pub header_row: usize,
    /// 1-based first data row when importing.
    pub first_data_row: usize,
    /// Optional 1-based inclusive last data row when importing.
    pub last_data_row: Option<usize>,
    pub data_format: DataFormatOptions,
}

impl Default for CsvOptions {
    fn default() -> Self {
        Self {
            delimiter: b',',
            quote: Some(b'"'),
            line_ending: LineEnding::Lf,
            include_headers: true,
            null_marker: String::new(),
            utf8_bom: false,
            append: false,
            header_row: 1,
            first_data_row: 2,
            last_data_row: None,
            data_format: DataFormatOptions::default(),
        }
    }
}

/// How plain text records split fields on each line (`txt` format).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFieldMode {
    #[default]
    Delimited,
    FixedWidth,
}

/// Options for plain-text delimited or fixed-width export and import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TxtOptions {
    pub mode: TextFieldMode,
    pub delimiter: u8,
    pub quote: Option<u8>,
    /// Column byte/char break positions for fixed-width import and column widths for export.
    pub fixed_widths: Vec<usize>,
    pub line_ending: LineEnding,
    pub include_headers: bool,
    pub null_marker: String,
    pub utf8_bom: bool,
    pub append: bool,
    pub header_row: usize,
    pub first_data_row: usize,
    pub last_data_row: Option<usize>,
    pub data_format: DataFormatOptions,
}

impl Default for TxtOptions {
    fn default() -> Self {
        Self {
            mode: TextFieldMode::Delimited,
            delimiter: b'\t',
            quote: Some(b'"'),
            fixed_widths: Vec::new(),
            line_ending: LineEnding::Lf,
            include_headers: true,
            null_marker: String::new(),
            utf8_bom: false,
            append: false,
            header_row: 1,
            first_data_row: 2,
            last_data_row: None,
            data_format: DataFormatOptions::default(),
        }
    }
}

/// Options for Excel `.xlsx` workbook export and import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExcelOptions {
    pub include_headers: bool,
    pub append: bool,
    pub header_row: usize,
    pub first_data_row: usize,
    pub last_data_row: Option<usize>,
    pub data_format: DataFormatOptions,
}

impl Default for ExcelOptions {
    fn default() -> Self {
        Self {
            include_headers: true,
            append: false,
            header_row: 1,
            first_data_row: 2,
            last_data_row: None,
            data_format: DataFormatOptions::default(),
        }
    }
}

/// Options for JSON export and import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JsonOptions {
    /// Legacy Navicat wrapper (`{"RECORDS":[...]}`) vs standard top-level array `[...]`.
    pub legacy_records_wrapper: bool,
    pub pretty: bool,
    /// Dot-separated record container path for import (empty checks root array or `RECORDS`).
    pub record_path: String,
    pub data_format: DataFormatOptions,
}

impl Default for JsonOptions {
    fn default() -> Self {
        Self {
            legacy_records_wrapper: false,
            pretty: true,
            record_path: String::new(),
            data_format: DataFormatOptions::default(),
        }
    }
}

/// Options for XML export and import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct XmlOptions {
    /// Write column values as XML attributes on `<RECORD .../>` instead of child elements.
    pub use_attributes: bool,
    pub root_tag: String,
    pub record_tag: String,
    /// On import, include XML attributes on the record element as columns alongside child tags.
    pub treat_attrs_as_fields: bool,
    pub pretty: bool,
    pub data_format: DataFormatOptions,
}

impl Default for XmlOptions {
    fn default() -> Self {
        Self {
            use_attributes: false,
            root_tag: "RECORDS".to_string(),
            record_tag: "RECORD".to_string(),
            treat_attrs_as_fields: true,
            pretty: true,
            data_format: DataFormatOptions::default(),
        }
    }
}

/// Options for HTML table export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HtmlOptions {
    pub title: Option<String>,
    pub include_headers: bool,
    pub null_marker: String,
    pub utf8_bom: bool,
    pub data_format: DataFormatOptions,
}

impl Default for HtmlOptions {
    fn default() -> Self {
        Self {
            title: None,
            include_headers: true,
            null_marker: String::new(),
            utf8_bom: false,
            data_format: DataFormatOptions::default(),
        }
    }
}

/// Options for GitHub-Flavored Markdown table export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkdownOptions {
    pub title: Option<String>,
    pub include_headers: bool,
    pub align_columns: bool,
    pub null_marker: String,
    pub data_format: DataFormatOptions,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            title: None,
            include_headers: true,
            align_columns: false,
            null_marker: "NULL".to_string(),
            data_format: DataFormatOptions::default(),
        }
    }
}

/// Options for SQL `INSERT` export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SqlInsertOptions {
    pub table_name: String,
    pub schema_name: Option<String>,
    pub include_column_list: bool,
    /// Number of value tuples grouped per `INSERT` statement (1 emits single-row `INSERT`s).
    pub batch_rows: usize,
    pub wrap_transaction: bool,
    pub include_drop: bool,
    pub extended_insert: bool,
    pub max_statement_bytes: usize,
    pub data_format: DataFormatOptions,
}

impl Default for SqlInsertOptions {
    fn default() -> Self {
        Self {
            table_name: "result".to_string(),
            schema_name: None,
            include_column_list: true,
            batch_rows: 100,
            wrap_transaction: true,
            include_drop: false,
            extended_insert: true,
            max_statement_bytes: 256 * 1024,
            data_format: DataFormatOptions::default(),
        }
    }
}

/// Per-format options passed to a [`TransferFormat`] codec.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormatOptions {
    Txt(TxtOptions),
    Csv(CsvOptions),
    Excel(ExcelOptions),
    Json(JsonOptions),
    Xml(XmlOptions),
    Html(HtmlOptions),
    Markdown(MarkdownOptions),
    SqlInsert(SqlInsertOptions),
    CustomJson(String),
}

impl FormatOptions {
    pub fn default_for(format_id: &str) -> Self {
        match format_id {
            "txt" => Self::Txt(TxtOptions::default()),
            "csv" => Self::Csv(CsvOptions::default()),
            "xlsx" => Self::Excel(ExcelOptions::default()),
            "json" => Self::Json(JsonOptions::default()),
            "xml" => Self::Xml(XmlOptions::default()),
            "html" => Self::Html(HtmlOptions::default()),
            "markdown" => Self::Markdown(MarkdownOptions::default()),
            "sql" => Self::SqlInsert(SqlInsertOptions::default()),
            _ => Self::CustomJson("{}".to_string()),
        }
    }
}

/// Dialect formatting bridge used by SQL codecs without coupling `naviduck-model` to `naviduck-sql`.
pub trait SqlSyntax: Send + Sync {
    fn quote_ident(&self, name: &str) -> String;
    fn string_literal(&self, value: &str) -> String;
    fn qualify_table(&self, schema: Option<&str>, table: &str) -> String;
    fn begin_transaction(&self) -> &'static str;
    fn commit_transaction(&self) -> &'static str {
        "COMMIT"
    }
    fn bool_literal(&self, value: bool) -> &'static str {
        if value { "TRUE" } else { "FALSE" }
    }
    /// Formats raw bytes as a SQL literal (`0x...`, `X'...'`, `'\x...'::bytea`), or `None`
    /// if the dialect cannot represent binary literals directly.
    fn blob_literal(&self, _bytes: &[u8]) -> Option<String> {
        None
    }
}

/// Outcome metrics returned by export/import codecs and script runners.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferStats {
    pub rows_written: u64,
    pub bytes_written: u64,
}

/// Strategy for writing imported rows into a target table (`F-IO-001` Step 7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportMode {
    #[default]
    Append,
    Update,
    AppendOrUpdate,
    AppendWithoutUpdate,
    Delete,
    Copy,
}

impl ImportMode {
    pub const ALL: &'static [Self] = &[
        Self::Append,
        Self::Update,
        Self::AppendOrUpdate,
        Self::AppendWithoutUpdate,
        Self::Delete,
        Self::Copy,
    ];

    pub fn requires_match_keys(self) -> bool {
        matches!(
            self,
            Self::Update | Self::AppendOrUpdate | Self::AppendWithoutUpdate | Self::Delete
        )
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::Update => "update",
            Self::AppendOrUpdate => "append_or_update",
            Self::AppendWithoutUpdate => "append_without_update",
            Self::Delete => "delete",
            Self::Copy => "copy",
        }
    }
}

/// Advanced execution switches in Import Wizard Step 7 (`441 × 222` dialog).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportAdvancedOptions {
    pub multi_query: bool,
    pub extended_insert: bool,
    pub max_statement_kb: usize,
    pub null_for_empty_string: bool,
    pub ignore_fk_checks: bool,
    pub continue_on_error: bool,
}

impl Default for ImportAdvancedOptions {
    fn default() -> Self {
        Self {
            multi_query: true,
            extended_insert: true,
            max_statement_kb: 256,
            null_for_empty_string: false,
            ignore_fk_checks: false,
            continue_on_error: false,
        }
    }
}

/// One discovered source stream (e.g. a file, Excel sheet, or XML/JSON record collection).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportSourceInfo {
    pub source_id: String,
    pub display_name: String,
    pub headers: Vec<String>,
    pub sample_rows: Vec<Vec<Option<String>>>,
    pub row_count_hint: Option<u64>,
}

/// Metadata returned when inspecting an import file prior to column mapping.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportInspection {
    pub sources: Vec<ImportSourceInfo>,
    pub available_tags: Vec<String>,
    pub detected_delimiter: Option<u8>,
    pub warnings: Vec<String>,
}

/// File/sheet -> target table mapping entry in Import Wizard Step 5.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableMapping {
    pub file_path: String,
    pub source_id: String,
    pub source_name: String,
    pub target_table: String,
    pub is_new: bool,
    pub selected: bool,
}

/// Source column -> destination column mapping entry in Import Wizard Step 6.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldMapping {
    pub source_name: String,
    pub source_index: usize,
    pub target_name: String,
    pub target_type: String,
    pub length: Option<u32>,
    pub scale: Option<u32>,
    pub nullable: bool,
    pub primary_key: bool,
    pub included: bool,
}

/// Kind of object queued in Export Wizard Step 2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportObjectKind {
    #[default]
    Table,
    View,
    SavedQuery,
}

/// Selected object in Export Wizard Step 2 and its column filter from Step 3.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSourceObject {
    pub kind: ExportObjectKind,
    pub name: String,
    pub output_filename: String,
    pub selected: bool,
    pub all_fields: bool,
    pub selected_columns: Vec<String>,
}

/// Saved Export Wizard configuration (`profiles/<conn_id>/.transfer/export/<name>.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportWizardProfileData {
    pub format_id: String,
    pub output_dir: String,
    pub same_file: bool,
    pub same_file_name: String,
    pub encoding: String,
    pub add_timestamp: bool,
    pub timestamp_format: String,
    pub continue_on_error: bool,
    pub options: FormatOptions,
    pub objects: Vec<ExportSourceObject>,
}

/// Saved Import Wizard configuration (`profiles/<conn_id>/.transfer/import/<name>.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportWizardProfileData {
    pub format_id: String,
    pub files: Vec<String>,
    pub encoding: String,
    pub options: FormatOptions,
    pub table_mappings: Vec<TableMapping>,
    pub field_mappings: Vec<(String, Vec<FieldMapping>)>,
    pub mode: ImportMode,
    pub advanced: ImportAdvancedOptions,
}

/// Top-level versioned wizard configuration file (`version: 1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransferProfile {
    Export {
        version: u32,
        data: ExportWizardProfileData,
    },
    Import {
        version: u32,
        data: ImportWizardProfileData,
    },
}

impl TransferProfile {
    pub const CURRENT_VERSION: u32 = 1;

    pub fn version(&self) -> u32 {
        match self {
            Self::Export { version, .. } | Self::Import { version, .. } => *version,
        }
    }
}

/// Live execution metrics reported by the 8-step Import Wizard (Step 8) and 5-step Export Wizard (Step 5).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportStats {
    pub tables_done: usize,
    pub tables_total: usize,
    pub added: u64,
    pub updated: u64,
    pub deleted: u64,
    pub processed: u64,
    pub errors: u64,
    pub elapsed_ms: u64,
}

/// Sink for writing encoded bytes alongside character encoding conversion incodecs.
pub type ByteSink<'a> = &'a mut dyn Write;

/// Error type shared across transfer codecs, encoding and script execution.
#[derive(Debug, Error)]
pub enum TransferError {
    #[error("operation cancelled")]
    Cancelled,
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),
    #[error("unsupported transfer operation: {0}")]
    UnsupportedFeature(String),
    #[error("invalid transfer option: {0}")]
    InvalidOption(String),
    #[error("encoding error: {0}")]
    Encoding(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl TransferError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

/// Cooperative cancellation signal checked across streaming loops.
pub type CancelFlag = AtomicBool;

impl fmt::Display for ExportScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::All => f.write_str("all"),
            Self::Selection => f.write_str("selection"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dataset() -> ExportDataset {
        ExportDataset {
            columns: vec![
                ExportColumn {
                    name: "id".into(),
                    sql_type: Some("INT".into()),
                    kind: ExportColumnKind::Integer,
                },
                ExportColumn {
                    name: "name".into(),
                    sql_type: Some("TEXT".into()),
                    kind: ExportColumnKind::Text,
                },
                ExportColumn {
                    name: "note".into(),
                    sql_type: Some("TEXT".into()),
                    kind: ExportColumnKind::Text,
                },
            ],
            rows: vec![
                vec![
                    ExportValue::Int(1),
                    ExportValue::Text("a".into()),
                    ExportValue::Null,
                ],
                vec![
                    ExportValue::Int(2),
                    ExportValue::Text("b".into()),
                    ExportValue::Text("n2".into()),
                ],
                vec![
                    ExportValue::Int(3),
                    ExportValue::Text("c".into()),
                    ExportValue::Text("n3".into()),
                ],
            ],
            selection: Some(ExportSelection {
                row_start: 1,
                row_end: 5, // intentional overshoot to verify clamping
                col_start: 1,
                col_end: 2,
            }),
            blob_placeholder_count: 0,
        }
    }

    #[test]
    fn sliced_selection_clamps_bounds_and_extracts_rectangular_range() {
        let ds = sample_dataset();
        assert_eq!(ds.row_count_for(ExportScope::All), 3);
        assert_eq!(ds.row_count_for(ExportScope::Selection), 2);

        let sliced = ds.sliced(ExportScope::Selection);
        assert_eq!(
            sliced
                .columns
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["name", "note"]
        );
        assert_eq!(
            sliced.rows,
            vec![
                vec![
                    ExportValue::Text("b".into()),
                    ExportValue::Text("n2".into())
                ],
                vec![
                    ExportValue::Text("c".into()),
                    ExportValue::Text("n3".into())
                ],
            ]
        );
    }
}
