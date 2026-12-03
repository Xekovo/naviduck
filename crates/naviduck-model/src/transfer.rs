//! Pure domain types for data import, export and SQL script execution (`F-QRY-015`,
//! `F-IO-003`, `F-IO-004`). Kept independent of GPUI and database drivers.

use std::fmt;
use std::io::Write;
use std::sync::atomic::AtomicBool;

use thiserror::Error;

/// Stable format identifier in `FormatRegistry` (for example `"csv"`, `"sql"`, `"plugin/foo"`).
pub type FormatId = String;

/// What a transfer format supports in menus and wizards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatCapabilities {
    /// Can read structured rows from a file during import.
    pub import: bool,
    /// Can write table/object rows to a file during batch export.
    pub export: bool,
    /// Can export a query or table-viewer result grid (`F-IO-003`).
    pub result_set_export: bool,
    /// Requires a SQL dialect (true for SQL `INSERT`; rejected for NoSQL grids).
    pub requires_dialect: bool,
}

/// Metadata describing a registered transfer format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatMeta {
    pub id: FormatId,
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
        }
    }
}

/// Options for RFC 4180 CSV export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsvOptions {
    pub delimiter: u8,
    pub quote: Option<u8>,
    pub line_ending: LineEnding,
    pub include_headers: bool,
    pub null_marker: String,
    pub utf8_bom: bool,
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
        }
    }
}

/// Options for SQL `INSERT` export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SqlInsertOptions {
    pub table_name: String,
    pub schema_name: Option<String>,
    pub include_column_list: bool,
    /// Number of value tuples grouped per `INSERT` statement (1 emits single-row `INSERT`s).
    pub batch_rows: usize,
    pub wrap_transaction: bool,
}

impl Default for SqlInsertOptions {
    fn default() -> Self {
        Self {
            table_name: "result".to_string(),
            schema_name: None,
            include_column_list: true,
            batch_rows: 100,
            wrap_transaction: true,
        }
    }
}

/// Per-format export options passed to a [`TransferFormat`] codec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatOptions {
    Csv(CsvOptions),
    SqlInsert(SqlInsertOptions),
    CustomJson(String),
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
