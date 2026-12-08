//! RFC 4180 CSV encoder & streaming importer (`csv` format in [`FormatRegistry`])
//! plus shared delimited record parser/writer reused by [`super::txt`].

use std::path::Path;
use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, CsvOptions, ExportColumn, ExportDataset, ExportValue, FormatCapabilities,
    FormatMeta, FormatOptions, ImportInspection, ImportSourceInfo, SqlSyntax, TransferError,
    TransferStats,
};
use rust_i18n::t;

use crate::encoding::{EncodedSink, EncodedWriter, TextEncoding, stream_decode_file};

use super::value_format::{ExportWriteDest, format_export_value, open_text_export_sink};

pub struct CsvFormat {
    meta: FormatMeta,
}

impl CsvFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "csv".to_string(),
                api_version: 1,
                name: "CSV File (.csv)".to_string(),
                extensions: vec!["csv".to_string()],
                capabilities: FormatCapabilities {
                    import: true,
                    export: true,
                    result_set_export: true,
                    requires_dialect: false,
                    multi_object_same_file: false,
                    supports_append: true,
                    supports_encoding: true,
                    supports_fixed_width: false,
                    supports_tagged_records: false,
                    supports_sheet_selection: false,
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

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::Csv(opts) = options else {
            return Err(TransferError::InvalidOption(
                "CSV codec requires CsvOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        Ok(Box::new(DelimitedStreamExporter::open(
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
            FormatOptions::Csv(c) => c.clone(),
            _ => CsvOptions::default(),
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        inspect_delimited_file(path, &opts, encoding, true)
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
        let FormatOptions::Csv(opts) = options else {
            return Err(TransferError::InvalidOption(
                "CSV import requires CsvOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        stream_delimited_file(path, opts, encoding, chunk_size, cancel, on_chunk)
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
    let mut enc = EncodedWriter::new(encoding, sink, opts.utf8_bom);
    if opts.include_headers {
        let line = format_delimited_header(&dataset.columns, opts);
        enc.write_str(&line)?;
    }

    let mut line = String::with_capacity(256);
    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        format_delimited_row(&mut line, row, dataset.columns.len(), opts);
        enc.write_str(&line)?;
        rows_written += 1;
    }

    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

pub(crate) struct DelimitedStreamExporter {
    sink: Option<EncodedSink<ExportWriteDest>>,
    opts: CsvOptions,
    col_count: usize,
    wrote_header: bool,
    appending_nonempty: bool,
    rows_written: u64,
    line_buf: String,
}

impl DelimitedStreamExporter {
    pub fn open(
        target_path: &Path,
        opts: CsvOptions,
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
            col_count: 0,
            wrote_header: appending_nonempty,
            appending_nonempty,
            rows_written: 0,
            line_buf: String::with_capacity(256),
        })
    }
}

impl StreamExporter for DelimitedStreamExporter {
    fn begin_object(&mut self, _name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        if columns.is_empty() {
            return Err(TransferError::InvalidOption(
                "cannot export object with no columns".into(),
            ));
        }
        self.col_count = columns.len();
        if self.opts.include_headers && (!self.wrote_header || !self.appending_nonempty) {
            let line = format_delimited_header(columns, &self.opts);
            self.sink.as_mut().expect("sink present").write_str(&line)?;
            self.wrote_header = true;
        }
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        let mut count = 0u64;
        for row in rows {
            format_delimited_row(&mut self.line_buf, row, self.col_count, &self.opts);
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

fn format_delimited_header(columns: &[ExportColumn], opts: &CsvOptions) -> String {
    let delim = opts.delimiter as char;
    let eol = opts.line_ending.as_str();
    let mut line = String::with_capacity(128);
    for (idx, col) in columns.iter().enumerate() {
        if idx > 0 {
            line.push(delim);
        }
        push_csv_cell(&mut line, &col.name, opts);
    }
    line.push_str(eol);
    line
}

fn format_delimited_row(
    line: &mut String,
    row: &[ExportValue],
    col_count: usize,
    opts: &CsvOptions,
) {
    let delim = opts.delimiter as char;
    let eol = opts.line_ending.as_str();
    line.clear();
    for col_idx in 0..col_count {
        if col_idx > 0 {
            line.push(delim);
        }
        let val = row.get(col_idx).unwrap_or(&ExportValue::Null);
        let text = format_export_value(val, &opts.data_format, &opts.null_marker);
        push_csv_cell(line, &text, opts);
    }
    line.push_str(eol);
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

/// Inspects a delimited file (headers + first 20 rows + optional delimiter sniff).
pub(crate) fn inspect_delimited_file(
    path: &Path,
    opts: &CsvOptions,
    encoding: TextEncoding,
    auto_detect_delimiter: bool,
) -> Result<ImportInspection, TransferError> {
    let cancel = CancelFlag::new(false);
    let mut detected_delim = None;
    let mut effective = opts.clone();
    if auto_detect_delimiter {
        let mut head_sample = String::new();
        let mut lines = 0usize;
        let stop = CancelFlag::new(false);
        let res = stream_decode_file(path, encoding, &stop, |chunk| {
            head_sample.push_str(chunk);
            lines += chunk.bytes().filter(|&b| b == b'\n').count();
            if lines >= 10 || head_sample.len() >= 8192 {
                stop.store(true, Ordering::Relaxed);
            }
            Ok(())
        });
        if let Err(err) = res
            && !err.is_cancelled()
        {
            return Err(err);
        }
        let sniffed = detect_delimiter(&head_sample, opts.delimiter);
        detected_delim = Some(sniffed);
        effective.delimiter = sniffed;
    }

    let mut raw_rows: Vec<Vec<Option<String>>> = Vec::new();
    let max_needed = opts.header_row.max(opts.first_data_row) + 20;
    let mut parser =
        DelimitedRowParser::new(effective.delimiter, effective.quote, &effective.null_marker);
    let stop = CancelFlag::new(false);
    let res = stream_decode_file(path, encoding, &stop, |chunk| {
        parser.push_str(chunk, |row| {
            raw_rows.push(row);
            if raw_rows.len() >= max_needed {
                stop.store(true, Ordering::Relaxed);
            }
            Ok(())
        })
    });
    match res {
        Ok(()) => parser.finish(|row| {
            if raw_rows.len() < max_needed {
                raw_rows.push(row);
            }
            Ok(())
        })?,
        Err(err) if err.is_cancelled() => {}
        Err(err) => return Err(err),
    }

    let _ = cancel;
    if raw_rows.is_empty() {
        return Err(TransferError::InvalidOption(format!(
            "file '{}' contains no readable records",
            path.display()
        )));
    }

    let (headers, sample_rows) = extract_headers_and_samples(&raw_rows, opts, 20);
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
        detected_delimiter: detected_delim,
        warnings: Vec::new(),
    })
}

/// Streams rows from a delimited text/CSV file in chunks of `chunk_size`.
#[allow(clippy::type_complexity)]
pub(crate) fn stream_delimited_file(
    path: &Path,
    opts: &CsvOptions,
    encoding: TextEncoding,
    chunk_size: usize,
    cancel: &CancelFlag,
    on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
) -> Result<u64, TransferError> {
    let chunk_size = chunk_size.max(1);
    let first_data = opts.first_data_row.max(1);
    let mut row_num_1based = 0usize;
    let mut total_rows = 0u64;
    let mut batch: Vec<Vec<Option<String>>> = Vec::with_capacity(chunk_size);
    let mut parser = DelimitedRowParser::new(opts.delimiter, opts.quote, &opts.null_marker);
    let mut stopped_early = false;

    let res = stream_decode_file(path, encoding, cancel, |chunk| {
        parser.push_str(chunk, |row| {
            if stopped_early {
                return Ok(());
            }
            row_num_1based += 1;
            if row_num_1based < first_data {
                return Ok(());
            }
            if opts.last_data_row.is_some_and(|last| row_num_1based > last) {
                stopped_early = true;
                return Ok(());
            }
            batch.push(row);
            total_rows += 1;
            if batch.len() >= chunk_size {
                on_chunk(&batch)?;
                batch.clear();
            }
            Ok(())
        })
    });
    res?;

    if !stopped_early {
        parser.finish(|row| {
            row_num_1based += 1;
            if row_num_1based < first_data {
                return Ok(());
            }
            if opts.last_data_row.is_some_and(|last| row_num_1based > last) {
                return Ok(());
            }
            batch.push(row);
            total_rows += 1;
            if batch.len() >= chunk_size {
                on_chunk(&batch)?;
                batch.clear();
            }
            Ok(())
        })?;
    }

    if !batch.is_empty() {
        on_chunk(&batch)?;
    }
    Ok(total_rows)
}

pub(crate) fn extract_headers_and_samples(
    raw_rows: &[Vec<Option<String>>],
    opts: &CsvOptions,
    max_samples: usize,
) -> (Vec<String>, Vec<Vec<Option<String>>>) {
    let header_idx = opts.header_row.saturating_sub(1);
    let first_data_idx = opts.first_data_row.saturating_sub(1);
    let width = raw_rows.iter().map(Vec::len).max().unwrap_or(0);
    let headers = if opts.include_headers {
        let row = raw_rows.get(header_idx);
        (0..width)
            .map(|idx| {
                row.and_then(|r| r.get(idx))
                    .and_then(|c| c.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("field{}", idx + 1))
            })
            .collect()
    } else {
        (0..width).map(|idx| format!("field{}", idx + 1)).collect()
    };

    let samples: Vec<Vec<Option<String>>> = raw_rows
        .iter()
        .enumerate()
        .filter(|(idx, _)| {
            *idx >= first_data_idx && opts.last_data_row.is_none_or(|last| *idx < last)
        })
        .take(max_samples)
        .map(|(_, row)| row.clone())
        .collect();
    (headers, samples)
}

fn detect_delimiter(sample: &str, fallback: u8) -> u8 {
    let first_line = sample.lines().next().unwrap_or("");
    if first_line.is_empty() {
        return fallback;
    }
    let candidates = *b",\t;|";
    let mut best = fallback;
    let mut best_count = 0usize;
    for cand in candidates {
        let c = cand as char;
        let count = first_line.matches(c).count();
        if count > best_count {
            best_count = count;
            best = cand;
        }
    }
    best
}

/// Streaming RFC 4180 state machine that handles arbitrary chunk splits, doubled quotes,
/// embedded newlines, and CR / LF / CRLF line endings.
pub(crate) struct DelimitedRowParser {
    delimiter: char,
    quote: Option<char>,
    null_marker: String,
    in_quotes: bool,
    pending_quote: bool,
    pending_cr: bool,
    at_cell_start: bool,
    has_any_cell_in_row: bool,
    cell: String,
    row: Vec<Option<String>>,
}

impl DelimitedRowParser {
    pub fn new(delimiter: u8, quote: Option<u8>, null_marker: &str) -> Self {
        Self {
            delimiter: char::from(delimiter),
            quote: quote.map(char::from),
            null_marker: null_marker.to_string(),
            in_quotes: false,
            pending_quote: false,
            pending_cr: false,
            at_cell_start: true,
            has_any_cell_in_row: false,
            cell: String::with_capacity(64),
            row: Vec::new(),
        }
    }

    pub fn push_str(
        &mut self,
        chunk: &str,
        mut on_row: impl FnMut(Vec<Option<String>>) -> Result<(), TransferError>,
    ) -> Result<(), TransferError> {
        for ch in chunk.chars() {
            if self.pending_cr {
                self.pending_cr = false;
                if ch == '\n' {
                    continue;
                }
            }
            if self.pending_quote {
                self.pending_quote = false;
                if Some(ch) == self.quote {
                    self.cell.push(ch);
                    continue;
                }
                self.in_quotes = false;
                // Fall through to handle `ch` as normal delimiter/newline/char
            }
            if self.in_quotes {
                if Some(ch) == self.quote {
                    self.pending_quote = true;
                } else {
                    self.cell.push(ch);
                }
                continue;
            }
            if self.at_cell_start && Some(ch) == self.quote {
                self.in_quotes = true;
                self.at_cell_start = false;
                self.has_any_cell_in_row = true;
                continue;
            }
            if ch == self.delimiter {
                self.finish_cell();
                self.has_any_cell_in_row = true;
                continue;
            }
            if ch == '\r' {
                self.pending_cr = true;
                self.finish_cell();
                let emitted = std::mem::take(&mut self.row);
                self.has_any_cell_in_row = false;
                on_row(emitted)?;
                continue;
            }
            if ch == '\n' {
                self.finish_cell();
                let emitted = std::mem::take(&mut self.row);
                self.has_any_cell_in_row = false;
                on_row(emitted)?;
                continue;
            }
            self.at_cell_start = false;
            self.has_any_cell_in_row = true;
            self.cell.push(ch);
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        mut on_row: impl FnMut(Vec<Option<String>>) -> Result<(), TransferError>,
    ) -> Result<(), TransferError> {
        if self.has_any_cell_in_row || !self.cell.is_empty() || !self.row.is_empty() {
            self.finish_cell();
            let emitted = std::mem::take(&mut self.row);
            on_row(emitted)?;
        }
        Ok(())
    }

    fn finish_cell(&mut self) {
        let raw = std::mem::take(&mut self.cell);
        self.at_cell_start = true;
        if !self.null_marker.is_empty() && raw == self.null_marker {
            self.row.push(None);
        } else {
            self.row.push(Some(raw));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{DataFormatOptions, ExportColumn, ExportColumnKind, LineEnding};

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
    fn streams_csv_export_and_import_round_trip() {
        let dir = std::env::temp_dir().join(format!("naviduck-csv-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("roundtrip.csv");

        let cols = vec![
            ExportColumn {
                name: "id".into(),
                sql_type: Some("INTEGER".into()),
                kind: ExportColumnKind::Integer,
            },
            ExportColumn {
                name: "memo".into(),
                sql_type: Some("TEXT".into()),
                kind: ExportColumnKind::Text,
            },
        ];
        let opts = CsvOptions {
            null_marker: "NULL".into(),
            data_format: DataFormatOptions::default(),
            ..Default::default()
        };
        let mut exporter =
            DelimitedStreamExporter::open(&path, opts.clone(), TextEncoding::Utf8, false).unwrap();
        exporter.begin_object("notes", &cols).unwrap();
        exporter
            .write_rows(&[
                vec![
                    ExportValue::Int(1),
                    ExportValue::Text("line1\nline2, \"quoted\" 你好".into()),
                ],
                vec![ExportValue::Int(2), ExportValue::Null],
            ])
            .unwrap();
        Box::new(exporter).finish().unwrap();

        let fmt = CsvFormat::new();
        let insp = fmt
            .inspect_import_path(&path, &FormatOptions::Csv(opts.clone()), "UTF-8")
            .unwrap();
        assert_eq!(insp.sources[0].headers, ["id", "memo"]);
        assert_eq!(insp.sources[0].sample_rows.len(), 2);
        assert_eq!(
            insp.sources[0].sample_rows[0][1].as_deref(),
            Some("line1\nline2, \"quoted\" 你好")
        );
        assert_eq!(insp.sources[0].sample_rows[1][1], None);

        let mut streamed = Vec::new();
        let cancel = CancelFlag::new(false);
        fmt.stream_import_source(
            &path,
            "default",
            &FormatOptions::Csv(opts),
            "UTF-8",
            1,
            &cancel,
            &mut |chunk| {
                streamed.extend_from_slice(chunk);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(streamed.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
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
