//! GitHub-Flavored Markdown table format codec (`markdown` format in [`FormatRegistry`],
//! `F-IO-002` / `F-IO-003`).

use std::path::Path;
use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportColumn, ExportColumnKind, ExportDataset, ExportValue,
    FormatCapabilities, FormatMeta, FormatOptions, MarkdownOptions, SqlSyntax, TransferError,
    TransferStats,
};
use rust_i18n::t;

use crate::encoding::{EncodedSink, EncodedWriter, TextEncoding};

use super::value_format::{ExportWriteDest, format_export_value, open_text_export_sink};

pub struct MarkdownFormat {
    meta: FormatMeta,
}

impl MarkdownFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "markdown".to_string(),
                api_version: 1,
                name: "Markdown Table (.md)".to_string(),
                extensions: vec!["md".to_string(), "markdown".to_string()],
                capabilities: FormatCapabilities {
                    import: false,
                    export: true,
                    result_set_export: true,
                    requires_dialect: false,
                    multi_object_same_file: false,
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

impl Default for MarkdownFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFormat for MarkdownFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.markdown").to_string().into()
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
        let FormatOptions::Markdown(opts) = options else {
            return Err(TransferError::InvalidOption(
                "Markdown codec requires MarkdownOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        write_markdown_dataset(dataset, opts, encoding, writer, cancel)
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::Markdown(opts) = options else {
            return Err(TransferError::InvalidOption(
                "Markdown codec requires MarkdownOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        Ok(Box::new(MarkdownStreamExporter::open(
            target_path,
            opts.clone(),
            encoding,
        )?))
    }
}

pub fn write_markdown_dataset(
    dataset: &ExportDataset,
    opts: &MarkdownOptions,
    encoding: TextEncoding,
    sink: ByteSink<'_>,
    cancel: &CancelFlag,
) -> Result<TransferStats, TransferError> {
    if dataset.columns.is_empty() {
        return Err(TransferError::InvalidOption(
            "cannot export result set with no columns".into(),
        ));
    }
    let mut enc = EncodedWriter::new(encoding, sink, false);
    enc.write_str(&markdown_header(&dataset.columns, opts))?;

    let mut line = String::with_capacity(256);
    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        format_markdown_row(&mut line, row, dataset.columns.len(), opts);
        enc.write_str(&line)?;
        rows_written += 1;
    }

    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

struct MarkdownStreamExporter {
    sink: Option<EncodedSink<ExportWriteDest>>,
    opts: MarkdownOptions,
    col_count: usize,
    wrote_header: bool,
    rows_written: u64,
    line_buf: String,
}

impl MarkdownStreamExporter {
    fn open(
        target_path: &Path,
        opts: MarkdownOptions,
        encoding: TextEncoding,
    ) -> Result<Self, TransferError> {
        let (sink, _) = open_text_export_sink(target_path, encoding, false, false)?;
        Ok(Self {
            sink: Some(sink),
            opts,
            col_count: 0,
            wrote_header: false,
            rows_written: 0,
            line_buf: String::with_capacity(256),
        })
    }
}

impl StreamExporter for MarkdownStreamExporter {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        if columns.is_empty() {
            return Err(TransferError::InvalidOption(
                "cannot export object with no columns".into(),
            ));
        }
        self.col_count = columns.len();
        if !self.wrote_header {
            let mut opts = self.opts.clone();
            if opts.title.is_none() && !name.is_empty() {
                opts.title = Some(name.to_string());
            }
            self.sink
                .as_mut()
                .expect("sink present")
                .write_str(&markdown_header(columns, &opts))?;
            self.wrote_header = true;
        }
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        let mut count = 0u64;
        for row in rows {
            format_markdown_row(&mut self.line_buf, row, self.col_count, &self.opts);
            sink.write_str(&self.line_buf)?;
            count += 1;
        }
        self.rows_written += count;
        Ok(count)
    }

    fn finish(mut self: Box<Self>) -> Result<TransferStats, TransferError> {
        let sink = self.sink.take().expect("sink present");
        let (dest, bytes_written) = sink.flush_and_into_inner()?;
        dest.commit()?;
        Ok(TransferStats {
            rows_written: self.rows_written,
            bytes_written,
        })
    }
}

fn markdown_header(columns: &[ExportColumn], opts: &MarkdownOptions) -> String {
    let mut out = String::with_capacity(256);
    if let Some(title) = opts.title.as_deref().filter(|s| !s.is_empty()) {
        out.push_str("### ");
        out.push_str(title);
        out.push_str("\n\n");
    }
    out.push('|');
    for (idx, col) in columns.iter().enumerate() {
        out.push(' ');
        if opts.include_headers {
            push_md_escaped(&mut out, &col.name);
        } else {
            out.push_str(&format!("col_{}", idx + 1));
        }
        out.push_str(" |");
    }
    out.push('\n');
    out.push('|');
    for col in columns {
        let sep = if opts.align_columns
            && matches!(col.kind, ExportColumnKind::Integer | ExportColumnKind::Real)
        {
            " ---: |"
        } else {
            " --- |"
        };
        out.push_str(sep);
    }
    out.push('\n');
    out
}

fn format_markdown_row(
    out: &mut String,
    row: &[ExportValue],
    col_count: usize,
    opts: &MarkdownOptions,
) {
    out.clear();
    out.push('|');
    for col_idx in 0..col_count {
        let val = row.get(col_idx).unwrap_or(&ExportValue::Null);
        let text = format_export_value(val, &opts.data_format, &opts.null_marker);
        out.push(' ');
        push_md_escaped(out, &text);
        out.push_str(" |");
    }
    out.push('\n');
}

fn push_md_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '|' => out.push_str("\\|"),
            '\r' => {}
            '\n' => out.push_str("<br>"),
            _ => out.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{ExportColumn, ExportColumnKind};

    #[test]
    fn markdown_escapes_pipes_and_aligns_numeric_columns() {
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
            rows: vec![vec![
                ExportValue::Int(42),
                ExportValue::Text("a|b\nc".into()),
            ]],
            selection: None,
            blob_placeholder_count: 0,
        };
        let opts = MarkdownOptions {
            align_columns: true,
            ..Default::default()
        };
        let mut out = Vec::new();
        let cancel = CancelFlag::new(false);
        write_markdown_dataset(&ds, &opts, TextEncoding::Utf8, &mut out, &cancel).unwrap();
        let md = String::from_utf8(out).unwrap();
        assert_eq!(md, "| id | note |\n| ---: | --- |\n| 42 | a\\|b<br>c |\n");
    }
}
