//! HTML table format codec (`html` format in [`FormatRegistry`], `F-IO-002` / `F-IO-003`).

use std::path::Path;
use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportColumn, ExportDataset, ExportValue, FormatCapabilities, FormatMeta,
    FormatOptions, HtmlOptions, SqlSyntax, TransferError, TransferStats,
};
use rust_i18n::t;

use crate::encoding::{EncodedSink, EncodedWriter, TextEncoding};

use super::value_format::{ExportWriteDest, format_export_value, open_text_export_sink};

pub struct HtmlFormat {
    meta: FormatMeta,
}

impl HtmlFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "html".to_string(),
                api_version: 1,
                name: "HTML Table (.html)".to_string(),
                extensions: vec!["html".to_string(), "htm".to_string()],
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

impl Default for HtmlFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFormat for HtmlFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.html").to_string().into()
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
        let FormatOptions::Html(opts) = options else {
            return Err(TransferError::InvalidOption(
                "HTML codec requires HtmlOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        write_html_dataset(dataset, opts, encoding, writer, cancel)
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::Html(opts) = options else {
            return Err(TransferError::InvalidOption(
                "HTML codec requires HtmlOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        Ok(Box::new(HtmlStreamExporter::open(
            target_path,
            opts.clone(),
            encoding,
        )?))
    }
}

pub fn write_html_dataset(
    dataset: &ExportDataset,
    opts: &HtmlOptions,
    encoding: TextEncoding,
    sink: ByteSink<'_>,
    cancel: &CancelFlag,
) -> Result<TransferStats, TransferError> {
    if dataset.columns.is_empty() {
        return Err(TransferError::InvalidOption(
            "cannot export result set with no columns".into(),
        ));
    }
    let mut enc = EncodedWriter::new(encoding, sink, opts.utf8_bom);
    enc.write_str(&html_prologue(&dataset.columns, opts, encoding))?;

    let mut row_buf = String::with_capacity(256);
    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        format_html_row(&mut row_buf, row, dataset.columns.len(), opts);
        enc.write_str(&row_buf)?;
        rows_written += 1;
    }

    enc.write_str(HTML_EPILOGUE)?;
    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

struct HtmlStreamExporter {
    sink: Option<EncodedSink<ExportWriteDest>>,
    opts: HtmlOptions,
    encoding: TextEncoding,
    col_count: usize,
    wrote_header: bool,
    rows_written: u64,
    row_buf: String,
}

impl HtmlStreamExporter {
    fn open(
        target_path: &Path,
        opts: HtmlOptions,
        encoding: TextEncoding,
    ) -> Result<Self, TransferError> {
        let (sink, _) = open_text_export_sink(target_path, encoding, false, opts.utf8_bom)?;
        Ok(Self {
            sink: Some(sink),
            opts,
            encoding,
            col_count: 0,
            wrote_header: false,
            rows_written: 0,
            row_buf: String::with_capacity(256),
        })
    }
}

impl StreamExporter for HtmlStreamExporter {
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
                .write_str(&html_prologue(columns, &opts, self.encoding))?;
            self.wrote_header = true;
        }
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        let mut count = 0u64;
        for row in rows {
            format_html_row(&mut self.row_buf, row, self.col_count, &self.opts);
            sink.write_str(&self.row_buf)?;
            count += 1;
        }
        self.rows_written += count;
        Ok(count)
    }

    fn finish(mut self: Box<Self>) -> Result<TransferStats, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        if self.wrote_header {
            sink.write_str(HTML_EPILOGUE)?;
        }
        let sink = self.sink.take().expect("sink present");
        let (dest, bytes_written) = sink.flush_and_into_inner()?;
        dest.commit()?;
        Ok(TransferStats {
            rows_written: self.rows_written,
            bytes_written,
        })
    }
}

const HTML_EPILOGUE: &str = "    </tbody>\n  </table>\n</body>\n</html>\n";

fn html_prologue(columns: &[ExportColumn], opts: &HtmlOptions, encoding: TextEncoding) -> String {
    let title = opts.title.as_deref().unwrap_or("Export");
    let charset = match encoding {
        TextEncoding::Auto | TextEncoding::Utf8 | TextEncoding::Utf8Bom => "UTF-8",
        other => other.label(),
    };
    let mut out = String::with_capacity(512);
    out.push_str("<!DOCTYPE html>\n<html>\n<head>\n  <meta charset=\"");
    push_html_escaped(&mut out, charset);
    out.push_str("\">\n  <title>");
    push_html_escaped(&mut out, title);
    out.push_str("</title>\n  <style>table{border-collapse:collapse;font-family:sans-serif;font-size:13px}th,td{border:1px solid #d0d7de;padding:6px 10px;text-align:left}th{background:#f6f8fa}</style>\n</head>\n<body>\n");
    if let Some(heading) = opts.title.as_deref().filter(|s| !s.is_empty()) {
        out.push_str("  <h3>");
        push_html_escaped(&mut out, heading);
        out.push_str("</h3>\n");
    }
    out.push_str("  <table>\n");
    if opts.include_headers {
        out.push_str("    <thead><tr>");
        for col in columns {
            out.push_str("<th>");
            push_html_escaped(&mut out, &col.name);
            out.push_str("</th>");
        }
        out.push_str("</tr></thead>\n");
    }
    out.push_str("    <tbody>\n");
    out
}

fn format_html_row(out: &mut String, row: &[ExportValue], col_count: usize, opts: &HtmlOptions) {
    out.clear();
    out.push_str("      <tr>");
    for col_idx in 0..col_count {
        let val = row.get(col_idx).unwrap_or(&ExportValue::Null);
        let text = format_export_value(val, &opts.data_format, &opts.null_marker);
        out.push_str("<td>");
        push_html_escaped(out, &text);
        out.push_str("</td>");
    }
    out.push_str("</tr>\n");
}

fn push_html_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' => out.push_str("<br>"),
            '\r' => {}
            _ => out.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{ExportColumn, ExportColumnKind};

    #[test]
    fn html_escapes_markup_and_newlines() {
        let ds = ExportDataset {
            columns: vec![ExportColumn {
                name: "<col>".into(),
                sql_type: None,
                kind: ExportColumnKind::Text,
            }],
            rows: vec![vec![ExportValue::Text("<script>\n\"hi\"".into())]],
            selection: None,
            blob_placeholder_count: 0,
        };
        let mut out = Vec::new();
        let cancel = CancelFlag::new(false);
        write_html_dataset(
            &ds,
            &HtmlOptions::default(),
            TextEncoding::Utf8,
            &mut out,
            &cancel,
        )
        .unwrap();
        let html = String::from_utf8(out).unwrap();
        assert!(html.contains("<th>&lt;col&gt;</th>"));
        assert!(html.contains("<td>&lt;script&gt;<br>&quot;hi&quot;</td>"));
    }
}
