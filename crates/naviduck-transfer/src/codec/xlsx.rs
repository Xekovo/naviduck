//! Excel (`.xlsx`) format codec backed by `calamine` (reader) and `rust_xlsxwriter`
//! (`constant_memory` streaming writer) (`F-IO-001`, `F-IO-002`, `F-IO-003`, `F-IO-004`).

use std::collections::HashSet;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::Ordering;

use calamine::{Data, DataRef, HeaderRow, Reader, ReaderRef as _, Xlsx, open_workbook};
use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExcelOptions, ExportColumn, ExportDataset, ExportValue,
    FormatCapabilities, FormatMeta, FormatOptions, ImportInspection, ImportSourceInfo, SqlSyntax,
    TransferError, TransferStats,
};
use rust_i18n::t;
use rust_xlsxwriter::{Format, Workbook};

use crate::io::AtomicFileWriter;

use super::value_format::format_export_value;

pub struct XlsxFormat {
    meta: FormatMeta,
}

impl XlsxFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "xlsx".to_string(),
                api_version: 1,
                name: "Excel Workbook (.xlsx)".to_string(),
                extensions: vec!["xlsx".to_string()],
                capabilities: FormatCapabilities {
                    import: true,
                    export: true,
                    result_set_export: true,
                    requires_dialect: false,
                    multi_object_same_file: true,
                    supports_append: false,
                    supports_encoding: false,
                    supports_fixed_width: false,
                    supports_tagged_records: false,
                    supports_sheet_selection: true,
                },
            },
        }
    }
}

impl Default for XlsxFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFormat for XlsxFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.xlsx").to_string().into()
    }

    fn export_result_set(
        &self,
        dataset: &ExportDataset,
        options: &FormatOptions,
        _encoding_label: &str,
        _sql_syntax: Option<&dyn SqlSyntax>,
        writer: ByteSink<'_>,
        cancel: &CancelFlag,
    ) -> Result<TransferStats, TransferError> {
        let FormatOptions::Excel(opts) = options else {
            return Err(TransferError::InvalidOption(
                "Excel codec requires ExcelOptions".into(),
            ));
        };
        write_xlsx_dataset(dataset, opts, writer, cancel)
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        _encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::Excel(opts) = options else {
            return Err(TransferError::InvalidOption(
                "Excel codec requires ExcelOptions".into(),
            ));
        };
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        Ok(Box::new(XlsxStreamExporter::open(
            target_path,
            opts.clone(),
        )?))
    }

    fn inspect_import_path(
        &self,
        path: &Path,
        options: &FormatOptions,
        _encoding_label: &str,
    ) -> Result<ImportInspection, TransferError> {
        let opts = match options {
            FormatOptions::Excel(e) => e.clone(),
            _ => ExcelOptions::default(),
        };
        inspect_xlsx(path, &opts)
    }

    fn stream_import_source(
        &self,
        path: &Path,
        source_id: &str,
        options: &FormatOptions,
        _encoding_label: &str,
        chunk_size: usize,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError> {
        let FormatOptions::Excel(opts) = options else {
            return Err(TransferError::InvalidOption(
                "Excel import requires ExcelOptions".into(),
            ));
        };
        stream_xlsx_sheet(path, source_id, opts, chunk_size, cancel, on_chunk)
    }
}

pub fn write_xlsx_dataset(
    dataset: &ExportDataset,
    opts: &ExcelOptions,
    sink: ByteSink<'_>,
    cancel: &CancelFlag,
) -> Result<TransferStats, TransferError> {
    if dataset.columns.is_empty() {
        return Err(TransferError::InvalidOption(
            "cannot export result set with no columns".into(),
        ));
    }
    let mut wb = Workbook::new();
    let ws = wb
        .add_worksheet_with_constant_memory()
        .map_err(map_xlsx_err)?;
    ws.set_name("Sheet1").map_err(map_xlsx_err)?;

    let mut row_idx = 0u32;
    if opts.include_headers {
        let header_fmt = Format::new().set_bold();
        for (col_idx, col) in dataset.columns.iter().enumerate() {
            ws.write_string_with_format(row_idx, col_idx as u16, &col.name, &header_fmt)
                .map_err(map_xlsx_err)?;
        }
        row_idx += 1;
    }

    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        write_xlsx_row(ws, row_idx, row, dataset.columns.len(), opts)?;
        row_idx += 1;
        rows_written += 1;
    }

    let bytes = wb.save_to_buffer().map_err(map_xlsx_err)?;
    sink.write_all(&bytes)?;
    sink.flush()?;
    Ok(TransferStats {
        rows_written,
        bytes_written: bytes.len() as u64,
    })
}

struct XlsxStreamExporter {
    dest: AtomicFileWriter,
    workbook: Workbook,
    opts: ExcelOptions,
    used_names: HashSet<String>,
    current_row: u32,
    col_count: usize,
    rows_written: u64,
}

impl XlsxStreamExporter {
    fn open(target_path: &Path, opts: ExcelOptions) -> Result<Self, TransferError> {
        let dest = AtomicFileWriter::create(target_path)?;
        Ok(Self {
            dest,
            workbook: Workbook::new(),
            opts,
            used_names: HashSet::new(),
            current_row: 0,
            col_count: 0,
            rows_written: 0,
        })
    }
}

impl StreamExporter for XlsxStreamExporter {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        if columns.is_empty() {
            return Err(TransferError::InvalidOption(
                "cannot export object with no columns".into(),
            ));
        }
        let sheet_name = unique_sheet_name(name, &mut self.used_names);
        let ws = self
            .workbook
            .add_worksheet_with_constant_memory()
            .map_err(map_xlsx_err)?;
        ws.set_name(&sheet_name).map_err(map_xlsx_err)?;

        self.current_row = 0;
        self.col_count = columns.len();
        if self.opts.include_headers {
            let header_fmt = Format::new().set_bold();
            for (col_idx, col) in columns.iter().enumerate() {
                ws.write_string_with_format(0, col_idx as u16, &col.name, &header_fmt)
                    .map_err(map_xlsx_err)?;
            }
            self.current_row = 1;
        }
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let ws = self
            .workbook
            .worksheets_mut()
            .last_mut()
            .ok_or_else(|| TransferError::InvalidOption("no active worksheet".into()))?;
        let mut count = 0u64;
        for row in rows {
            write_xlsx_row(ws, self.current_row, row, self.col_count, &self.opts)?;
            self.current_row += 1;
            count += 1;
        }
        self.rows_written += count;
        Ok(count)
    }

    fn finish(mut self: Box<Self>) -> Result<TransferStats, TransferError> {
        let mut counter = ByteCountWriter::new(&mut self.dest);
        self.workbook
            .save_to_writer(&mut counter)
            .map_err(map_xlsx_err)?;
        let bytes_written = counter.bytes;
        self.dest.commit()?;
        Ok(TransferStats {
            rows_written: self.rows_written,
            bytes_written,
        })
    }
}

struct ByteCountWriter<W> {
    inner: W,
    bytes: u64,
}

impl<W> ByteCountWriter<W> {
    fn new(inner: W) -> Self {
        Self { inner, bytes: 0 }
    }
}

impl<W: std::io::Write> std::io::Write for ByteCountWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn write_xlsx_row(
    ws: &mut rust_xlsxwriter::Worksheet,
    row_idx: u32,
    row: &[ExportValue],
    col_count: usize,
    opts: &ExcelOptions,
) -> Result<(), TransferError> {
    for col_idx in 0..col_count {
        let col = col_idx as u16;
        match row.get(col_idx).unwrap_or(&ExportValue::Null) {
            ExportValue::Null => {}
            ExportValue::Int(n) => {
                if opts.data_format.blank_on_zero && *n == 0 {
                    continue;
                }
                if n.abs() <= (1i64 << 53) {
                    ws.write_number(row_idx, col, *n as f64)
                        .map_err(map_xlsx_err)?;
                } else {
                    ws.write_string(row_idx, col, n.to_string())
                        .map_err(map_xlsx_err)?;
                }
            }
            ExportValue::Numeric(s) => {
                let text =
                    format_export_value(&ExportValue::Numeric(s.clone()), &opts.data_format, "");
                if text.is_empty() {
                    continue;
                }
                if opts.data_format.decimal_symbol == "."
                    && let Ok(num) = s.trim().parse::<f64>()
                    && num.is_finite()
                {
                    ws.write_number(row_idx, col, num).map_err(map_xlsx_err)?;
                } else {
                    ws.write_string(row_idx, col, &text).map_err(map_xlsx_err)?;
                }
            }
            ExportValue::Bool(b) => {
                ws.write_boolean(row_idx, col, *b).map_err(map_xlsx_err)?;
            }
            other => {
                let text = format_export_value(other, &opts.data_format, "");
                ws.write_string(row_idx, col, &text).map_err(map_xlsx_err)?;
            }
        }
    }
    Ok(())
}

fn inspect_xlsx(path: &Path, opts: &ExcelOptions) -> Result<ImportInspection, TransferError> {
    let mut wb: Xlsx<BufReader<std::fs::File>> = open_workbook(path).map_err(map_calamine_err)?;
    wb.with_header_row(HeaderRow::Row(0));
    let sheet_names = wb.sheet_names();
    if sheet_names.is_empty() {
        return Err(TransferError::InvalidOption(format!(
            "Excel file '{}' contains no worksheets",
            path.display()
        )));
    }

    let header_idx = opts.header_row.saturating_sub(1);
    let first_data_idx = opts.first_data_row.saturating_sub(1);
    let mut sources = Vec::with_capacity(sheet_names.len());
    for sheet_name in sheet_names {
        let range = wb
            .worksheet_range_ref(&sheet_name)
            .map_err(map_calamine_err)?;
        let total_rows = range.height();
        let width = range.width();
        let needed = (header_idx.max(first_data_idx) + 21).min(total_rows);
        let mut raw_rows = Vec::with_capacity(needed);
        for row in range.rows().take(needed) {
            raw_rows.push(row.iter().map(data_ref_to_option).collect::<Vec<_>>());
        }
        let headers = if opts.include_headers {
            let hrow = raw_rows.get(header_idx);
            (0..width)
                .map(|idx| {
                    hrow.and_then(|r| r.get(idx))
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
        let sample_rows: Vec<Vec<Option<String>>> = raw_rows
            .into_iter()
            .enumerate()
            .filter(|(idx, _)| {
                *idx >= first_data_idx && opts.last_data_row.is_none_or(|last| *idx < last)
            })
            .map(|(_, row)| row)
            .take(20)
            .collect();
        let data_rows_estimate = total_rows.saturating_sub(first_data_idx) as u64;
        sources.push(ImportSourceInfo {
            source_id: sheet_name.clone(),
            display_name: sheet_name,
            headers,
            sample_rows,
            row_count_hint: Some(data_rows_estimate),
        });
    }

    Ok(ImportInspection {
        sources,
        available_tags: Vec::new(),
        detected_delimiter: None,
        warnings: Vec::new(),
    })
}

#[allow(clippy::type_complexity)]
fn stream_xlsx_sheet(
    path: &Path,
    sheet_name: &str,
    opts: &ExcelOptions,
    chunk_size: usize,
    cancel: &CancelFlag,
    on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
) -> Result<u64, TransferError> {
    let mut wb: Xlsx<BufReader<std::fs::File>> = open_workbook(path).map_err(map_calamine_err)?;
    wb.with_header_row(HeaderRow::Row(0));
    let target_sheet = if sheet_name.is_empty() || sheet_name == "default" {
        wb.sheet_names()
            .into_iter()
            .next()
            .ok_or_else(|| TransferError::InvalidOption("Excel workbook has no sheets".into()))?
    } else {
        sheet_name.to_string()
    };

    let range = wb
        .worksheet_range_ref(&target_sheet)
        .map_err(map_calamine_err)?;
    let first_data = opts.first_data_row.max(1);
    let chunk_size = chunk_size.max(1);
    let mut batch: Vec<Vec<Option<String>>> = Vec::with_capacity(chunk_size);
    let mut total_rows = 0u64;

    for (idx, row) in range.rows().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        let row_1based = idx + 1;
        if row_1based < first_data {
            continue;
        }
        if opts.last_data_row.is_some_and(|last| row_1based > last) {
            break;
        }
        batch.push(row.iter().map(data_ref_to_option).collect());
        total_rows += 1;
        if batch.len() >= chunk_size {
            on_chunk(&batch)?;
            batch.clear();
        }
    }
    if !batch.is_empty() {
        on_chunk(&batch)?;
    }
    Ok(total_rows)
}

fn data_ref_to_option(cell: &DataRef<'_>) -> Option<String> {
    match cell {
        DataRef::Empty => None,
        DataRef::String(s) => Some(s.clone()),
        DataRef::SharedString(s) => Some((*s).to_string()),
        DataRef::Int(n) => Some(n.to_string()),
        DataRef::Float(f) => Some(format_excel_float(*f)),
        DataRef::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
        DataRef::DateTime(dt) => Some(format_calamine_datetime(dt)),
        DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => Some(s.clone()),
        DataRef::Error(e) => Some(format!("{e:?}")),
    }
}

#[allow(dead_code)]
fn data_to_option(cell: &Data) -> Option<String> {
    match cell {
        Data::Empty => None,
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => Some(s.clone()),
        Data::Int(n) => Some(n.to_string()),
        Data::Float(f) => Some(format_excel_float(*f)),
        Data::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
        Data::DateTime(dt) => Some(format_calamine_datetime(dt)),
        Data::Error(e) => Some(format!("{e:?}")),
    }
}

fn format_excel_float(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{:.0}", f)
    } else {
        f.to_string()
    }
}

fn format_calamine_datetime(dt: &calamine::ExcelDateTime) -> String {
    let (year, month, day, hour, min, sec, _milli) = dt.to_ymd_hms_milli();
    if dt.is_duration() || dt.as_f64() < 1.0 {
        format!("{hour:02}:{min:02}:{sec:02}")
    } else if hour == 0 && min == 0 && sec == 0 {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}")
    }
}

fn unique_sheet_name(raw: &str, used: &mut HashSet<String>) -> String {
    let sanitized: String = raw
        .chars()
        .map(|c| match c {
            ':' | '\\' | '/' | '?' | '*' | '[' | ']' => '_',
            _ => c,
        })
        .collect();
    let base = if sanitized.trim().is_empty() {
        "Sheet".to_string()
    } else {
        sanitized
    };
    let take_chars = |s: &str, max_chars: usize| -> String { s.chars().take(max_chars).collect() };
    let initial = take_chars(&base, 31);
    if used.insert(initial.to_lowercase()) {
        return initial;
    }
    for n in 2..=999 {
        let suffix = format!("_{n}");
        let prefix = take_chars(&base, 31usize.saturating_sub(suffix.chars().count()));
        let cand = format!("{prefix}{suffix}");
        if used.insert(cand.to_lowercase()) {
            return cand;
        }
    }
    format!("Sheet_{}", used.len() + 1)
}

fn map_xlsx_err(err: rust_xlsxwriter::XlsxError) -> TransferError {
    TransferError::InvalidOption(format!("Excel write error: {err}"))
}

fn map_calamine_err(err: calamine::XlsxError) -> TransferError {
    TransferError::InvalidOption(format!("Excel read error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{ExportColumn, ExportColumnKind};

    #[test]
    fn streams_multi_sheet_xlsx_export_and_import_round_trip() {
        let dir = std::env::temp_dir().join(format!("naviduck-xlsx-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("multi.xlsx");

        let opts = ExcelOptions::default();
        let mut exp = XlsxStreamExporter::open(&path, opts.clone()).unwrap();
        let cols_a = vec![
            ExportColumn {
                name: "id".into(),
                sql_type: Some("INTEGER".into()),
                kind: ExportColumnKind::Integer,
            },
            ExportColumn {
                name: "title".into(),
                sql_type: Some("TEXT".into()),
                kind: ExportColumnKind::Text,
            },
        ];
        exp.begin_object("users:main", &cols_a).unwrap();
        exp.write_rows(&[
            vec![ExportValue::Int(1), ExportValue::Text("Alice 你好".into())],
            vec![ExportValue::Int(2), ExportValue::Null],
        ])
        .unwrap();

        let cols_b = vec![ExportColumn {
            name: "flag".into(),
            sql_type: Some("BOOLEAN".into()),
            kind: ExportColumnKind::Boolean,
        }];
        exp.begin_object("settings", &cols_b).unwrap();
        exp.write_rows(&[vec![ExportValue::Bool(true)]]).unwrap();
        Box::new(exp).finish().unwrap();

        let fmt = XlsxFormat::new();
        let insp = fmt
            .inspect_import_path(&path, &FormatOptions::Excel(opts.clone()), "UTF-8")
            .unwrap();
        assert_eq!(insp.sources.len(), 2);
        assert_eq!(insp.sources[0].source_id, "users_main");
        assert_eq!(insp.sources[0].headers, ["id", "title"]);
        assert_eq!(insp.sources[1].source_id, "settings");
        assert_eq!(insp.sources[1].sample_rows[0][0].as_deref(), Some("true"));

        let mut rows = Vec::new();
        let cancel = CancelFlag::new(false);
        fmt.stream_import_source(
            &path,
            "users_main",
            &FormatOptions::Excel(opts),
            "UTF-8",
            1,
            &cancel,
            &mut |chunk| {
                rows.extend_from_slice(chunk);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][1].as_deref(), Some("Alice 你好"));
        assert_eq!(rows[1][1], None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
