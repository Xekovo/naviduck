//! XML format codec supporting element-per-column and attribute-per-column export plus
//! streaming `quick-xml` inspection (with nested-XML flat-record warning) and import
//! (`F-IO-001` .. `F-IO-004`).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;

use gpui_kit::SharedString;
use naviduck_app_state::registry::{StreamExporter, TransferFormat};
use naviduck_model::transfer::{
    ByteSink, CancelFlag, ExportColumn, ExportDataset, ExportValue, FormatCapabilities, FormatMeta,
    FormatOptions, ImportInspection, ImportSourceInfo, SqlSyntax, TransferError, TransferStats,
    XmlOptions,
};
use quick_xml::Reader as XmlReader;
use quick_xml::events::{BytesStart, Event};
use rust_i18n::t;

use crate::encoding::{EncodedSink, EncodedWriter, TextEncoding, stream_decode_file};

use super::value_format::{ExportWriteDest, format_export_value, open_text_export_sink};

pub struct XmlFormat {
    meta: FormatMeta,
}

impl XmlFormat {
    pub fn new() -> Self {
        Self {
            meta: FormatMeta {
                id: "xml".to_string(),
                api_version: 1,
                name: "XML File (.xml)".to_string(),
                extensions: vec!["xml".to_string()],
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

impl Default for XmlFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferFormat for XmlFormat {
    fn meta(&self) -> &FormatMeta {
        &self.meta
    }

    fn display_name(&self) -> SharedString {
        t!("transfer.format.xml").to_string().into()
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
        let FormatOptions::Xml(opts) = options else {
            return Err(TransferError::InvalidOption(
                "XML codec requires XmlOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        write_xml_dataset(dataset, opts, encoding, writer, cancel)
    }

    fn begin_export_file(
        &self,
        target_path: &Path,
        options: &FormatOptions,
        encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn SqlSyntax>>,
        cancel: &CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, TransferError> {
        let FormatOptions::Xml(opts) = options else {
            return Err(TransferError::InvalidOption(
                "XML codec requires XmlOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        Ok(Box::new(XmlStreamExporter::open(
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
            FormatOptions::Xml(x) => x.clone(),
            _ => XmlOptions::default(),
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        inspect_xml_file(path, &opts, encoding)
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
        let FormatOptions::Xml(opts) = options else {
            return Err(TransferError::InvalidOption(
                "XML import requires XmlOptions".into(),
            ));
        };
        let encoding = TextEncoding::from_label(encoding_label)?;
        let record_tag = if !source_id.is_empty() && source_id != "default" {
            source_id.to_string()
        } else if !opts.record_tag.trim().is_empty() {
            opts.record_tag.trim().to_string()
        } else {
            "RECORD".to_string()
        };
        stream_xml_file(
            path,
            &record_tag,
            opts,
            encoding,
            chunk_size,
            cancel,
            on_chunk,
        )
    }
}

pub fn write_xml_dataset(
    dataset: &ExportDataset,
    opts: &XmlOptions,
    encoding: TextEncoding,
    sink: ByteSink<'_>,
    cancel: &CancelFlag,
) -> Result<TransferStats, TransferError> {
    if dataset.columns.is_empty() {
        return Err(TransferError::InvalidOption(
            "cannot export result set with no columns".into(),
        ));
    }
    let root_tag = sanitize_xml_tag(&opts.root_tag, "RECORDS");
    let record_tag = sanitize_xml_tag(&opts.record_tag, "RECORD");
    let mut enc = EncodedWriter::new(encoding, sink, false);
    enc.write_str(&format!(
        "<?xml version=\"1.0\" encoding=\"{}\"?>\n<{root_tag}>\n",
        xml_encoding_decl(encoding)
    ))?;

    let mut row_buf = String::with_capacity(256);
    let mut rows_written = 0u64;
    for row in &dataset.rows {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        format_xml_record(&mut row_buf, &record_tag, &dataset.columns, row, opts);
        enc.write_str(&row_buf)?;
        rows_written += 1;
    }

    enc.write_str(&format!("</{root_tag}>\n"))?;
    let bytes_written = enc.finish()?;
    Ok(TransferStats {
        rows_written,
        bytes_written,
    })
}

struct XmlStreamExporter {
    sink: Option<EncodedSink<ExportWriteDest>>,
    opts: XmlOptions,
    root_tag: String,
    record_tag: String,
    columns: Vec<ExportColumn>,
    wrote_header: bool,
    rows_written: u64,
    row_buf: String,
}

impl XmlStreamExporter {
    fn open(
        target_path: &Path,
        opts: XmlOptions,
        encoding: TextEncoding,
    ) -> Result<Self, TransferError> {
        let root_tag = sanitize_xml_tag(&opts.root_tag, "RECORDS");
        let record_tag = sanitize_xml_tag(&opts.record_tag, "RECORD");
        let (mut sink, _) = open_text_export_sink(target_path, encoding, false, false)?;
        sink.write_str(&format!(
            "<?xml version=\"1.0\" encoding=\"{}\"?>\n<{root_tag}>\n",
            xml_encoding_decl(encoding)
        ))?;
        Ok(Self {
            sink: Some(sink),
            opts,
            root_tag,
            record_tag,
            columns: Vec::new(),
            wrote_header: true,
            rows_written: 0,
            row_buf: String::with_capacity(256),
        })
    }
}

impl StreamExporter for XmlStreamExporter {
    fn begin_object(&mut self, _name: &str, columns: &[ExportColumn]) -> Result<(), TransferError> {
        if columns.is_empty() {
            return Err(TransferError::InvalidOption(
                "cannot export object with no columns".into(),
            ));
        }
        self.columns = columns.to_vec();
        Ok(())
    }

    fn write_rows(&mut self, rows: &[Vec<ExportValue>]) -> Result<u64, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        let mut count = 0u64;
        for row in rows {
            format_xml_record(
                &mut self.row_buf,
                &self.record_tag,
                &self.columns,
                row,
                &self.opts,
            );
            sink.write_str(&self.row_buf)?;
            count += 1;
        }
        self.rows_written += count;
        Ok(count)
    }

    fn finish(mut self: Box<Self>) -> Result<TransferStats, TransferError> {
        let sink = self.sink.as_mut().expect("sink present");
        if self.wrote_header {
            sink.write_str(&format!("</{}>\n", self.root_tag))?;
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

fn xml_encoding_decl(encoding: TextEncoding) -> &'static str {
    match encoding {
        TextEncoding::Auto | TextEncoding::Utf8 | TextEncoding::Utf8Bom => "UTF-8",
        other => other.label(),
    }
}

fn format_xml_record(
    out: &mut String,
    record_tag: &str,
    columns: &[ExportColumn],
    row: &[ExportValue],
    opts: &XmlOptions,
) {
    out.clear();
    if opts.use_attributes {
        out.push_str("  <");
        out.push_str(record_tag);
        for (idx, col) in columns.iter().enumerate() {
            let val = row.get(idx).unwrap_or(&ExportValue::Null);
            if matches!(val, ExportValue::Null) {
                continue;
            }
            let attr = sanitize_xml_tag(&col.name, &format!("col_{idx}"));
            let text = format_export_value(val, &opts.data_format, "");
            out.push(' ');
            out.push_str(&attr);
            out.push_str("=\"");
            push_xml_escaped(out, &text);
            out.push('"');
        }
        out.push_str(" />\n");
    } else {
        out.push_str("  <");
        out.push_str(record_tag);
        out.push_str(">\n");
        for (idx, col) in columns.iter().enumerate() {
            let val = row.get(idx).unwrap_or(&ExportValue::Null);
            let tag = sanitize_xml_tag(&col.name, &format!("col_{idx}"));
            if matches!(val, ExportValue::Null) {
                out.push_str(&format!("    <{tag} xsi:nil=\"true\" />\n"));
            } else {
                let text = format_export_value(val, &opts.data_format, "");
                out.push_str("    <");
                out.push_str(&tag);
                out.push('>');
                push_xml_escaped(out, &text);
                out.push_str("</");
                out.push_str(&tag);
                out.push_str(">\n");
            }
        }
        out.push_str("  </");
        out.push_str(record_tag);
        out.push_str(">\n");
    }
}

fn push_xml_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}

fn sanitize_xml_tag(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    let mut out = String::with_capacity(trimmed.len());
    for (idx, ch) in trimmed.chars().enumerate() {
        let valid = if idx == 0 {
            ch.is_alphabetic() || ch == '_'
        } else {
            ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.')
        };
        if valid {
            out.push(ch);
        } else if idx == 0 {
            out.push('_');
            if ch.is_alphanumeric() {
                out.push(ch);
            }
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.to_ascii_lowercase().starts_with("xml") {
        format!("f_{out}")
    } else {
        out
    }
}

#[derive(Default)]
struct XmlRecordCollector {
    records: Vec<BTreeMap<String, Option<String>>>,
    headers: Vec<String>,
    nested_detected: bool,
}

fn parse_xml_records(
    xml: &str,
    record_tag: &str,
    treat_attrs_as_fields: bool,
) -> Result<(Vec<String>, XmlRecordCollector), TransferError> {
    let mut reader = XmlReader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut depth = 0usize;
    let mut max_depth = 0usize;
    let mut tag_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut tag_depths: BTreeMap<String, usize> = BTreeMap::new();
    let mut current_record: Option<(usize, BTreeMap<String, Option<String>>)> = None;
    let mut current_field: Option<(String, bool, String)> = None;
    let mut collector = XmlRecordCollector::default();

    let push_header = |headers: &mut Vec<String>, name: &str| {
        if !headers.iter().any(|h| h == name) {
            headers.push(name.to_string());
        }
    };

    let collect_attrs = |e: &BytesStart<'_>| -> Result<Vec<(String, String)>, TransferError> {
        let mut attrs = Vec::new();
        for attr in e.attributes() {
            let attr = attr
                .map_err(|err| TransferError::InvalidOption(format!("XML parse error: {err}")))?;
            let k = attr.key.as_ref().to_owned();
            let v = attr
                .normalized_value(quick_xml::XmlVersion::default())
                .map_err(|err| TransferError::InvalidOption(format!("XML attr error: {err}")))?
                .into_owned();
            attrs.push((k, v));
        }
        Ok(attrs)
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                max_depth = max_depth.max(depth);
                let tag = e.local_name().as_ref().to_owned();
                if depth >= 2 {
                    *tag_counts.entry(tag.clone()).or_insert(0) += 1;
                    tag_depths.entry(tag.clone()).or_insert(depth);
                }

                if current_record.is_none() && tag == record_tag {
                    let mut map = BTreeMap::new();
                    if treat_attrs_as_fields {
                        for (k, v) in collect_attrs(e)? {
                            push_header(&mut collector.headers, &k);
                            map.insert(k, Some(v));
                        }
                    }
                    current_record = Some((depth, map));
                } else if let Some((rec_depth, _)) = &current_record {
                    if depth == rec_depth + 1 {
                        let attrs = collect_attrs(e)?;
                        let is_nil = attrs
                            .iter()
                            .any(|(k, v)| k.ends_with("nil") && v.eq_ignore_ascii_case("true"));
                        current_field = Some((tag, is_nil, String::new()));
                    } else if depth > rec_depth + 1 {
                        collector.nested_detected = true;
                    }
                }
            }
            Ok(Event::Empty(ref e)) => {
                let d = depth + 1;
                max_depth = max_depth.max(d);
                let tag = e.local_name().as_ref().to_owned();
                if d >= 2 {
                    *tag_counts.entry(tag.clone()).or_insert(0) += 1;
                    tag_depths.entry(tag.clone()).or_insert(d);
                }
                if current_record.is_none() && tag == record_tag {
                    let mut map = BTreeMap::new();
                    if treat_attrs_as_fields {
                        for (k, v) in collect_attrs(e)? {
                            push_header(&mut collector.headers, &k);
                            map.insert(k, Some(v));
                        }
                    }
                    collector.records.push(map);
                } else if let Some((rec_depth, map)) = &mut current_record
                    && d == *rec_depth + 1
                {
                    let attrs = collect_attrs(e)?;
                    let is_nil = attrs
                        .iter()
                        .any(|(k, v)| k.ends_with("nil") && v.eq_ignore_ascii_case("true"));
                    push_header(&mut collector.headers, &tag);
                    map.insert(tag, if is_nil { None } else { Some(String::new()) });
                }
            }
            Ok(Event::Text(ref e)) => {
                if let Some((_, _, buf)) = &mut current_field {
                    let raw = e.xml_content(quick_xml::XmlVersion::default());
                    let decoded = quick_xml::escape::unescape(&raw).map_err(|err| {
                        TransferError::InvalidOption(format!("XML text error: {err}"))
                    })?;
                    buf.push_str(&decoded);
                }
            }
            Ok(Event::CData(ref e)) => {
                if let Some((_, _, buf)) = &mut current_field {
                    buf.push_str(e.as_ref());
                }
            }
            Ok(Event::End(_)) => {
                if let Some((rec_depth, mut map)) = current_record.take() {
                    if depth == rec_depth {
                        collector.records.push(map);
                    } else {
                        if depth == rec_depth + 1
                            && let Some((field, is_nil, text)) = current_field.take()
                        {
                            push_header(&mut collector.headers, &field);
                            map.insert(field, if is_nil { None } else { Some(text) });
                        }
                        current_record = Some((rec_depth, map));
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(TransferError::InvalidOption(format!(
                    "XML parse error: {err}"
                )));
            }
            _ => {}
        }
    }

    if max_depth > 3 {
        collector.nested_detected = true;
    }

    let mut available_tags: Vec<(String, usize)> = tag_counts
        .into_iter()
        .filter(|(t, _)| tag_depths.get(t).copied().unwrap_or(2) >= 2)
        .collect();
    available_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let tag_names: Vec<String> = available_tags.into_iter().map(|(t, _)| t).collect();
    Ok((tag_names, collector))
}

fn inspect_xml_file(
    path: &Path,
    opts: &XmlOptions,
    encoding: TextEncoding,
) -> Result<ImportInspection, TransferError> {
    let cancel = CancelFlag::new(false);
    let mut xml = String::new();
    stream_decode_file(path, encoding, &cancel, |chunk| {
        xml.push_str(chunk);
        Ok(())
    })?;

    let mut chosen_tag = if !opts.record_tag.trim().is_empty() {
        opts.record_tag.trim().to_string()
    } else {
        "RECORD".to_string()
    };
    let (available_tags, mut collector) =
        parse_xml_records(&xml, &chosen_tag, opts.treat_attrs_as_fields)?;

    if collector.records.is_empty()
        && let Some(first_tag) = available_tags.first()
        && first_tag != &chosen_tag
    {
        chosen_tag = first_tag.clone();
        let (_, second) = parse_xml_records(&xml, &chosen_tag, opts.treat_attrs_as_fields)?;
        collector = second;
    }

    if collector.records.is_empty() {
        return Err(TransferError::InvalidOption(format!(
            "no <{chosen_tag}> records found in '{}'",
            path.display()
        )));
    }

    let mut warnings = Vec::new();
    if collector.nested_detected {
        warnings.push(t!("transfer.wizard.xml_nested_warning").to_string());
    }

    let headers = collector.headers;
    let sample_rows = collector
        .records
        .iter()
        .take(20)
        .map(|m| {
            headers
                .iter()
                .map(|h| m.get(h).cloned().flatten())
                .collect()
        })
        .collect();

    Ok(ImportInspection {
        sources: vec![ImportSourceInfo {
            source_id: chosen_tag.clone(),
            display_name: chosen_tag,
            headers,
            sample_rows,
            row_count_hint: Some(collector.records.len() as u64),
        }],
        available_tags,
        detected_delimiter: None,
        warnings,
    })
}

#[allow(clippy::type_complexity)]
fn stream_xml_file(
    path: &Path,
    record_tag: &str,
    opts: &XmlOptions,
    encoding: TextEncoding,
    chunk_size: usize,
    cancel: &CancelFlag,
    on_chunk: &mut dyn FnMut(&[Vec<Option<String>>]) -> Result<(), TransferError>,
) -> Result<u64, TransferError> {
    let mut xml = String::new();
    stream_decode_file(path, encoding, cancel, |chunk| {
        xml.push_str(chunk);
        Ok(())
    })?;
    let (_, collector) = parse_xml_records(&xml, record_tag, opts.treat_attrs_as_fields)?;
    let headers = collector.headers;
    let chunk_size = chunk_size.max(1);
    let mut batch = Vec::with_capacity(chunk_size);
    let mut total = 0u64;
    for rec in collector.records {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        batch.push(
            headers
                .iter()
                .map(|h| rec.get(h).cloned().flatten())
                .collect(),
        );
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
    fn xml_attributes_and_elements_round_trip() {
        let dir = std::env::temp_dir().join(format!("naviduck-xml-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("attrs.xml");

        let opts = XmlOptions {
            use_attributes: true,
            treat_attrs_as_fields: true,
            ..Default::default()
        };
        let mut exp = XmlStreamExporter::open(&path, opts.clone(), TextEncoding::Utf8).unwrap();
        exp.begin_object(
            "items",
            &[
                ExportColumn {
                    name: "id".into(),
                    sql_type: None,
                    kind: ExportColumnKind::Integer,
                },
                ExportColumn {
                    name: "label".into(),
                    sql_type: None,
                    kind: ExportColumnKind::Text,
                },
            ],
        )
        .unwrap();
        exp.write_rows(&[
            vec![
                ExportValue::Int(7),
                ExportValue::Text("A < B & \"C\"".into()),
            ],
            vec![ExportValue::Int(8), ExportValue::Null],
        ])
        .unwrap();
        Box::new(exp).finish().unwrap();

        let fmt = XmlFormat::new();
        let insp = fmt
            .inspect_import_path(&path, &FormatOptions::Xml(opts), "UTF-8")
            .unwrap();
        assert_eq!(insp.sources[0].headers, ["id", "label"]);
        assert_eq!(
            insp.sources[0].sample_rows[0][1].as_deref(),
            Some("A < B & \"C\"")
        );
        assert_eq!(insp.sources[0].sample_rows[1][1], None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
