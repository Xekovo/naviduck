//! SQL `INSERT` script encoder (`sql` format in [`FormatRegistry`]).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportColumn, ExportDataset, ExportValue, FormatCapabilities, FormatMeta,
    FormatOptions, SqlInsertOptions, SqlSyntax, TransferError, TransferStats,
};
use rust_i18n::t;

use crate::encoding::{EncodedSink, EncodedWriter, TextEncoding};

use super::hex_prefixed;
use super::value_format::{ExportWriteDest, open_text_export_sink};

pub struct SqlFormat {
    meta: FormatMeta,
}

impl SqlFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "sql".to_string(),
                api_version: 1,
                name: "SQL Script File (.sql)".to_string(),
                extensions: vec!["sql".to_string()],
                capabilities: FormatCapabilities {
                    import: false,
                    export: true,
                    result_set_export: true,
                    requires_dialect: true,
                    multi_object_same_file: true,
                    supports_append: false,
                    supports_encoding: true,
                    supports_fixed_width: false,
                    supports_tagged_records: false,
                    supports_sheet_selection: false,
                },
            },
        }
    }
}

impl Default for SqlFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFormat for SqlFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.sql").to_string().into()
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
        let FormatOptions::SqlInsert(opts) = options else {
            return Err(TransferError::InvalidOption(
                "SQL codec requires SqlInsertOptions".into(),
            ));
        };
        let Some(syntax) = sql_syntax else {
            return Err(TransferError::UnsupportedFeature(
                "SQL export requires a relational SQL dialect".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        write_sql_inserts(dataset, opts, encoding, syntax, writer, cancel)
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        sql_syntax: Option<Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::SqlInsert(opts) = options else {
            return Err(TransferError::InvalidOption(
                "SQL codec requires SqlInsertOptions".into(),
            ));
        };
        let Some(syntax) = sql_syntax else {
            return Err(TransferError::UnsupportedFeature(
                "SQL export requires a relational SQL dialect".into(),
            ));
        };
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        let encoding = TextEncoding::from_label(encoding_label)?;
        Ok(Box::new(SqlStreamExporter::open(
            target_path,
            opts.clone(),
            encoding,
            syntax,
        )?))
    }
}

struct SqlStreamExporter {
    sink: Option<EncodedSink<ExportWriteDest>>,
    opts: SqlInsertOptions,
    syntax: Arc<dyn SqlSyntax>,
    target: String,
    col_list: String,
    col_count: usize,
    rows_written: u64,
    stmt_buf: String,
    in_batch: usize,
    in_object_tx: bool,
}

impl SqlStreamExporter {
    fn open(
        target_path: &Path,
        opts: SqlInsertOptions,
        encoding: TextEncoding,
        syntax: Arc<dyn SqlSyntax>,
    ) -> Result<Self, TransferError> {
        let (sink, _) = open_text_export_sink(target_path, encoding, false, false)?;
        Ok(Self {
            sink: Some(sink),
            opts,
            syntax,
            target: String::new(),
            col_list: String::new(),
            col_count: 0,
            rows_written: 0,
            stmt_buf: String::with_capacity(1024),
            in_batch: 0,
            in_object_tx: false,
        })
    }

    fn flush_stmt(&mut self) -> Result<(), TransferError> {
        if self.in_batch > 0 {
            self.stmt_buf.push_str(";\n");
            self.sink
                .as_mut()
                .expect("sink present")
                .write_str(&self.stmt_buf)?;
            self.stmt_buf.clear();
            self.in_batch = 0;
        }
        Ok(())
    }
}

impl StreamExporter for SqlStreamExporter {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        if columns.is_empty() {
            return Err(TransferError::InvalidOption(
                "cannot export object with no columns".into(),
            ));
        }
        self.flush_stmt()?;
        let table_name = if !name.trim().is_empty() {
            name.trim()
        } else if !self.opts.table_name.trim().is_empty() {
            self.opts.table_name.trim()
        } else {
            "result"
        };
        self.target = self
            .syntax
            .qualify_table(self.opts.schema_name.as_deref(), table_name);
        self.col_count = columns.len();
        self.col_list = if self.opts.include_column_list {
            let cols: Vec<String> = columns
                .iter()
                .map(|c| self.syntax.quote_ident(&c.name))
                .collect();
            format!(" ({})", cols.join(", "))
        } else {
            String::new()
        };
        self.in_object_tx = false;
        if self.opts.wrap_transaction {
            self.sink
                .as_mut()
                .expect("sink present")
                .write_str(&format!("{};\n", self.syntax.begin_transaction()))?;
            self.in_object_tx = true;
        }
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let batch_cap = if self.opts.extended_insert {
            self.opts.batch_rows.max(1)
        } else {
            1
        };
        let max_bytes = if self.opts.extended_insert && self.opts.max_statement_bytes > 0 {
            self.opts.max_statement_bytes
        } else {
            usize::MAX
        };
        let mut count = 0u64;
        for row in rows {
            if self.in_batch == 0 {
                self.stmt_buf.clear();
                self.stmt_buf.push_str("INSERT INTO ");
                self.stmt_buf.push_str(&self.target);
                self.stmt_buf.push_str(&self.col_list);
                self.stmt_buf.push_str(" VALUES ");
            } else {
                self.stmt_buf.push_str(",\n  ");
            }
            self.stmt_buf.push('(');
            for col_idx in 0..self.col_count {
                if col_idx > 0 {
                    self.stmt_buf.push_str(", ");
                }
                let literal = sql_value_literal(
                    row.get(col_idx).unwrap_or(&ExportValue::Null),
                    self.syntax.as_ref(),
                );
                self.stmt_buf.push_str(&literal);
            }
            self.stmt_buf.push(')');
            self.in_batch += 1;
            count += 1;
            if self.in_batch >= batch_cap || self.stmt_buf.len() >= max_bytes {
                self.flush_stmt()?;
            }
        }
        self.rows_written += count;
        Ok(count)
    }

    fn end_object(&mut self) -> Result<(), TransferError> {
        self.flush_stmt()?;
        if self.in_object_tx {
            self.sink
                .as_mut()
                .expect("sink present")
                .write_str(&format!("{};\n", self.syntax.commit_transaction()))?;
            self.in_object_tx = false;
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<TransferStats, TransferError> {
        self.end_object()?;
        let sink = self.sink.take().expect("sink present");
        let (dest, bytes_written) = sink.flush_and_into_inner()?;
        dest.commit()?;
        Ok(TransferStats {
            rows_written: self.rows_written,
            bytes_written,
        })
    }
}

fn sql_value_literal(value: &ExportValue, syntax: &dyn SqlSyntax) -> String {
    match value {
        ExportValue::Null => "NULL".to_string(),
        ExportValue::Int(n) => n.to_string(),
        ExportValue::Numeric(s) if is_plain_sql_number(s) => s.trim().to_string(),
        ExportValue::Numeric(s) | ExportValue::Text(s) => syntax.string_literal(s),
        ExportValue::Bool(b) => syntax.bool_literal(*b).to_string(),
        ExportValue::Bytes(bytes) => syntax
            .blob_literal(bytes)
            .unwrap_or_else(|| syntax.string_literal(&hex_prefixed(bytes))),
    }
}

/// Streams `dataset` as batched `INSERT INTO ... VALUES ...` SQL statements.
pub fn write_sql_inserts(
    dataset: &ExportDataset,
    opts: &SqlInsertOptions,
    encoding: TextEncoding,
    syntax: &dyn SqlSyntax,
    sink: ByteSink<'_>,
    cancel: &CancelFlag,
) -> Result<TransferStats, TransferError> {
    if dataset.columns.is_empty() {
        return Err(TransferError::InvalidOption(
            "cannot export result set with no columns".into(),
        ));
    }
    let table_name = opts.table_name.trim();
    let table_name = if table_name.is_empty() {
        "result"
    } else {
        table_name
    };
    let target = syntax.qualify_table(opts.schema_name.as_deref(), table_name);
    let col_list = if opts.include_column_list {
        let cols: Vec<String> = dataset
            .columns
            .iter()
            .map(|c| syntax.quote_ident(&c.name))
            .collect();
        format!(" ({})", cols.join(", "))
    } else {
        String::new()
    };
    let batch_size = opts.batch_rows.max(1);
    let mut enc = EncodedWriter::new(encoding, sink, false);

    if opts.wrap_transaction && !dataset.rows.is_empty() {
        enc.write_str(syntax.begin_transaction())?;
        enc.write_str(";\n")?;
    }

    let mut rows_written = 0u64;
    let mut in_batch = 0usize;
    let mut stmt = String::with_capacity(512);
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        if in_batch == 0 {
            stmt.clear();
            stmt.push_str("INSERT INTO ");
            stmt.push_str(&target);
            stmt.push_str(&col_list);
            stmt.push_str(" VALUES ");
        } else {
            stmt.push_str(",\n  ");
        }
        stmt.push('(');
        for col_idx in 0..dataset.columns.len() {
            if col_idx > 0 {
                stmt.push_str(", ");
            }
            let literal = match row.get(col_idx).unwrap_or(&ExportValue::Null) {
                ExportValue::Null => "NULL".to_string(),
                ExportValue::Int(n) => n.to_string(),
                ExportValue::Numeric(s) if is_plain_sql_number(s) => s.trim().to_string(),
                ExportValue::Numeric(s) | ExportValue::Text(s) => syntax.string_literal(s),
                ExportValue::Bool(b) => syntax.bool_literal(*b).to_string(),
                ExportValue::Bytes(bytes) => syntax
                    .blob_literal(bytes)
                    .unwrap_or_else(|| syntax.string_literal(&hex_prefixed(bytes))),
            };
            stmt.push_str(&literal);
        }
        stmt.push(')');
        in_batch += 1;
        rows_written += 1;

        if in_batch >= batch_size {
            stmt.push_str(";\n");
            enc.write_str(&stmt)?;
            in_batch = 0;
        }
    }
    if in_batch > 0 {
        stmt.push_str(";\n");
        enc.write_str(&stmt)?;
    }

    if opts.wrap_transaction && !dataset.rows.is_empty() {
        enc.write_str(syntax.commit_transaction())?;
        enc.write_str(";\n")?;
    }

    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

/// Validates that `s` is a safe decimal/integer/scientific numeric literal without SQL injection characters.
pub fn is_plain_sql_number(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    if matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    if i >= bytes.len() {
        return false;
    }
    let mut saw_digit = false;
    let mut saw_dot = false;
    let mut saw_exp = false;
    let mut exp_digits = false;
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => {
                if saw_exp {
                    exp_digits = true;
                } else {
                    saw_digit = true;
                }
            }
            b'.' if !saw_dot && !saw_exp => saw_dot = true,
            b'e' | b'E' if saw_digit && !saw_exp => {
                saw_exp = true;
                if i + 1 < bytes.len() && matches!(bytes[i + 1], b'+' | b'-') {
                    i += 1;
                }
            }
            _ => return false,
        }
        i += 1;
    }
    saw_digit && (!saw_exp || exp_digits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::DialectSqlSyntax;
    use naviduck_model::transfer::{ExportColumn, ExportColumnKind};
    use naviduck_postgres::PostgresDialect;

    #[test]
    fn formats_typed_sql_inserts_via_dialect_without_sql_injection() {
        let ds = ExportDataset {
            columns: vec![
                ExportColumn {
                    name: "id".into(),
                    sql_type: Some("INTEGER".into()),
                    kind: ExportColumnKind::Integer,
                },
                ExportColumn {
                    name: "bio".into(),
                    sql_type: Some("TEXT".into()),
                    kind: ExportColumnKind::Text,
                },
                ExportColumn {
                    name: "raw".into(),
                    sql_type: Some("BYTEA".into()),
                    kind: ExportColumnKind::Binary,
                },
            ],
            rows: vec![
                vec![
                    ExportValue::Int(1),
                    ExportValue::Text("O'Reilly".into()),
                    ExportValue::Bytes(vec![0xDE, 0xAD]),
                ],
                vec![
                    ExportValue::Int(2),
                    ExportValue::Null,
                    ExportValue::Numeric("3.14".into()),
                ],
            ],
            selection: None,
            blob_placeholder_count: 0,
        };
        let opts = SqlInsertOptions {
            table_name: "users".into(),
            schema_name: Some("public".into()),
            batch_rows: 10,
            ..Default::default()
        };
        let syntax = DialectSqlSyntax {
            dialect: &PostgresDialect,
            connection_scope: None,
        };
        let mut out = Vec::new();
        let cancel = CancelFlag::new(false);
        write_sql_inserts(&ds, &opts, TextEncoding::Utf8, &syntax, &mut out, &cancel).unwrap();
        let sql = String::from_utf8(out).unwrap();
        assert_eq!(
            sql,
            "BEGIN;\n\
             INSERT INTO \"public\".\"users\" (\"id\", \"bio\", \"raw\") VALUES (1, 'O''Reilly', '\\xDEAD'::bytea),\n  \
             (2, NULL, 3.14);\n\
             COMMIT;\n"
        );
    }

    #[test]
    fn rejects_sql_export_when_no_dialect_present() {
        let fmt = SqlFormat::new();
        assert!(!fmt.supports_result_set_export(false));
        let mut out = Vec::new();
        let err = fmt
            .export_result_set(
                &ExportDataset::default(),
                &FormatOptions::SqlInsert(SqlInsertOptions::default()),
                "UTF-8",
                None,
                &mut out,
                &CancelFlag::new(false),
            )
            .unwrap_err();
        assert!(matches!(err, TransferError::UnsupportedFeature(_)));
    }
}
