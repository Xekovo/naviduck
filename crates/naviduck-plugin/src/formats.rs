//! Plugin format adapters registered in `FormatRegistry` (`03-plugin-api.md` section 6).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use base64::Engine as _;
use gpui_kit::SharedString;
use gpui_shell::{HostObject, HostValue};
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::plugins::{PluginFormatDecl, SUPPORTED_PLUGIN_API};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportColumn, ExportColumnKind, ExportDataset, ExportSelection,
    ExportValue, FormatCapabilities, FormatMeta, FormatOptionSchema, FormatOptions,
    ImportInspection, ImportSourceInfo, SqlSyntax, TransferError, TransferStats,
};

use crate::bridge::{
    BRIDGE_IDLE_TIMEOUT, PluginBridge, StreamChunk, StreamReceiver, host_value_to_json,
    json_to_host_value,
};

const EXPORT_ROW_CHUNK_SIZE: usize = 500;
const IMPORT_INSPECT_MAX_BYTES: usize = 512 * 1024;
const IMPORT_STREAM_FILE_CHUNK_BYTES: usize = 64 * 1024;

/// Format adapter delegating serialization and parsing to an active JS plugin via `PluginBridge`.
pub struct PluginTransferFormat {
    local_id: String,
    meta: FormatMeta,
    fallback_name: SharedString,
    localized_titles: BTreeMap<String, SharedString>,
    options_schema: Vec<FormatOptionSchema>,
    bridge: PluginBridge,
}

impl PluginTransferFormat {
    pub fn from_decl(plugin_id: &str, decl: &PluginFormatDecl, bridge: PluginBridge) -> Self {
        let full_id = format!("{plugin_id}/{}", decl.id);
        let extensions: Vec<String> = decl
            .extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_owned())
            .filter(|e| !e.is_empty())
            .collect();

        let fallback_name = decl
            .titles
            .get("en")
            .cloned()
            .unwrap_or_else(|| decl.name.clone());
        let localized_titles: BTreeMap<String, SharedString> = decl
            .titles
            .iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(k, v)| (k.clone(), SharedString::from(v.clone())))
            .collect();

        let meta = FormatMeta {
            id: full_id,
            api_version: decl.api_version.unwrap_or(SUPPORTED_PLUGIN_API),
            name: fallback_name.clone(),
            extensions,
            capabilities: FormatCapabilities {
                import: decl.import,
                export: decl.export,
                result_set_export: decl.result_set_export,
                requires_dialect: decl.requires_dialect,
                supports_encoding: decl.supports_encoding,
                multi_object_same_file: decl.multi_object_same_file,
                supports_append: decl.supports_append,
                ..Default::default()
            },
        };

        Self {
            local_id: decl.id.clone(),
            meta,
            fallback_name: SharedString::from(fallback_name),
            localized_titles,
            options_schema: decl.options_schema.clone(),
            bridge,
        }
    }

    fn resolved_options_json(&self, options: &FormatOptions) -> HostValue {
        let base = match options {
            FormatOptions::CustomJson(raw) => serde_json::from_str::<serde_json::Value>(raw)
                .ok()
                .filter(|v| v.is_object())
                .unwrap_or_else(|| serde_json::Value::Object(Default::default())),
            other => serde_json::to_value(other)
                .unwrap_or_else(|_| serde_json::Value::Object(Default::default())),
        };
        let mut map = match base {
            serde_json::Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        for field in &self.options_schema {
            if !map.contains_key(&field.key)
                && let Some(default_val) = &field.default
            {
                map.insert(field.key.clone(), default_val.clone());
            }
        }
        json_to_host_value(&serde_json::Value::Object(map))
    }

    fn ensure_api_supported(&self) -> Result<(), TransferError> {
        if self.meta.api_version != SUPPORTED_PLUGIN_API {
            return Err(TransferError::UnsupportedFormat(format!(
                "{} requires API v{}, supported v{}",
                self.meta.id, self.meta.api_version, SUPPORTED_PLUGIN_API
            )));
        }
        Ok(())
    }
}

impl TransferFormat for PluginTransferFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        let locale = rust_i18n::locale();
        let locale_str: &str = &locale;
        if let Some(exact) = self.localized_titles.get(locale_str) {
            return exact.clone();
        }
        if let Some((prefix, _)) = locale_str.split_once('-')
            && let Some(lang) = self.localized_titles.get(prefix)
        {
            return lang.clone();
        }
        self.fallback_name.clone()
    }

    fn options_schema(&self) -> &[FormatOptionSchema] {
        &self.options_schema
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
        self.ensure_api_supported()?;
        if !self.meta.capabilities.result_set_export {
            return Err(TransferError::UnsupportedFeature(format!(
                "result-set export is not supported by {}",
                self.meta.id
            )));
        }

        let (req_id, rx) = self.bridge.open_stream("fmt-exp");
        let opts_val = self.resolved_options_json(options);

        let mut begin = HostObject::new()
            .field("id", req_id.as_str())
            .field("type", "format")
            .field("kind", "export.begin")
            .field("format", self.local_id.as_str())
            .field("table_name", "result")
            .field("encoding", encoding_label)
            .field("options", opts_val)
            .field("columns", columns_to_host_value(&dataset.columns));
        if let Some(sel) = dataset.selection {
            begin = begin.field("selection", selection_to_host_value(sel));
        }

        self.bridge
            .push_event(HostValue::from(begin))
            .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;

        for slice in dataset.rows.chunks(EXPORT_ROW_CHUNK_SIZE) {
            if cancel.load(Ordering::Relaxed) {
                self.bridge.push_cancel(&req_id);
                return Err(TransferError::Cancelled);
            }
            let chunk_ev = HostObject::new()
                .field("id", req_id.as_str())
                .field("type", "format")
                .field("kind", "export.chunk")
                .field("format", self.local_id.as_str())
                .field("table_name", "result")
                .field("rows", rows_to_host_value(slice));
            self.bridge
                .push_event(HostValue::from(chunk_ev))
                .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;
        }

        let finish_ev = HostObject::new()
            .field("id", req_id.as_str())
            .field("type", "format")
            .field("kind", "export.finish")
            .field("format", self.local_id.as_str())
            .field("table_name", "result");
        self.bridge
            .push_event(HostValue::from(finish_ev))
            .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;

        let mut bytes_written = 0u64;
        let mut reported_rows = dataset.rows.len() as u64;
        loop {
            match rx.recv_chunk(cancel, BRIDGE_IDLE_TIMEOUT)? {
                Some(StreamChunk::Bytes(bytes)) => {
                    writer.write_all(&bytes)?;
                    bytes_written = bytes_written.saturating_add(bytes.len() as u64);
                }
                Some(StreamChunk::Rows(_))
                | Some(StreamChunk::Columns(_))
                | Some(StreamChunk::ResultMeta { .. }) => {}
                Some(StreamChunk::End { rows, .. }) => {
                    if rows > 0 {
                        reported_rows = rows;
                    }
                    break;
                }
                Some(StreamChunk::Error { message, .. }) => {
                    return Err(TransferError::Io(std::io::Error::other(message)));
                }
                None => break,
            }
        }
        writer.flush()?;

        Ok(TransferStats {
            rows_written: reported_rows,
            bytes_written,
        })
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        self.ensure_api_supported()?;
        if !self.meta.capabilities.export {
            return Err(TransferError::UnsupportedFeature(format!(
                "file export is not supported by {}",
                self.meta.id
            )));
        }

        let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        let temp_name = format!(
            ".{}.naviduck-tmp-{}",
            target_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("export"),
            uuid::Uuid::new_v4().simple()
        );
        let temp_path = parent.join(temp_name);
        let file = File::create(&temp_path)?;
        let (req_id, rx) = self.bridge.open_stream("fmt-file");

        Ok(Box::new(PluginStreamExporter {
            local_id: self.local_id.clone(),
            bridge: self.bridge.clone(),
            req_id,
            rx,
            options_val: self.resolved_options_json(options),
            encoding_label: encoding_label.to_owned(),
            target_path: target_path.to_path_buf(),
            temp_path: Some(temp_path),
            writer: Some(BufWriter::new(file)),
            current_table: None,
            rows_written: 0,
            bytes_written: 0,
            cancel_hint: cancel.load(Ordering::Relaxed),
        }))
    }

    fn inspect_import_path(
        &self,
        path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
    ) -> Result<ImportInspection, TransferError> {
        self.ensure_api_supported()?;
        if !self.meta.capabilities.import {
            return Err(TransferError::UnsupportedFeature(format!(
                "import is not supported by {}",
                self.meta.id
            )));
        }

        let mut file = File::open(path)?;
        let total_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut buf = vec![0u8; IMPORT_INSPECT_MAX_BYTES];
        let read_len = file.read(&mut buf)?;
        buf.truncate(read_len);
        let preview_eof = (read_len as u64) >= total_len;
        let sample_b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
        let sample_text = String::from_utf8_lossy(&buf).into_owned();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("import")
            .to_owned();

        let ev = HostObject::new()
            .field("type", "format")
            .field("kind", "import.inspect")
            .field("format", self.local_id.as_str())
            .field("file_name", file_name.as_str())
            .field("byte_len", total_len as f64)
            .field("encoding", encoding_label)
            .field("options", self.resolved_options_json(options))
            .field("sample_base64", sample_b64.as_str())
            .field("sample_text", sample_text.as_str())
            .field("preview_eof", preview_eof);

        let (_req_id, waiter) = self
            .bridge
            .send_unary("fmt-ins", ev)
            .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;
        let reply = waiter.recv_timeout(BRIDGE_IDLE_TIMEOUT)?;
        parse_import_inspection(&reply)
    }

    fn stream_import_source(
        &self,
        path: &Path,
        source_id: &str,
        options: &FormatOptions,
        encoding_label: &str,
        chunk_size: usize,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
    ) -> Result<u64, TransferError> {
        self.ensure_api_supported()?;
        if !self.meta.capabilities.import {
            return Err(TransferError::UnsupportedFeature(format!(
                "streaming import is not supported by {}",
                self.meta.id
            )));
        }

        let mut file = File::open(path)?;
        let (req_id, rx) = self.bridge.open_stream("fmt-imp");
        let begin = HostObject::new()
            .field("id", req_id.as_str())
            .field("type", "format")
            .field("kind", "import.stream.begin")
            .field("format", self.local_id.as_str())
            .field("source_id", source_id)
            .field("encoding", encoding_label)
            .field("options", self.resolved_options_json(options))
            .field("chunk_size", chunk_size as f64);
        self.bridge
            .push_event(HostValue::from(begin))
            .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;

        let mut buf = vec![0u8; IMPORT_STREAM_FILE_CHUNK_BYTES];
        let mut seq = 0u64;
        let mut total_bytes = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                self.bridge.push_cancel(&req_id);
                return Err(TransferError::Cancelled);
            }
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total_bytes = total_bytes.saturating_add(n as u64);
            let slice = &buf[..n];
            let chunk_b64 = base64::engine::general_purpose::STANDARD.encode(slice);
            let chunk_text = String::from_utf8_lossy(slice).into_owned();
            let ev = HostObject::new()
                .field("id", req_id.as_str())
                .field("type", "format")
                .field("kind", "import.stream.chunk")
                .field("format", self.local_id.as_str())
                .field("source_id", source_id)
                .field("seq", seq as f64)
                .field("eof", false)
                .field("bytes_base64", chunk_b64.as_str())
                .field("text", chunk_text.as_str());
            seq = seq.saturating_add(1);
            self.bridge
                .push_event(HostValue::from(ev))
                .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;
        }

        let end = HostObject::new()
            .field("id", req_id.as_str())
            .field("type", "format")
            .field("kind", "import.stream.end")
            .field("format", self.local_id.as_str())
            .field("source_id", source_id)
            .field("total_bytes", total_bytes as f64);
        self.bridge
            .push_event(HostValue::from(end))
            .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;

        let mut total_rows = 0u64;
        loop {
            match rx.recv_chunk(cancel, BRIDGE_IDLE_TIMEOUT)? {
                Some(StreamChunk::Rows(rows)) => {
                    if !rows.is_empty() {
                        total_rows = total_rows.saturating_add(rows.len() as u64);
                        on_chunk(&rows)?;
                    }
                }
                Some(StreamChunk::Bytes(_))
                | Some(StreamChunk::Columns(_))
                | Some(StreamChunk::ResultMeta { .. }) => {}
                Some(StreamChunk::End { rows, .. }) => {
                    if rows > total_rows {
                        total_rows = rows;
                    }
                    break;
                }
                Some(StreamChunk::Error { message, .. }) => {
                    return Err(TransferError::Io(std::io::Error::other(message)));
                }
                None => break,
            }
        }
        Ok(total_rows)
    }
}

struct PluginStreamExporter {
    local_id: String,
    bridge: PluginBridge,
    req_id: String,
    rx: StreamReceiver,
    options_val: HostValue,
    encoding_label: String,
    target_path: PathBuf,
    temp_path: Option<PathBuf>,
    writer: Option<BufWriter<File>>,
    current_table: Option<String>,
    rows_written: u64,
    bytes_written: u64,
    cancel_hint: bool,
}

impl PluginStreamExporter {
    fn drain_ready_chunks(&mut self) -> Result<bool, TransferError> {
        // Drain any chunks already sent by JS without waiting or timing out before `finish()`.
        let mut finished = false;
        while let Some(chunk) = self.rx.try_recv_chunk()? {
            match chunk {
                StreamChunk::Bytes(bytes) => {
                    if let Some(writer) = self.writer.as_mut() {
                        writer.write_all(&bytes)?;
                        self.bytes_written = self.bytes_written.saturating_add(bytes.len() as u64);
                    }
                }
                StreamChunk::Rows(_) | StreamChunk::Columns(_) | StreamChunk::ResultMeta { .. } => {
                }
                StreamChunk::End { .. } => {
                    finished = true;
                    break;
                }
                StreamChunk::Error { message, .. } => {
                    return Err(TransferError::Io(std::io::Error::other(message)));
                }
            }
        }
        Ok(finished)
    }
}

impl StreamExporter for PluginStreamExporter {
    fn begin_object(&mut self, name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        self.current_table = Some(name.to_owned());
        let ev = HostObject::new()
            .field("id", self.req_id.as_str())
            .field("type", "format")
            .field("kind", "export.begin")
            .field("format", self.local_id.as_str())
            .field("table_name", name)
            .field("encoding", self.encoding_label.as_str())
            .field("options", self.options_val.clone())
            .field("columns", columns_to_host_value(columns));
        self.bridge
            .push_event(HostValue::from(ev))
            .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let table = self.current_table.as_deref().unwrap_or("result");
        for slice in rows.chunks(EXPORT_ROW_CHUNK_SIZE) {
            let ev = HostObject::new()
                .field("id", self.req_id.as_str())
                .field("type", "format")
                .field("kind", "export.chunk")
                .field("format", self.local_id.as_str())
                .field("table_name", table)
                .field("rows", rows_to_host_value(slice));
            self.bridge
                .push_event(HostValue::from(ev))
                .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;
        }
        self.rows_written = self.rows_written.saturating_add(rows.len() as u64);
        let _ = self.drain_ready_chunks();
        Ok(rows.len() as u64)
    }

    fn finish(mut self: Box<Self>) -> Result<TransferStats, TransferError> {
        let table = self.current_table.as_deref().unwrap_or("result");
        let finish_ev = HostObject::new()
            .field("id", self.req_id.as_str())
            .field("type", "format")
            .field("kind", "export.finish")
            .field("format", self.local_id.as_str())
            .field("table_name", table);
        self.bridge
            .push_event(HostValue::from(finish_ev))
            .map_err(|err| TransferError::Io(std::io::Error::other(err)))?;

        let cancel = CancelFlag::new(self.cancel_hint);
        loop {
            match self.rx.recv_chunk(&cancel, BRIDGE_IDLE_TIMEOUT)? {
                Some(StreamChunk::Bytes(bytes)) => {
                    if let Some(writer) = self.writer.as_mut() {
                        writer.write_all(&bytes)?;
                        self.bytes_written = self.bytes_written.saturating_add(bytes.len() as u64);
                    }
                }
                Some(StreamChunk::Rows(_))
                | Some(StreamChunk::Columns(_))
                | Some(StreamChunk::ResultMeta { .. }) => {}
                Some(StreamChunk::End { rows, .. }) => {
                    if rows > 0 {
                        self.rows_written = rows;
                    }
                    break;
                }
                Some(StreamChunk::Error { message, .. }) => {
                    return Err(TransferError::Io(std::io::Error::other(message)));
                }
                None => break,
            }
        }

        if let Some(mut writer) = self.writer.take() {
            writer.flush()?;
            drop(writer);
        }
        if let Some(temp_path) = self.temp_path.take() {
            std::fs::rename(&temp_path, &self.target_path)?;
        }

        Ok(TransferStats {
            rows_written: self.rows_written,
            bytes_written: self.bytes_written,
        })
    }
}

impl Drop for PluginStreamExporter {
    fn drop(&mut self) {
        self.writer.take();
        if let Some(temp_path) = self.temp_path.take() {
            let _ = std::fs::remove_file(temp_path);
        }
    }
}

fn columns_to_host_value(columns: &[ExportColumn]) -> HostValue {
    HostValue::Array(
        columns
            .iter()
            .map(|col| {
                let kind = match col.kind {
                    ExportColumnKind::Text => "text",
                    ExportColumnKind::Integer => "integer",
                    ExportColumnKind::Real => "real",
                    ExportColumnKind::Boolean => "boolean",
                    ExportColumnKind::Binary => "binary",
                    ExportColumnKind::DateTime => "datetime",
                    ExportColumnKind::Json => "json",
                    ExportColumnKind::Null => "null",
                };
                let mut obj = HostObject::new()
                    .field("name", col.name.as_str())
                    .field("kind", kind);
                if let Some(sql_type) = &col.sql_type {
                    obj = obj.field("sql_type", sql_type.as_str());
                } else {
                    obj = obj.field("sql_type", HostValue::Null);
                }
                HostValue::from(obj)
            })
            .collect(),
    )
}

fn selection_to_host_value(sel: ExportSelection) -> HostValue {
    HostValue::from(
        HostObject::new()
            .field("row_start", sel.row_start as f64)
            .field("row_end", sel.row_end as f64)
            .field("col_start", sel.col_start as f64)
            .field("col_end", sel.col_end as f64),
    )
}

fn rows_to_host_value(rows: &[Vec<ExportValue>]) -> HostValue {
    HostValue::Array(
        rows.iter()
            .map(|row| HostValue::Array(row.iter().map(export_value_to_host_value).collect()))
            .collect(),
    )
}

pub fn export_value_to_host_value(val: &ExportValue) -> HostValue {
    match val {
        ExportValue::Null => HostValue::Null,
        ExportValue::Text(s) => HostValue::Str(s.clone()),
        ExportValue::Int(i) => HostValue::Number(*i as f64),
        ExportValue::Numeric(s) => HostValue::Str(s.clone()),
        ExportValue::Bool(b) => HostValue::Bool(*b),
        ExportValue::Bytes(bytes) => HostValue::from(HostObject::new().field(
            "bytes_base64",
            base64::engine::general_purpose::STANDARD.encode(bytes),
        )),
    }
}

fn parse_import_inspection(reply: &HostValue) -> Result<ImportInspection, TransferError> {
    let json = host_value_to_json(reply);
    let Some(obj) = json.as_object() else {
        return Err(TransferError::Io(std::io::Error::other(
            "import inspection reply must be an object",
        )));
    };
    if obj.get("ok").and_then(|v| v.as_bool()) == Some(false)
        || obj.get("error").and_then(|v| v.as_str()).is_some()
    {
        let msg = obj
            .get("error")
            .or_else(|| obj.get("message"))
            .and_then(|v| v.as_str())
            .unwrap_or("plugin import inspection failed");
        return Err(TransferError::Io(std::io::Error::other(msg)));
    }

    let mut inspection = ImportInspection::default();
    if let Some(sources) = obj.get("sources").and_then(|v| v.as_array()) {
        for raw in sources {
            let Some(src) = raw.as_object() else {
                continue;
            };
            let source_id = src
                .get("source_id")
                .or_else(|| src.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("default")
                .to_owned();
            let display_name = src
                .get("display_name")
                .or_else(|| src.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or(&source_id)
                .to_owned();
            let headers = src
                .get("headers")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let sample_rows = src
                .get("sample_rows")
                .and_then(|v| v.as_array())
                .map(|rows| {
                    rows.iter()
                        .filter_map(|r| r.as_array())
                        .map(|cells| {
                            cells
                                .iter()
                                .map(|c| match c {
                                    serde_json::Value::Null => None,
                                    serde_json::Value::String(s) => Some(s.clone()),
                                    other => Some(other.to_string()),
                                })
                                .collect()
                        })
                        .collect()
                })
                .unwrap_or_default();
            let row_count_hint = src
                .get("row_count_hint")
                .or_else(|| src.get("estimated_rows"))
                .and_then(|v| v.as_u64());
            inspection.sources.push(ImportSourceInfo {
                source_id,
                display_name,
                headers,
                sample_rows,
                row_count_hint,
            });
        }
    }
    if let Some(warnings) = obj.get("warnings").and_then(|v| v.as_array()) {
        inspection.warnings = warnings
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    Ok(inspection)
}
