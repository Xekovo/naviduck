//! Plain text (`txt`) format codec supporting both delimited (Tab/Semicolon/Pipe/Custom)
//! and fixed-width column layouts (`F-IO-001`, `F-IO-002`, `F-IO-003`, `F-IO-004`).

use std::path::Path;
use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, CsvOptions, ExportColumn, ExportDataset, ExportValue, FormatCapabilities,
    FormatMeta, FormatOptions, ImportInspection, ImportSourceInfo, SqlSyntax, TextFieldMode,
    TransferError, TransferStats, TxtOptions,
};
use rust_i18n::t;

use crate::encoding::{EncodedSink, EncodedWriter, TextEncoding, stream_decode_file};

use super::csv::{
    DelimitedStreamExporter, extract_headers_and_samples, inspect_delimited_file,
    stream_delimited_file,
};
use super::value_format::{ExportWriteDest, format_export_value, open_text_export_sink};

pub struct TxtFormat {
    meta: FormatMeta,
}

impl TxtFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "txt".to_string(),
                api_version: 1,
                name: "Text File (.txt)".to_string(),
                extensions: vec!["txt".to_string()],
                capabilities: FormatCapabilities {
                    import: true,
                    export: true,
                    result_set_export: true,
                    requires_dialect: false,
                    multi_object_same_file: false,
                    supports_append: true,
                    supports_encoding: true,
                    supports_fixed_width: true,
                    supports_tagged_records: false,
                    supports_sheet_selection: false,
                },
            },
        }
    }
}

impl Default for TxtFormat {
    fn default() -> Self {
        Self::new()
    }
}

fn as_csv_opts(opts: &TxtOptions) -> CsvOptions {
    CsvOptions {
        delimiter: opts.delimiter,
        quote: opts.quote,
        line_ending: opts.line_ending,
        include_headers: opts.include_headers,
        null_marker: opts.null_marker.clone(),
        utf8_bom: opts.utf8_bom,
        append: opts.append,
        header_row: opts.header_row,
        first_data_row: opts.first_data_row,
        last_data_row: opts.last_data_row,
        data_format: opts.data_format.clone(),
    }
}

impl TransferFormat for TxtFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.txt").to_string().into()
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
        let FormatOptions::Txt(opts) = options else {
            return Err(TransferError::InvalidOption(
                "TXT codec requires TxtOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if opts.mode == TextFieldMode::Delimited {
            return super::csv::write_csv(dataset, &as_csv_opts(opts), encoding, writer, cancel);
        }
        write_fixed_width_dataset(dataset, opts, encoding, writer, cancel)
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::Txt(opts) = options else {
            return Err(TransferError::InvalidOption(
                "TXT codec requires TxtOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if opts.mode == TextFieldMode::Delimited {
            return Ok(Box::new(DelimitedStreamExporter::open(
                target_path,
                as_csv_opts(opts),
                encoding,
                cancel.load(Ordering::Relaxed),
            )?));
        }
        Ok(Box::new(FixedWidthStreamExporter::open(
            target_path,
            opts.clone(),
            encoding,
            cancel.load(Ordering::Relaxed),
        )?))
    }

    fn inspect_import_path(
        &self,
        path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
    ) -> Result<ImportInspection, TransferError> {
        let opts = match options {
            FormatOptions::Txt(t) => t.clone(),
            _ => TxtOptions::default(),
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if opts.mode == TextFieldMode::Delimited {
            return inspect_delimited_file(path, &as_csv_opts(&opts), encoding, true);
        }
        inspect_fixed_width_file(path, &opts, encoding)
    }

    fn stream_import_source(
        &self,
        path: &Path,
        _source_id: &str,
        options: &FormatOptions,
        encoding_label: &str,
        chunk_size: usize,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError> {
        let FormatOptions::Txt(opts) = options else {
            return Err(TransferError::InvalidOption(
                "TXT import requires TxtOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if opts.mode == TextFieldMode::Delimited {
            return stream_delimited_file(
                path,
                &as_csv_opts(opts),
                encoding,
                chunk_size,
                cancel,
                on_chunk,
            );
        }
        stream_fixed_width_file(path, opts, encoding, chunk_size, cancel, on_chunk)
    }
}

fn write_fixed_width_dataset(
    dataset: &ExportDataset,
    opts: &TxtOptions,
    encoding: TextEncoding,
    sink: ByteSink<'_>,
    cancel: &CancelFlag,
) -> Result<TransferStats, TransferError> {
    if dataset.columns.is_empty() {
        return Err(TransferError::InvalidOption(
            "cannot export result set with no columns".into(),
        ));
    }
    let widths = resolve_export_widths(dataset, opts);
    let eol = opts.line_ending.as_str();
    let mut enc = EncodedWriter::new(encoding, sink, opts.utf8_bom);
    let mut line = String::with_capacity(256);

    if opts.include_headers {
        format_fixed_header(&mut line, &dataset.columns, &widths, eol);
        enc.write_str(&line)?;
    }

    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        format_fixed_row(&mut line, row, &widths, opts, eol);
        enc.write_str(&line)?;
        rows_written += 1;
    }
    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

fn resolve_export_widths(dataset: &ExportDataset, opts: &TxtOptions) -> Vec<usize> {
    dataset
        .columns
        .iter()
        .enumerate()
        .map(|(idx, col)| {
            if let Some(&w) = opts.fixed_widths.get(idx)
                && w > 0
            {
                return w;
            }
            let mut max_w = col.name.chars().count();
            for row in dataset.rows.iter().take(200) {
                if let Some(val) = row.get(idx) {
                    let s = format_export_value(val, &opts.data_format, &opts.null_marker);
                    max_w = max_w.max(s.chars().count());
                }
            }
            (max_w + 2).clamp(8, 64)
        })
        .collect()
}

fn format_fixed_header(out: &mut String, cols: &[ExportColumn], widths: &[usize], eol: &str) {
    out.clear();
    for (idx, col) in cols.iter().enumerate() {
        let w = widths.get(idx).copied().unwrap_or(16);
        push_padded_cell(out, &col.name, w);
    }
    out.push_str(eol);
}

fn format_fixed_row(
    out: &mut String,
    row: &[ExportValue],
    widths: &[usize],
    opts: &TxtOptions,
    eol: &str,
) {
    out.clear();
    for (idx, &w) in widths.iter().enumerate() {
        let val = row.get(idx).unwrap_or(&ExportValue::Null);
        let text = format_export_value(val, &opts.data_format, &opts.null_marker);
        let clean = text.replace(['\r', '\n'], " ");
        push_padded_cell(out, &clean, w);
    }
    out.push_str(eol);
}

fn push_padded_cell(out: &mut String, text: &str, width: usize) {
    let clean = text.replace(['\r', '\n'], " ");
    let len = clean.chars().count();
    out.push_str(&clean);
    if len < width {
        for _ in 0..(width - len) {
            out.push(' ');
        }
    }
    out.push(' ');
}

struct FixedWidthStreamExporter {
    sink: Option<EncodedSink<ExportWriteDest>>,
    opts: TxtOptions,
    widths: Vec<usize>,
    wrote_header: bool,
    appending_nonempty: bool,
    rows_written: u64,
    line_buf: String,
}

impl FixedWidthStreamExporter {
    fn open(
        target_path: &Path,
        opts: TxtOptions,
        encoding: TextEncoding,
        already_cancelled: bool,
    ) -> Result<Self, TransferError> {
        if already_cancelled {
            return Err(TransferError::Cancelled);
        }
        let (sink, appending_nonempty) =
            open_text_export_sink(target_path, encoding, opts.append, opts.utf8_bom)?;
        Ok(Self {
            sink: Some(sink),
            opts,
            widths: Vec::new(),
            wrote_header: appending_nonempty,
            appending_nonempty,
            rows_written: 0,
            line_buf: String::with_capacity(256),
        })
    }
}

impl StreamExporter for FixedWidthStreamExporter {
    fn begin_object(&mut self, _name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        if columns.is_empty() {
            return Err(TransferError::InvalidOption(
                "cannot export object with no columns".into(),
            ));
        }
        self.widths = columns
            .iter()
            .enumerate()
            .map(|(idx, col)| {
                self.opts
                    .fixed_widths
                    .get(idx)
                    .copied()
                    .filter(|&w| w > 0)
                    .unwrap_or_else(|| (col.name.chars().count() + 4).clamp(16, 48))
            })
            .collect();
        if self.opts.include_headers && (!self.wrote_header || !self.appending_nonempty) {
            format_fixed_header(
                &mut self.line_buf,
                columns,
                &self.widths,
                self.opts.line_ending.as_str(),
            );
            self.sink
                .as_mut()
                .expect("sink present")
                .write_str(&self.line_buf)?;
            self.wrote_header = true;
        }
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        let eol = self.opts.line_ending.as_str();
        let mut count = 0u64;
        for row in rows {
            format_fixed_row(&mut self.line_buf, row, &self.widths, &self.opts, eol);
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

/// Splits a single fixed-width record line according to sorted character break offsets.
pub fn split_fixed_width_line(
    line: &str,
    breaks: &[usize],
    null_marker: &str,
) -> Vec<Option<String>> {
    let mut sorted: Vec<usize> = breaks.iter().copied().filter(|&b| b > 0).collect();
    sorted.sort_unstable();
    sorted.dedup();

    let chars: Vec<char> = line.chars().collect();
    if sorted.is_empty() {
        let cell = line.trim_end().to_string();
        return vec![normalize_fixed_cell(cell, null_marker)];
    }

    let mut out = Vec::with_capacity(sorted.len() + 1);
    let mut start = 0usize;
    for end in sorted {
        let slice_start = start.min(chars.len());
        let slice_end = end.min(chars.len());
        let cell: String = chars[slice_start..slice_end].iter().collect();
        out.push(normalize_fixed_cell(
            cell.trim_end().to_string(),
            null_marker,
        ));
        start = end;
    }
    if start <= chars.len() {
        let tail: String = chars[start..].iter().collect();
        out.push(normalize_fixed_cell(
            tail.trim_end().to_string(),
            null_marker,
        ));
    }
    out
}

fn normalize_fixed_cell(val: String, null_marker: &str) -> Option<String> {
    if !null_marker.is_empty() && val == null_marker {
        None
    } else {
        Some(val)
    }
}

fn inspect_fixed_width_file(
    path: &Path,
    opts: &TxtOptions,
    encoding: TextEncoding,
) -> Result<ImportInspection, TransferError> {
    let mut raw_rows = Vec::new();
    let max_needed = opts.header_row.max(opts.first_data_row) + 20;
    let stop = CancelFlag::new(false);
    let mut line_acc = String::new();
    let res = stream_decode_file(path, encoding, &stop, |chunk| {
        for ch in chunk.chars() {
            if ch == '\n' {
                let line = std::mem::take(&mut line_acc);
                let clean = line.strip_suffix('\r').unwrap_or(&line);
                raw_rows.push(split_fixed_width_line(
                    clean,
                    &opts.fixed_widths,
                    &opts.null_marker,
                ));
                if raw_rows.len() >= max_needed {
                    stop.store(true, Ordering::Relaxed);
                    return Ok(());
                }
            } else {
                line_acc.push(ch);
            }
        }
        Ok(())
    });
    match res {
        Ok(()) => {
            if !line_acc.is_empty() && raw_rows.len() < max_needed {
                let clean = line_acc.strip_suffix('\r').unwrap_or(&line_acc);
                raw_rows.push(split_fixed_width_line(
                    clean,
                    &opts.fixed_widths,
                    &opts.null_marker,
                ));
            }
        }
        Err(err) if err.is_cancelled() => {}
        Err(err) => return Err(err),
    }

    if raw_rows.is_empty() {
        return Err(TransferError::InvalidOption(format!(
            "file '{}' contains no readable records",
            path.display()
        )));
    }
    let (headers, sample_rows) = extract_headers_and_samples(&raw_rows, &as_csv_opts(opts), 20);
    let source_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("import")
        .to_string();
    Ok(ImportInspection {
        sources: vec![ImportSourceInfo {
            source_id: "default".to_string(),
            display_name: source_name,
            headers,
            sample_rows,
            row_count_hint: None,
        }],
        available_tags: Vec::new(),
        detected_delimiter: None,
        warnings: Vec::new(),
    })
}

#[allow(clippy::type_complexity)]
fn stream_fixed_width_file(
    path: &Path,
    opts: &TxtOptions,
    encoding: TextEncoding,
    chunk_size: usize,
    cancel: &CancelFlag,
    on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
) -> Result<u64, TransferError> {
    let chunk_size = chunk_size.max(1);
    let first_data = opts.first_data_row.max(1);
    let mut row_num = 0usize;
    let mut total_rows = 0u64;
    let mut batch: Vec<Vec<Option<String>>> = Vec::with_capacity(chunk_size);
    let mut line_acc = String::new();
    let mut stopped_early = false;

    stream_decode_file(path, encoding, cancel, |chunk| {
        for ch in chunk.chars() {
            if ch == '\n' {
                let line = std::mem::take(&mut line_acc);
                if stopped_early {
                    continue;
                }
                row_num += 1;
                if row_num < first_data {
                    continue;
                }
                if opts.last_data_row.is_some_and(|last| row_num > last) {
                    stopped_early = true;
                    continue;
                }
                let clean = line.strip_suffix('\r').unwrap_or(&line);
                batch.push(split_fixed_width_line(
                    clean,
                    &opts.fixed_widths,
                    &opts.null_marker,
                ));
                total_rows += 1;
                if batch.len() >= chunk_size {
                    on_chunk(&batch)?;
                    batch.clear();
                }
            } else if !stopped_early {
                line_acc.push(ch);
            }
        }
        Ok(())
    })?;

    if !stopped_early && !line_acc.is_empty() {
        row_num += 1;
        if row_num >= first_data && opts.last_data_row.is_none_or(|last| row_num <= last) {
            let clean = line_acc.strip_suffix('\r').unwrap_or(&line_acc);
            batch.push(split_fixed_width_line(
                clean,
                &opts.fixed_widths,
                &opts.null_marker,
            ));
            total_rows += 1;
        }
    }
    if !batch.is_empty() {
        on_chunk(&batch)?;
    }
    Ok(total_rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_width_line_splits_with_unicode_and_short_lines() {
        let row = split_fixed_width_line("0001Alice     北京   ", &[4, 14], "NULL");
        assert_eq!(
            row,
            vec![
                Some("0001".to_string()),
                Some("Alice".to_string()),
                Some("北京".to_string())
            ]
        );
        let short = split_fixed_width_line("0002", &[4, 14], "NULL");
        assert_eq!(short, vec![Some("0002".to_string()), Some(String::new())]);
    }
}
