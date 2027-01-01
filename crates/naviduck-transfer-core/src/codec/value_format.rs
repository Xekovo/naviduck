//! Shared cell formatting, date/number/binary parsing, and atomic/append output helpers
//! shared across all built-in transfer format codecs (`F-IO-001` .. `F-IO-004`).

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use naviduck_model::transfer::{
    BinaryEncoding, DataFormatOptions, DateOrder, ExportValue, TransferError,
};
use naviduck_util::sql_type::{TypeKind, type_kind};

use crate::encoding::{EncodedSink, TextEncoding, validate_append_compatibility};
use crate::io::AtomicFileWriter;

use super::hex_prefixed;

/// Destination stream for text-oriented exporters: atomic temp file swap on new/overwrite
/// files, or direct append handle when appending onto a compatible CSV/TXT file.
pub enum ExportWriteDest {
    Atomic(AtomicFileWriter),
    Append(BufWriter<File>),
}

impl ExportWriteDest {
    pub fn commit(self) -> io::Result<()> {
        match self {
            Self::Atomic(w) => w.commit(),
            Self::Append(mut w) => {
                w.flush()?;
                w.get_ref().sync_data()
            }
        }
    }
}

impl Write for ExportWriteDest {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Atomic(w) => w.write(buf),
            Self::Append(w) => w.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Atomic(w) => w.flush(),
            Self::Append(w) => w.flush(),
        }
    }
}

/// Opens a text export destination in either atomic-replace mode or verified append mode.
/// Returns `(encoded_sink, appending_to_nonempty_file)`.
pub fn open_text_export_sink(
    target_path: &Path,
    encoding: TextEncoding,
    append: bool,
    want_utf8_bom: bool,
) -> Result<(EncodedSink<ExportWriteDest>, bool), TransferError> {
    if append && target_path.exists() {
        let non_empty = validate_append_compatibility(target_path, encoding, want_utf8_bom)?;
        if non_empty {
            let file = OpenOptions::new().append(true).open(target_path)?;
            let dest = ExportWriteDest::Append(BufWriter::with_capacity(64 * 1024, file));
            return Ok((EncodedSink::new(encoding, dest, want_utf8_bom, true), true));
        }
    }
    let dest = ExportWriteDest::Atomic(AtomicFileWriter::create(target_path)?);
    Ok((
        EncodedSink::new(encoding, dest, want_utf8_bom, false),
        false,
    ))
}

/// Formats an [`ExportValue`] into text honoring [`DataFormatOptions`].
pub fn format_export_value(
    value: &ExportValue,
    df: &DataFormatOptions,
    null_marker: &str,
) -> String {
    match value {
        ExportValue::Null => null_marker.to_string(),
        ExportValue::Int(n) => {
            if df.blank_on_zero && *n == 0 {
                String::new()
            } else {
                n.to_string()
            }
        }
        ExportValue::Numeric(s) => {
            let trimmed = s.trim();
            if df.blank_on_zero && is_zero_numeric(trimmed) {
                return String::new();
            }
            if df.decimal_symbol != "." && !df.decimal_symbol.is_empty() {
                trimmed.replace('.', &df.decimal_symbol)
            } else {
                trimmed.to_string()
            }
        }
        ExportValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        ExportValue::Text(s) => format_temporal_or_text(s, df),
        ExportValue::Bytes(bytes) => format_binary_bytes(bytes, df.binary_encoding),
    }
}

pub fn format_binary_bytes(bytes: &[u8], encoding: BinaryEncoding) -> String {
    match encoding {
        BinaryEncoding::Base64 => BASE64_STANDARD.encode(bytes),
        BinaryEncoding::HexPrefix => hex_prefixed(bytes),
        BinaryEncoding::None => String::from_utf8(bytes.to_vec()).unwrap_or_default(),
    }
}

/// Returns a deterministic live preview string for Import Step 4 / Export Step 4.
pub fn format_datetime_preview(df: &DataFormatOptions) -> String {
    format_temporal_or_text("2026-04-09 08:05:09", df)
}

struct IsoDatePrefix<'a> {
    year: i32,
    month: u8,
    day: u8,
    time: Option<(u8, u8, u8, &'a str)>,
}

fn format_temporal_or_text(raw: &str, df: &DataFormatOptions) -> String {
    if is_default_temporal_format(df) {
        return raw.to_string();
    }
    let trimmed = raw.trim();
    if let Some(parts) = split_iso_date_prefix(trimmed) {
        let date_str = format_date_parts(parts.year, parts.month, parts.day, df);
        if let Some((hh, mm, ss, frac)) = parts.time {
            let time_str = format_time_parts(hh, mm, ss, frac, df);
            if df.date_before_time {
                format!("{date_str} {time_str}")
            } else {
                format!("{time_str} {date_str}")
            }
        } else {
            date_str
        }
    } else if let Some((hh, mm, ss, frac)) = parse_hms_only(trimmed) {
        format_time_parts(hh, mm, ss, frac, df)
    } else {
        raw.to_string()
    }
}

fn is_default_temporal_format(df: &DataFormatOptions) -> bool {
    df.zero_pad_date
        && df.date_order == DateOrder::Ymd
        && df.date_before_time
        && df.four_digit_year
        && df.date_separator == "-"
        && df.time_separator == ":"
}

fn format_date_parts(year: i32, month: u8, day: u8, df: &DataFormatOptions) -> String {
    let sep = if df.date_separator.is_empty() {
        "-"
    } else {
        df.date_separator.as_str()
    };
    let y = if df.four_digit_year {
        format!("{year:04}")
    } else {
        format!("{:02}", year.rem_euclid(100))
    };
    let m = if df.zero_pad_date {
        format!("{month:02}")
    } else {
        month.to_string()
    };
    let d = if df.zero_pad_date {
        format!("{day:02}")
    } else {
        day.to_string()
    };
    match df.date_order {
        DateOrder::Mdy => format!("{m}{sep}{d}{sep}{y}"),
        DateOrder::Dmy => format!("{d}{sep}{m}{sep}{y}"),
        DateOrder::Ymd => format!("{y}{sep}{m}{sep}{d}"),
        DateOrder::Ydm => format!("{y}{sep}{d}{sep}{m}"),
        DateOrder::Dym => format!("{d}{sep}{y}{sep}{m}"),
        DateOrder::Myd => format!("{m}{sep}{y}{sep}{d}"),
    }
}

fn format_time_parts(hh: u8, mm: u8, ss: u8, frac: &str, df: &DataFormatOptions) -> String {
    let sep = if df.time_separator.is_empty() {
        ":"
    } else {
        df.time_separator.as_str()
    };
    format!("{hh:02}{sep}{mm:02}{sep}{ss:02}{frac}")
}

fn is_zero_numeric(s: &str) -> bool {
    let s = s.trim_start_matches(['+', '-']);
    !s.is_empty() && s.bytes().all(|b| matches!(b, b'0' | b'.')) && s.bytes().any(|b| b == b'0')
}

fn split_iso_date_prefix(s: &str) -> Option<IsoDatePrefix<'_>> {
    let bytes = s.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i32 = s[0..4].parse().ok()?;
    let month: u8 = s[5..7].parse().ok()?;
    let day: u8 = s[8..10].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if bytes.len() == 10 {
        return Some(IsoDatePrefix {
            year,
            month,
            day,
            time: None,
        });
    }
    if !matches!(bytes[10], b' ' | b'T') {
        return None;
    }
    let time = Some(parse_hms_only(&s[11..])?);
    Some(IsoDatePrefix {
        year,
        month,
        day,
        time,
    })
}

fn parse_hms_only(s: &str) -> Option<(u8, u8, u8, &str)> {
    let bytes = s.as_bytes();
    if bytes.len() < 8 || bytes[2] != b':' || bytes[5] != b':' {
        return None;
    }
    let hh: u8 = s[0..2].parse().ok()?;
    let mm: u8 = s[3..5].parse().ok()?;
    let ss: u8 = s[6..8].parse().ok()?;
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let frac = &s[8..];
    if !frac.is_empty()
        && (!frac.starts_with('.') || !frac[1..].bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((hh, mm, ss, frac))
}

/// Converts a raw imported text cell into a typed [`ExportValue`] using destination column SQL
/// type semantics, [`DataFormatOptions`], and `null_for_empty`.
pub fn parse_import_cell(
    raw: Option<&str>,
    target_sql_type: &str,
    df: &DataFormatOptions,
    null_for_empty: bool,
) -> Result<ExportValue, TransferError> {
    let Some(text) = raw else {
        return Ok(ExportValue::Null);
    };
    if null_for_empty && text.is_empty() {
        return Ok(ExportValue::Null);
    }
    let trimmed = text.trim();
    let is_integer_type = {
        let base = target_sql_type
            .trim()
            .split(|ch: char| ch == '(' || ch.is_whitespace())
            .next()
            .unwrap_or("")
            .trim_end_matches("[]");
        matches!(
            base.to_ascii_lowercase().as_str(),
            "int"
                | "integer"
                | "tinyint"
                | "smallint"
                | "mediumint"
                | "bigint"
                | "int2"
                | "int4"
                | "int8"
                | "serial"
                | "smallserial"
                | "bigserial"
        )
    };
    match type_kind(target_sql_type) {
        TypeKind::Binary => {
            if trimmed.is_empty() {
                return Ok(if null_for_empty {
                    ExportValue::Null
                } else {
                    ExportValue::Bytes(Vec::new())
                });
            }
            let bytes = decode_binary_text(trimmed, df.binary_encoding)?;
            Ok(ExportValue::Bytes(bytes))
        }
        TypeKind::Bool => {
            if trimmed.is_empty() {
                return Ok(ExportValue::Null);
            }
            if matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "true" | "1" | "t" | "yes" | "y"
            ) {
                Ok(ExportValue::Bool(true))
            } else if matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "false" | "0" | "f" | "no" | "n"
            ) {
                Ok(ExportValue::Bool(false))
            } else {
                Ok(ExportValue::Text(text.to_string()))
            }
        }
        TypeKind::Number if is_integer_type => {
            if trimmed.is_empty() {
                return Ok(ExportValue::Null);
            }
            if let Ok(v) = trimmed.parse::<i64>() {
                Ok(ExportValue::Int(v))
            } else {
                let normalized = normalize_decimal(trimmed, df);
                if super::sql::is_plain_sql_number(&normalized) {
                    Ok(ExportValue::Numeric(normalized))
                } else {
                    Ok(ExportValue::Text(text.to_string()))
                }
            }
        }
        TypeKind::Number => {
            if trimmed.is_empty() {
                return Ok(ExportValue::Null);
            }
            let normalized = normalize_decimal(trimmed, df);
            if super::sql::is_plain_sql_number(&normalized) {
                Ok(ExportValue::Numeric(normalized))
            } else {
                Ok(ExportValue::Text(text.to_string()))
            }
        }
        TypeKind::Time => {
            if trimmed.is_empty() {
                return Ok(ExportValue::Null);
            }
            Ok(ExportValue::Text(normalize_temporal_input(trimmed, df)))
        }
        _ => Ok(ExportValue::Text(text.to_string())),
    }
}

fn normalize_decimal(s: &str, df: &DataFormatOptions) -> String {
    if df.decimal_symbol.is_empty() || df.decimal_symbol == "." {
        s.to_string()
    } else {
        s.replace(&df.decimal_symbol, ".")
    }
}

fn decode_binary_text(s: &str, mode: BinaryEncoding) -> Result<Vec<u8>, TransferError> {
    match mode {
        BinaryEncoding::Base64 => BASE64_STANDARD
            .decode(s.as_bytes())
            .map_err(|e| TransferError::InvalidOption(format!("invalid Base64 binary cell: {e}"))),
        BinaryEncoding::HexPrefix => {
            let clean = s
                .strip_prefix("0x")
                .or_else(|| s.strip_prefix("0X"))
                .unwrap_or(s);
            hex::decode(clean)
                .map_err(|e| TransferError::InvalidOption(format!("invalid hex binary cell: {e}")))
        }
        BinaryEncoding::None => Ok(s.as_bytes().to_vec()),
    }
}

/// Normalizes date/time input strings configured with custom separators/order into ISO strings.
pub fn normalize_temporal_input(trimmed: &str, df: &DataFormatOptions) -> String {
    if is_default_temporal_format(df) {
        return trimmed.to_string();
    }
    let date_sep = if df.date_separator.is_empty() {
        "-"
    } else {
        df.date_separator.as_str()
    };
    let time_sep = if df.time_separator.is_empty() {
        ":"
    } else {
        df.time_separator.as_str()
    };

    if let Some((left, right)) = trimmed.split_once(' ') {
        let (date_raw, time_raw) = if df.date_before_time {
            (left.trim(), right.trim())
        } else {
            (right.trim(), left.trim())
        };
        if let (Some(d), Some(t)) = (
            parse_date_with_order(date_raw, date_sep, df.date_order),
            parse_time_with_sep(time_raw, time_sep),
        ) {
            return format!("{d} {t}");
        }
    }
    if let Some(d) = parse_date_with_order(trimmed, date_sep, df.date_order) {
        return d;
    }
    if let Some(t) = parse_time_with_sep(trimmed, time_sep) {
        return t;
    }
    trimmed.to_string()
}

fn parse_date_with_order(s: &str, sep: &str, order: DateOrder) -> Option<String> {
    let parts: Vec<&str> = s.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    let a: i32 = parts[0].trim().parse().ok()?;
    let b: i32 = parts[1].trim().parse().ok()?;
    let c: i32 = parts[2].trim().parse().ok()?;
    let (y, m, d) = match order {
        DateOrder::Mdy => (c, a, b),
        DateOrder::Dmy => (c, b, a),
        DateOrder::Ymd => (a, b, c),
        DateOrder::Ydm => (a, c, b),
        DateOrder::Dym => (b, c, a),
        DateOrder::Myd => (b, a, c),
    };
    let y = if y < 100 && parts.iter().any(|p| p.trim().len() == 2) {
        if y >= 70 { 1900 + y } else { 2000 + y }
    } else {
        y
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

fn parse_time_with_sep(s: &str, sep: &str) -> Option<String> {
    let parts: Vec<&str> = s.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    let (ss_raw, frac) = if sep == "." {
        (parts[2], "")
    } else if let Some((whole, tail)) = parts[2].split_once('.') {
        (whole, tail)
    } else {
        (parts[2], "")
    };
    let hh: u8 = parts[0].trim().parse().ok()?;
    let mm: u8 = parts[1].trim().parse().ok()?;
    let ss: u8 = ss_raw.trim().parse().ok()?;
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    if frac.is_empty() {
        Some(format!("{hh:02}:{mm:02}:{ss:02}"))
    } else {
        Some(format!("{hh:02}:{mm:02}:{ss:02}.{frac}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses_dates_decimals_and_binary() {
        let df = DataFormatOptions {
            blank_on_zero: true,
            zero_pad_date: false,
            date_order: DateOrder::Dmy,
            date_before_time: true,
            four_digit_year: true,
            date_separator: "/".into(),
            time_separator: ".".into(),
            decimal_symbol: ",".into(),
            binary_encoding: BinaryEncoding::Base64,
        };
        assert_eq!(format_export_value(&ExportValue::Int(0), &df, "NULL"), "");
        assert_eq!(
            format_export_value(&ExportValue::Numeric("12.34".into()), &df, ""),
            "12,34"
        );
        assert_eq!(format_datetime_preview(&df), "9/4/2026 08.05.09");
        let parsed_dt =
            parse_import_cell(Some("09/04/2026 08.05.09"), "DATETIME", &df, false).unwrap();
        assert_eq!(parsed_dt, ExportValue::Text("2026-04-09 08:05:09".into()));

        let bin = format_export_value(&ExportValue::Bytes(vec![0xDE, 0xAD]), &df, "");
        assert_eq!(bin, "3q0=");
        let back = parse_import_cell(Some(&bin), "BLOB", &df, false).unwrap();
        assert_eq!(back, ExportValue::Bytes(vec![0xDE, 0xAD]));
    }
}
