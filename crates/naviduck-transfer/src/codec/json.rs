//! JSON format codec supporting standard top-level array `[...]` and legacy Navicat
//! `{"RECORDS": [...]}` container export and import (`F-IO-001` .. `F-IO-004`).

use std::path::Path;
use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportColumn, ExportDataset, ExportValue, FormatCapabilities, FormatMeta,
    FormatOptions, ImportInspection, ImportSourceInfo, JsonOptions, SqlSyntax, TransferError,
    TransferStats,
};
use rust_i18n::t;
use serde_json::{Map, Value};

use crate::encoding::{EncodedSink, EncodedWriter, TextEncoding, stream_decode_file};

use super::sql::is_plain_sql_number;
use super::value_format::{
    ExportWriteDest, format_binary_bytes, format_export_value, open_text_export_sink,
};

pub struct JsonFormat {
    meta: FormatMeta,
}

impl JsonFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "json".to_string(),
                api_version: 1,
                name: "JSON File (.json)".to_string(),
                extensions: vec!["json".to_string()],
                capabilities: FormatCapabilities {
                    import: true,
                    export: true,
                    result_set_export: true,
                    requires_dialect: false,
                    multi_object_same_file: false,
                    supports_append: false,
                    supports_encoding: true,
                    supports_fixed_width: false,
                    supports_tagged_records: true,
                    supports_sheet_selection: false,
                },
            },
        }
    }
}

impl Default for JsonFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFormat for JsonFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.json").to_string().into()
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
        let FormatOptions::Json(opts) = options else {
            return Err(TransferError::InvalidOption(
                "JSON codec requires JsonOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        write_json_dataset(dataset, opts, encoding, writer, cancel)
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::Json(opts) = options else {
            return Err(TransferError::InvalidOption(
                "JSON codec requires JsonOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        Ok(Box::new(JsonStreamExporter::open(
            target_path,
            opts.clone(),
            encoding,
        )?))
    }

    fn inspect_import_path(
        &self,
        path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
    ) -> Result<ImportInspection, TransferError> {
        let opts = match options {
            FormatOptions::Json(j) => j.clone(),
            _ => JsonOptions::default(),
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        inspect_json_file(path, &opts, encoding)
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
        let FormatOptions::Json(opts) = options else {
            return Err(TransferError::InvalidOption(
                "JSON import requires JsonOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        stream_json_file(path, opts, encoding, chunk_size, cancel, on_chunk)
    }
}

pub fn write_json_dataset(
    dataset: &ExportDataset,
    opts: &JsonOptions,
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
    enc.write_str(json_prefix(opts))?;
    let mut first = true;
    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        let item = format_json_row(&dataset.columns, row, opts, !first)?;
        enc.write_str(&item)?;
        first = false;
        rows_written += 1;
    }
    enc.write_str(json_suffix(opts, first))?;
    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

struct JsonStreamExporter {
    sink: Option<EncodedSink<ExportWriteDest>>,
    opts: JsonOptions,
    columns: Vec<ExportColumn>,
    wrote_prefix: bool,
    first_row: bool,
    rows_written: u64,
}

impl JsonStreamExporter {
    fn open(
        target_path: &Path,
        opts: JsonOptions,
        encoding: TextEncoding,
    ) -> Result<Self, TransferError> {
        let (sink, _) = open_text_export_sink(target_path, encoding, false, false)?;
        Ok(Self {
            sink: Some(sink),
            opts,
            columns: Vec::new(),
            wrote_prefix: false,
            first_row: true,
            rows_written: 0,
        })
    }
}

impl StreamExporter for JsonStreamExporter {
    fn begin_object(&mut self, _name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        if columns.is_empty() {
            return Err(TransferError::InvalidOption(
                "cannot export object with no columns".into(),
            ));
        }
        self.columns = columns.to_vec();
        if !self.wrote_prefix {
            self.sink
                .as_mut()
                .expect("sink present")
                .write_str(json_prefix(&self.opts))?;
            self.wrote_prefix = true;
        }
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        let mut count = 0u64;
        for row in rows {
            let item = format_json_row(&self.columns, row, &self.opts, !self.first_row)?;
            sink.write_str(&item)?;
            self.first_row = false;
            count += 1;
        }
        self.rows_written += count;
        Ok(count)
    }

    fn finish(mut self: Box<Self>) -> Result<TransferStats, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        if !self.wrote_prefix {
            sink.write_str(json_prefix(&self.opts))?;
        }
        sink.write_str(json_suffix(&self.opts, self.first_row))?;
        let sink = self.sink.take().expect("sink present");
        let (dest, bytes_written) = sink.flush_and_into_inner()?;
        dest.commit()?;
        Ok(TransferStats {
            rows_written: self.rows_written,
            bytes_written,
        })
    }
}

fn json_prefix(opts: &JsonOptions) -> &'static str {
    match (opts.legacy_records_wrapper, opts.pretty) {
        (true, true) => "{\n  \"RECORDS\": [\n",
        (true, false) => "{\"RECORDS\":[",
        (false, true) => "[\n",
        (false, false) => "[",
    }
}

fn json_suffix(opts: &JsonOptions, empty: bool) -> &'static str {
    match (opts.legacy_records_wrapper, opts.pretty, empty) {
        (true, true, true) => "  ]\n}\n",
        (true, true, false) => "\n  ]\n}\n",
        (true, false, _) => "]}",
        (false, true, true) => "]\n",
        (false, true, false) => "\n]\n",
        (false, false, _) => "]",
    }
}

fn format_json_row(
    columns: &[ExportColumn],
    row: &[ExportValue],
    opts: &JsonOptions,
    need_comma: bool,
) -> Result<String, TransferError> {
    let mut obj = Map::with_capacity(columns.len());
    for (idx, col) in columns.iter().enumerate() {
        let v = row.get(idx).unwrap_or(&ExportValue::Null);
        let jv = match v {
            ExportValue::Null => Value::Null,
            ExportValue::Int(n) => {
                if opts.data_format.blank_on_zero && *n == 0 {
                    Value::String(String::new())
                } else {
                    Value::from(*n)
                }
            }
            ExportValue::Numeric(s) => {
                let text = format_export_value(v, &opts.data_format, "");
                if text.is_empty() && opts.data_format.blank_on_zero {
                    Value::String(String::new())
                } else if opts.data_format.decimal_symbol == "."
                    && is_plain_sql_number(s)
                    && let Ok(num) = serde_json::from_str::<serde_json::Number>(s.trim())
                {
                    Value::Number(num)
                } else {
                    Value::String(text)
                }
            }
            ExportValue::Bool(b) => Value::Bool(*b),
            ExportValue::Bytes(bytes) => {
                Value::String(format_binary_bytes(bytes, opts.data_format.binary_encoding))
            }
            other => Value::String(format_export_value(other, &opts.data_format, "")),
        };
        obj.insert(col.name.clone(), jv);
    }
    let val = Value::Object(obj);
    let serialized = if opts.pretty {
        let indent_prefix = if opts.legacy_records_wrapper {
            "    "
        } else {
            "  "
        };
        let raw = serde_json::to_string_pretty(&val)
            .map_err(|e| TransferError::InvalidOption(format!("JSON encode error: {e}")))?;
        let indented = raw
            .lines()
            .map(|l| format!("{indent_prefix}{l}"))
            .collect::<Vec<_>>()
            .join("\n");
        if need_comma {
            format!(",\n{indented}")
        } else {
            indented
        }
    } else {
        let raw = serde_json::to_string(&val)
            .map_err(|e| TransferError::InvalidOption(format!("JSON encode error: {e}")))?;
        if need_comma { format!(",{raw}") } else { raw }
    };
    Ok(serialized)
}

fn read_json_value(
    path: &Path,
    encoding: TextEncoding,
    cancel: &CancelFlag,
) -> Result<Value, TransferError> {
    let mut text = String::new();
    stream_decode_file(path, encoding, cancel, |chunk| {
        text.push_str(chunk);
        Ok(())
    })?;
    serde_json::from_str(&text).map_err(|e| {
        TransferError::InvalidOption(format!("invalid JSON in '{}': {e}", path.display()))
    })
}

fn collect_array_paths(value: &Value, prefix: &str, out: &mut Vec<String>) {
    match value {
        Value::Array(_) => {
            out.push(if prefix.is_empty() {
                "$".to_string()
            } else {
                prefix.to_string()
            });
        }
        Value::Object(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                collect_array_paths(v, &next, out);
            }
        }
        _ => {}
    }
}

fn extract_records<'a>(root: &'a Value, record_path: &str) -> Result<&'a [Value], TransferError> {
    let target = if record_path.trim().is_empty() || record_path.trim() == "$" {
        match root {
            Value::Array(_) => root,
            Value::Object(map) if map.get("RECORDS").is_some_and(Value::is_array) => {
                &map["RECORDS"]
            }
            Value::Object(map) => map.values().find(|v| v.is_array()).ok_or_else(|| {
                TransferError::InvalidOption(
                    "JSON document must be a record array or contain a record array field".into(),
                )
            })?,
            _ => {
                return Err(TransferError::InvalidOption(
                    "JSON root must be an array or object containing records".into(),
                ));
            }
        }
    } else {
        let mut cursor = root;
        for part in record_path.trim().split('.') {
            cursor = cursor.get(part).ok_or_else(|| {
                TransferError::InvalidOption(format!(
                    "JSON record path '{record_path}' was not found"
                ))
            })?;
        }
        cursor
    };

    target.as_array().map(Vec::as_slice).ok_or_else(|| {
        TransferError::InvalidOption("selected JSON record path is not a JSON array".into())
    })
}

fn json_records_columns(records: &[Value]) -> Vec<String> {
    let mut headers = Vec::new();
    for item in records.iter().take(200) {
        if let Value::Object(map) = item {
            for k in map.keys() {
                if !headers.contains(k) {
                    headers.push(k.clone());
                }
            }
        } else if headers.is_empty() {
            headers.push("value".to_string());
        }
    }
    headers
}

fn record_to_row(record: &Value, headers: &[String]) -> Vec<Option<String>> {
    match record {
        Value::Object(map) => headers
            .iter()
            .map(|h| map.get(h).and_then(json_value_to_option))
            .collect(),
        other => vec![json_value_to_option(other)],
    }
}

fn json_value_to_option(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn inspect_json_file(
    path: &Path,
    opts: &JsonOptions,
    encoding: TextEncoding,
) -> Result<ImportInspection, TransferError> {
    let cancel = CancelFlag::new(false);
    let root = read_json_value(path, encoding, &cancel)?;
    let mut available_tags = Vec::new();
    collect_array_paths(&root, "", &mut available_tags);

    let records = extract_records(&root, &opts.record_path)?;
    if records.is_empty() {
        return Err(TransferError::InvalidOption(format!(
            "JSON file '{}' contains zero records",
            path.display()
        )));
    }
    let headers = json_records_columns(records);
    let sample_rows = records
        .iter()
        .take(20)
        .map(|rec| record_to_row(rec, &headers))
        .collect();
    let source_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("import")
        .to_string();
    Ok(ImportInspection {
        sources: vec![ImportSourceInfo {
            source_id: if opts.record_path.is_empty() {
                "default".to_string()
            } else {
                opts.record_path.clone()
            },
            display_name: source_name,
            headers,
            sample_rows,
            row_count_hint: Some(records.len() as u64),
        }],
        available_tags,
        detected_delimiter: None,
        warnings: Vec::new(),
    })
}

#[allow(clippy::type_complexity)]
fn stream_json_file(
    path: &Path,
    opts: &JsonOptions,
    encoding: TextEncoding,
    chunk_size: usize,
    cancel: &CancelFlag,
    on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
) -> Result<u64, TransferError> {
    let root = read_json_value(path, encoding, cancel)?;
    let records = extract_records(&root, &opts.record_path)?;
    let headers = json_records_columns(records);
    let chunk_size = chunk_size.max(1);
    let mut batch = Vec::with_capacity(chunk_size);
    let mut total = 0u64;
    for rec in records {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        batch.push(record_to_row(rec, &headers));
        total += 1;
        if batch.len() >= chunk_size {
            on_chunk(&batch)?;
            batch.clear();
        }
    }
    if !batch.is_empty() {
        on_chunk(&batch)?;
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::transfer::{ExportColumn, ExportColumnKind};

    #[test]
    fn json_round_trip_supports_array_and_legacy_records() {
        let dir = std::env::temp_dir().join(format!("naviduck-json-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("legacy.json");

        let opts = JsonOptions {
            legacy_records_wrapper: true,
            pretty: true,
            ..Default::default()
        };
        let mut exp = JsonStreamExporter::open(&path, opts.clone(), TextEncoding::Utf8).unwrap();
        exp.begin_object(
            "t",
            &[
                ExportColumn {
                    name: "id".into(),
                    sql_type: None,
                    kind: ExportColumnKind::Integer,
                },
                ExportColumn {
                    name: "name".into(),
                    sql_type: None,
                    kind: ExportColumnKind::Text,
                },
            ],
        )
        .unwrap();
        exp.write_rows(&[
            vec![ExportValue::Int(1), ExportValue::Text("A & B".into())],
            vec![ExportValue::Int(2), ExportValue::Null],
        ])
        .unwrap();
        Box::new(exp).finish().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"RECORDS\""));

        let fmt = JsonFormat::new();
        let insp = fmt
            .inspect_import_path(&path, &FormatOptions::Json(opts.clone()), "UTF-8")
            .unwrap();
        assert_eq!(insp.available_tags, ["RECORDS"]);
        assert_eq!(insp.sources[0].headers, ["id", "name"]);
        assert_eq!(insp.sources[0].sample_rows[1][1], None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
