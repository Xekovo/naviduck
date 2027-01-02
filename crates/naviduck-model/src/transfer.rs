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

/// One lossless page of query rows returned by `Relational::read_export_query`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportQueryPage {
    pub columns: Vec<ExportColumn>,
    pub rows: Vec<Vec<ExportValue>>,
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
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub schema: Option<String>,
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
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub schema: Option<String>,
    pub format_id: String,
    pub files: Vec<String>,
    pub encoding: String,
    pub options: FormatOptions,
    pub table_mappings: Vec<TableMapping>,
    pub field_mappings: Vec<(String, Vec<FieldMapping>)>,
    pub mode: ImportMode,
    pub advanced: ImportAdvancedOptions,
}

/// Saved relational endpoint reference (zero credentials).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EndpointProfileRef {
    pub connection_id: String,
    pub connection_name_snapshot: String,
    pub database: String,
    pub schema: Option<String>,
}

/// Case conversion applied to transferred target object names (`F-XFER-001`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectNameCase {
    #[default]
    Lower,
    Upper,
}

/// Target SQL dialect selection when Data Transfer writes to a `.sql` file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DialectChoice {
    #[default]
    SameAsSource,
    Custom {
        dialect_key: String,
    },
}

/// Target endpoint configuration for Data Transfer (`F-XFER-001`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransferTargetConfig {
    Connection(EndpointProfileRef),
    SqlFile {
        path: String,
        encoding: String,
        #[serde(default)]
        dialect_choice: DialectChoice,
    },
}

impl Default for TransferTargetConfig {
    fn default() -> Self {
        Self::Connection(EndpointProfileRef::default())
    }
}

/// Advanced options dialog state for Data Transfer (`DataTransferOptionModule`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferAdvancedOptions {
    // Table Options
    pub create_tables: bool,
    pub include_indexes: bool,
    pub include_foreign_keys: bool,
    pub include_uniques: bool,
    pub include_rules: bool,
    pub include_checks: bool,
    pub include_engine: bool,
    pub include_charset: bool,
    pub include_auto_increment: bool,
    pub include_other_table_options: bool,
    pub include_triggers: bool,
    pub include_excludes: bool,
    pub include_storage: bool,
    pub convert_object_name: bool,
    pub name_case: ObjectNameCase,
    // Record Options
    pub create_records: bool,
    pub ignore_lob: bool,
    pub lock_target_tables: bool,
    pub use_transaction: bool,
    pub multi_insert_batch: bool,
    pub use_complete_insert: bool,
    pub use_extended_insert: bool,
    pub max_statement_kb: usize,
    pub use_delayed_insert: bool,
    pub use_ignore_insert: bool,
    pub use_replace_insert: bool,
    pub blob_hex_format: bool,
    // Other Options
    pub continue_on_error: bool,
    pub lock_source_tables: bool,
    pub create_target_db_schema: bool,
    pub use_show_create_ddl: bool,
    pub include_definers: bool,
    pub use_single_transaction: bool,
    pub drop_before_create: bool,
    pub drop_cascade: bool,
    pub empty_target_before_insert: bool,
    pub include_source_schema: bool,
    pub include_owners: bool,
}

impl Default for TransferAdvancedOptions {
    fn default() -> Self {
        Self {
            create_tables: true,
            include_indexes: true,
            include_foreign_keys: true,
            include_uniques: true,
            include_rules: false,
            include_checks: true,
            include_engine: true,
            include_charset: true,
            include_auto_increment: true,
            include_other_table_options: false,
            include_triggers: false,
            include_excludes: true,
            include_storage: false,
            convert_object_name: false,
            name_case: ObjectNameCase::Lower,
            create_records: true,
            ignore_lob: false,
            lock_target_tables: false,
            use_transaction: true,
            multi_insert_batch: true,
            use_complete_insert: true,
            use_extended_insert: true,
            max_statement_kb: 256,
            use_delayed_insert: false,
            use_ignore_insert: false,
            use_replace_insert: false,
            blob_hex_format: true,
            continue_on_error: false,
            lock_source_tables: false,
            create_target_db_schema: false,
            use_show_create_ddl: false,
            include_definers: false,
            use_single_transaction: false,
            drop_before_create: false,
            drop_cascade: false,
            empty_target_before_insert: false,
            include_source_schema: false,
            include_owners: false,
        }
    }
}

/// Which source objects are selected in Data Transfer Step 2 (`(*)` vs `(k/n)`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SelectionSpec {
    AllMatching,
    Explicit {
        selected: std::collections::BTreeSet<String>,
    },
}

impl Default for SelectionSpec {
    fn default() -> Self {
        Self::Explicit {
            selected: std::collections::BTreeSet::new(),
        }
    }
}

/// Per-column mapping in Data Transfer Step 2 custom field mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldMapItem {
    pub source_name: String,
    pub target_name: String,
    pub type_name: String,
    pub included: bool,
}

/// Row range mode in Data Transfer Step 2 Advanced mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordRangeMode {
    #[default]
    AllRows,
    BatchRows {
        rows: u64,
    },
    CustomRecordsets {
        filters: Vec<String>,
        use_transaction_per_recordset: bool,
    },
}

/// Per-object transfer mode configuration in Data Transfer Step 2.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ObjectTransferMode {
    pub is_advanced: bool,
    pub target_name: String,
    pub target_name_overridden: bool,
    pub custom_fields: Option<Vec<FieldMapItem>>,
    pub range: RecordRangeMode,
    pub transfer_as_table: bool,
}

/// Saved Data Transfer configuration (`profiles/<conn_id>/.transfer/data-transfer/<name>.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataTransferProfileData {
    pub source: EndpointProfileRef,
    pub target: TransferTargetConfig,
    pub advanced: TransferAdvancedOptions,
    pub selection: SelectionSpec,
    pub object_modes: std::collections::BTreeMap<String, ObjectTransferMode>,
}

/// Data Synchronization Step 1 comparison options (`DataSynchronizationOptionModule`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataSyncCompareOptions {
    pub insert: bool,
    pub delete: bool,
    pub update: bool,
}

impl Default for DataSyncCompareOptions {
    fn default() -> Self {
        Self {
            insert: true,
            delete: true,
            update: true,
        }
    }
}

/// Data Synchronization Step 4 deployment options (`DataSynchronizationDeploymentOptionModule`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataSyncDeployOptions {
    pub use_transaction: bool,
    pub continue_on_error: bool,
    pub batch_multiple: bool,
    pub log_queries: bool,
}

impl Default for DataSyncDeployOptions {
    fn default() -> Self {
        Self {
            use_transaction: true,
            continue_on_error: false,
            batch_multiple: false,
            log_queries: false,
        }
    }
}

/// Saved per-table mapping in Data Synchronization (`F-XFER-002`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataSyncTableMappingProfile {
    pub source_table: String,
    pub target_table: String,
    pub enabled: bool,
    pub key_pairs: Vec<(String, String)>,
    pub field_pairs: Vec<(String, String)>,
}

/// Saved Data Synchronization configuration (`profiles/<conn_id>/.transfer/data-sync/<name>.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataSyncProfileData {
    pub source: EndpointProfileRef,
    pub target: EndpointProfileRef,
    pub options: DataSyncCompareOptions,
    pub deploy_options: DataSyncDeployOptions,
    pub show_identical_tables: bool,
    pub table_mappings: Vec<DataSyncTableMappingProfile>,
}

/// Identifier case sensitivity policy for Structure Synchronization (`F-XFER-003`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentifierCase {
    #[default]
    ServerDefault,
    Respect,
    Ignore,
}

/// Structure Synchronization Step 1 comparison options (`StructureSynchronizationOptionModule`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StructureCompareOptions {
    pub tables: bool,
    pub primary_keys: bool,
    pub foreign_keys: bool,
    pub indexes: bool,
    pub excludes: bool,
    pub uniques: bool,
    pub checks: bool,
    pub charset: bool,
    pub auto_increment: bool,
    pub partitions: bool,
    pub table_options: bool,
    pub views: bool,
    pub functions: bool,
    pub sequences: bool,
    pub triggers: bool,
    pub events: bool,
    pub storage: bool,
    pub rules: bool,
    pub definer: bool,
    pub use_cascade: bool,
    pub sequence_last_value: bool,
    pub identifier_case: IdentifierCase,
}

impl Default for StructureCompareOptions {
    fn default() -> Self {
        Self {
            tables: true,
            primary_keys: true,
            foreign_keys: true,
            indexes: true,
            excludes: true,
            uniques: true,
            checks: true,
            charset: true,
            auto_increment: true,
            partitions: true,
            table_options: true,
            views: true,
            functions: true,
            sequences: true,
            triggers: true,
            events: true,
            storage: true,
            rules: false,
            definer: false,
            use_cascade: false,
            sequence_last_value: false,
            identifier_case: IdentifierCase::ServerDefault,
        }
    }
}

/// Structure Synchronization Step 3 deployment options (`StructureSynchronizationDeploymentOptionModule`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StructureDeployOptions {
    pub continue_on_error: bool,
    pub log_queries: bool,
}

/// Saved Structure Synchronization configuration (`profiles/<conn_id>/.transfer/structure-sync/<name>.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StructureSyncProfileData {
    pub source: EndpointProfileRef,
    pub target: EndpointProfileRef,
    pub options: StructureCompareOptions,
    pub deploy_options: StructureDeployOptions,
}

/// Scope selected in Data Dictionary Wizard Step 1 (`F-TOOL-004`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictionaryScopeSelection {
    pub connection_id: String,
    pub database: String,
    pub schema: Option<String>,
}

/// Ordered object item selected in Data Dictionary Wizard Step 2 (`F-TOOL-004`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictionaryObjectSelection {
    pub connection_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub kind: String,
    pub name: String,
}

/// Saved Data Dictionary Wizard configuration (`profiles/<conn_id>/.transfer/data-dictionary/<name>.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataDictionaryWizardProfileData {
    pub scopes: Vec<DictionaryScopeSelection>,
    pub objects: Vec<DictionaryObjectSelection>,
    pub config: serde_json::Value,
    pub output_path: String,
    pub append_timestamp: bool,
    pub overwrite_existing: bool,
    pub continue_on_error: bool,
}

/// Qualified database object key inside a backup profile selection.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BackupObjectKey {
    pub kind: crate::object::ObjectKind,
    pub name: String,
}

/// Which catalog objects are included in a built-in backup profile.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum BackupSelectionMode {
    #[default]
    All,
    Explicit {
        objects: Vec<BackupObjectKey>,
    },
}

/// Versioned profile payload for built-in backups (`F-AUTO-003`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupProfileData {
    pub connection_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub comment: String,
    pub selection: BackupSelectionMode,
    pub lock_all_tables: bool,
    pub single_transaction: bool,
    pub use_specified_file_name: bool,
    pub file_name: String,
    pub compress: bool,
    pub encrypt: bool,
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
    DataTransfer {
        version: u32,
        data: DataTransferProfileData,
    },
    DataSync {
        version: u32,
        data: DataSyncProfileData,
    },
    StructureSync {
        version: u32,
        data: StructureSyncProfileData,
    },
    DataDictionary {
        version: u32,
        data: DataDictionaryWizardProfileData,
    },
    Backup {
        version: u32,
        data: BackupProfileData,
    },
    DataGeneration {
        version: u32,
        data: crate::datagen::DataGenerationProfileData,
    },
}

impl TransferProfile {
    pub const CURRENT_VERSION: u32 = 1;

    pub fn version(&self) -> u32 {
        match self {
            Self::Export { version, .. }
            | Self::Import { version, .. }
            | Self::DataTransfer { version, .. }
            | Self::DataSync { version, .. }
            | Self::StructureSync { version, .. }
            | Self::DataDictionary { version, .. }
            | Self::Backup { version, .. }
            | Self::DataGeneration { version, .. } => *version,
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
