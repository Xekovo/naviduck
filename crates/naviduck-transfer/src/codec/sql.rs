//! SQL `INSERT` script encoder (`sql` format in [`FormatRegistry`]).

use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::TransferFormat;
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportDataset, ExportValue, FormatCapabilities, FormatMeta,
    FormatOptions, SqlInsertOptions, SqlSyntax, TransferError, TransferStats,
};
use rust_i18n::t;

use crate::encoding::{EncodedWriter, TextEncoding};

use super::hex_prefixed;

pub struct SqlFormat {
    meta: FormatMeta,
}

impl SqlFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "sql".to_string(),
                name: "SQL Script File (.sql)".to_string(),
                extensions: vec!["sql".to_string()],
                capabilities: FormatCapabilities {
                    import: true,
                    export: true,
                    result_set_export: true,
                    requires_dialect: true,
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
