//! RFC 4180 CSV encoder (`csv` format in [`FormatRegistry`]).

use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::TransferFormat;
use naviduck_model::transfer::{
    ByteSink, CancelFlag, CsvOptions, ExportDataset, ExportValue, FormatCapabilities, FormatMeta,
    FormatOptions, SqlSyntax, TransferError, TransferStats,
};
use rust_i18n::t;

use crate::encoding::{EncodedWriter, TextEncoding};

use super::hex_prefixed;

pub struct CsvFormat {
    meta: FormatMeta,
}

impl CsvFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "csv".to_string(),
                name: "CSV File (.csv)".to_string(),
                extensions: vec!["csv".to_string()],
                capabilities: FormatCapabilities {
                    import: true,
                    export: true,
                    result_set_export: true,
                    requires_dialect: false,
                },
            },
        }
    }
}

impl Default for CsvFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFormat for CsvFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.csv").to_string().into()
    }

    fn export_result_set(
        &self,
        dataset: &ExportDataset,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<&dyn SqlSyntax>,
        writer: ByteSink<'_>,
        cancel: &CancelFlag,
    ) -> Result<TransferStats, TransferError> {
        let FormatOptions::Csv(opts) = options else {
            return Err(TransferError::InvalidOption(
                "CSV codec requires CsvOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        write_csv(dataset, opts, encoding, writer, cancel)
    }
}

/// Streams `dataset` as RFC 4180 CSV into `writer` with the requested `encoding`.
pub fn write_csv(
    dataset: &ExportDataset,
    opts: &CsvOptions,
    encoding: TextEncoding,
    sink: ByteSink<'_>,
    cancel: &CancelFlag,
) -> Result<TransferStats, TransferError> {
    if dataset.columns.is_empty() {
        return Err(TransferError::InvalidOption(
            "cannot export result set with no columns".into(),
        ));
    }
    let delim = opts.delimiter as char;
    let eol = opts.line_ending.as_str();
    let mut enc = EncodedWriter::new(encoding, sink, opts.utf8_bom);
    let mut line = String::with_capacity(256);

    if opts.include_headers {
        line.clear();
        for (idx, col) in dataset.columns.iter().enumerate() {
            if idx > 0 {
                line.push(delim);
            }
            push_csv_cell(&mut line, &col.name, opts);
        }
        line.push_str(eol);
        enc.write_str(&line)?;
    }

    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        line.clear();
        for col_idx in 0..dataset.columns.len() {
            if col_idx > 0 {
                line.push(delim);
            }
            match row.get(col_idx).unwrap_or(&ExportValue::Null) {
                ExportValue::Null => push_csv_cell(&mut line, &opts.null_marker, opts),
                ExportValue::Text(s) | ExportValue::Numeric(s) => push_csv_cell(&mut line, s, opts),
                ExportValue::Int(n) => push_csv_cell(&mut line, &n.to_string(), opts),
                ExportValue::Bool(b) => {
                    push_csv_cell(&mut line, if *b { "true" } else { "false" }, opts);
                }
                ExportValue::Bytes(b) => push_csv_cell(&mut line, &hex_prefixed(b), opts),
            }
        }
        line.push_str(eol);
        enc.write_str(&line)?;
        rows_written += 1;
    }

    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

fn push_csv_cell(out: &mut String, cell: &str, opts: &CsvOptions) {
    let delim = opts.delimiter as char;
    let Some(q) = opts.quote.map(char::from) else {
        out.push_str(cell);
        return;
    };
    let needs_quote = cell.contains([delim, q, '\n', '\r']);
    if !needs_quote {
        out.push_str(cell);
        return;
    }
    out.push(q);
    for ch in cell.chars() {
        if ch == q {
            out.push(q);
        }
        out.push(ch);
    }
    out.push(q);
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{ExportColumn, ExportColumnKind, LineEnding};

    #[test]
    fn writes_rfc4180_csv_with_quotes_bom_and_crlf() {
        let ds = ExportDataset {
            columns: vec![
                ExportColumn {
                    name: "id".into(),
                    sql_type: None,
                    kind: ExportColumnKind::Integer,
                },
                ExportColumn {
                    name: "note".into(),
                    sql_type: None,
                    kind: ExportColumnKind::Text,
                },
            ],
            rows: vec![
                vec![ExportValue::Int(1), ExportValue::Text("a, \"b\"\nc".into())],
                vec![ExportValue::Int(2), ExportValue::Null],
            ],
            selection: None,
            blob_placeholder_count: 0,
        };
        let opts = CsvOptions {
            line_ending: LineEnding::Crlf,
            null_marker: "NULL".into(),
            utf8_bom: true,
            ..Default::default()
        };
        let mut out = Vec::new();
        let cancel = CancelFlag::new(false);
        let stats = write_csv(&ds, &opts, TextEncoding::Utf8, &mut out, &cancel).unwrap();
        assert_eq!(stats.rows_written, 2);
        assert_eq!(
            out,
            b"\xEF\xBB\xBFid,note\r\n1,\"a, \"\"b\"\"\nc\"\r\n2,NULL\r\n"
        );
    }

    #[test]
    fn cancel_stops_csv_export() {
        let ds = ExportDataset {
            columns: vec![ExportColumn {
                name: "x".into(),
                sql_type: None,
                kind: ExportColumnKind::Integer,
            }],
            rows: vec![vec![ExportValue::Int(1)]],
            selection: None,
            blob_placeholder_count: 0,
        };
        let mut out = Vec::new();
        let cancel = CancelFlag::new(true);
        let err = write_csv(
            &ds,
            &CsvOptions::default(),
            TextEncoding::Utf8,
            &mut out,
            &cancel,
        )
        .unwrap_err();
        assert!(err.is_cancelled());
    }
}
