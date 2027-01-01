//! Strict character-encoding detection, streaming decoding and strict encoding
//! (no silent U+FFFD or '?' data corruption on read/write).

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::sync::atomic::Ordering;

use encoding_rs::{
    BIG5, EUC_KR, Encoding, GB18030, GBK, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252,
};
use naviduck_model::transfer::{CancelFlag, TransferError};

/// Canonical encoding label strings understood by codecs and dialogs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextEncoding {
    /// Detect UTF-8 / UTF-16LE / UTF-16BE from BOM or strict UTF-8 validation (input only).
    #[default]
    Auto,
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gb18030,
    Gbk,
    Big5,
    ShiftJis,
    EucKr,
    Iso8859_1,
    Windows1252,
}

impl TextEncoding {
    pub const RUN_SQL_CHOICES: &'static [Self] = &[
        Self::Auto,
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Gb18030,
        Self::Gbk,
        Self::Big5,
        Self::ShiftJis,
        Self::EucKr,
        Self::Iso8859_1,
        Self::Windows1252,
    ];

    pub const EXPORT_CHOICES: &'static [Self] = &[
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Gb18030,
        Self::Gbk,
        Self::Big5,
        Self::ShiftJis,
        Self::EucKr,
        Self::Iso8859_1,
        Self::Windows1252,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16LE",
            Self::Utf16Be => "UTF-16BE",
            Self::Gb18030 => "GB18030",
            Self::Gbk => "GBK",
            Self::Big5 => "Big5",
            Self::ShiftJis => "Shift_JIS",
            Self::EucKr => "EUC-KR",
            Self::Iso8859_1 => "ISO-8859-1",
            Self::Windows1252 => "Windows-1252",
        }
    }

    pub fn from_label(label: &str) -> Result<Self, TransferError> {
        let norm = label.trim().to_ascii_lowercase();
        Ok(match norm.as_str() {
            "" | "auto" | "auto detect" => Self::Auto,
            "utf-8" | "utf8" => Self::Utf8,
            "utf-8 bom" | "utf-8-bom" | "utf8_bom" | "utf-8 with bom" => Self::Utf8Bom,
            "utf-16le" | "utf-16 le" => Self::Utf16Le,
            "utf-16be" | "utf-16 be" => Self::Utf16Be,
            "gb18030" => Self::Gb18030,
            "gbk" => Self::Gbk,
            "big5" => Self::Big5,
            "shift_jis" | "sjis" | "shift-jis" => Self::ShiftJis,
            "euc-kr" | "euckr" => Self::EucKr,
            "iso-8859-1" | "latin1" => Self::Iso8859_1,
            "windows-1252" | "cp1252" => Self::Windows1252,
            other => {
                return Err(TransferError::Encoding(format!(
                    "unsupported character encoding: {other}"
                )));
            }
        })
    }

    fn encoding_rs(self) -> Option<&'static Encoding> {
        Some(match self {
            Self::Auto | Self::Utf8 | Self::Utf8Bom => UTF_8,
            Self::Utf16Le => UTF_16LE,
            Self::Utf16Be => UTF_16BE,
            Self::Gb18030 => GB18030,
            Self::Gbk => GBK,
            Self::Big5 => BIG5,
            Self::ShiftJis => SHIFT_JIS,
            Self::EucKr => EUC_KR,
            Self::Windows1252 => WINDOWS_1252,
            Self::Iso8859_1 => return None,
        })
    }
}

enum DecoderMode {
    PendingAuto {
        head: Vec<u8>,
    },
    EncodingRs {
        decoder: encoding_rs::Decoder,
        label: &'static str,
    },
    Iso8859_1,
}

/// Incremental strict decoder that never silently inserts `U+FFFD` replacement characters.
pub struct StreamingDecoder {
    mode: DecoderMode,
    total_bytes: u64,
    scratch: String,
}

impl StreamingDecoder {
    pub fn new(encoding: TextEncoding) -> Self {
        let mode = match encoding {
            TextEncoding::Auto => DecoderMode::PendingAuto { head: Vec::new() },
            TextEncoding::Iso8859_1 => DecoderMode::Iso8859_1,
            TextEncoding::Utf8 => DecoderMode::EncodingRs {
                decoder: UTF_8.new_decoder_without_bom_handling(),
                label: "UTF-8",
            },
            TextEncoding::Utf8Bom => DecoderMode::EncodingRs {
                decoder: UTF_8.new_decoder(),
                label: "UTF-8 BOM",
            },
            TextEncoding::Utf16Le => DecoderMode::EncodingRs {
                decoder: UTF_16LE.new_decoder(),
                label: "UTF-16LE",
            },
            TextEncoding::Utf16Be => DecoderMode::EncodingRs {
                decoder: UTF_16BE.new_decoder(),
                label: "UTF-16BE",
            },
            other => DecoderMode::EncodingRs {
                decoder: other
                    .encoding_rs()
                    .expect("non-iso encoding")
                    .new_decoder_without_bom_handling(),
                label: other.label(),
            },
        };
        Self {
            mode,
            total_bytes: 0,
            scratch: String::with_capacity(64 * 1024),
        }
    }

    pub fn push_bytes(
        &mut self,
        chunk: &[u8],
        is_eof: bool,
        mut on_text: impl FnMut(&str) -> Result<(), TransferError>,
    ) -> Result<(), TransferError> {
        self.total_bytes += chunk.len() as u64;
        if let DecoderMode::PendingAuto { ref mut head } = self.mode {
            head.extend_from_slice(chunk);
            if head.len() < 3 && !is_eof {
                return Ok(());
            }
            let buf = std::mem::take(head);
            let (enc, strip, label) = if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
                (UTF_8, 3, "UTF-8")
            } else if buf.starts_with(&[0xFF, 0xFE]) {
                (UTF_16LE, 2, "UTF-16LE")
            } else if buf.starts_with(&[0xFE, 0xFF]) {
                (UTF_16BE, 2, "UTF-16BE")
            } else {
                (UTF_8, 0, "UTF-8")
            };
            self.mode = DecoderMode::EncodingRs {
                decoder: enc.new_decoder_without_bom_handling(),
                label,
            };
            return self.decode_slice(&buf[strip..], is_eof, &mut on_text);
        }
        self.decode_slice(chunk, is_eof, &mut on_text)
    }

    fn decode_slice(
        &mut self,
        mut src: &[u8],
        is_eof: bool,
        on_text: &mut impl FnMut(&str) -> Result<(), TransferError>,
    ) -> Result<(), TransferError> {
        match &mut self.mode {
            DecoderMode::PendingAuto { .. } => Ok(()),
            DecoderMode::Iso8859_1 => {
                self.scratch.clear();
                self.scratch.reserve(src.len() * 2);
                for &b in src {
                    self.scratch.push(char::from(b));
                }
                if !self.scratch.is_empty() {
                    on_text(&self.scratch)?;
                    self.scratch.clear();
                }
                Ok(())
            }
            DecoderMode::EncodingRs { decoder, label } => loop {
                let min_cap = decoder
                    .max_utf8_buffer_length_without_replacement(src.len())
                    .unwrap_or(src.len() * 3 + 16)
                    .clamp(64, 256 * 1024);
                if self.scratch.capacity() < min_cap {
                    self.scratch.reserve(min_cap - self.scratch.capacity());
                }
                self.scratch.clear();
                let (result, read) =
                    decoder.decode_to_string_without_replacement(src, &mut self.scratch, is_eof);
                if !self.scratch.is_empty() {
                    on_text(&self.scratch)?;
                    self.scratch.clear();
                }
                src = &src[read..];
                match result {
                    encoding_rs::DecoderResult::InputEmpty => return Ok(()),
                    encoding_rs::DecoderResult::OutputFull => continue,
                    encoding_rs::DecoderResult::Malformed(_, _) => {
                        return Err(TransferError::Encoding(format!(
                            "invalid {label} byte sequence near offset {}",
                            self.total_bytes.saturating_sub(src.len() as u64)
                        )));
                    }
                }
            },
        }
    }
}

/// Writes UTF-8 text into a byte `Write` sink converted strictly to a target encoding.
pub struct EncodedWriter<'a> {
    encoding: TextEncoding,
    sink: &'a mut dyn Write,
    wrote_bom: bool,
    force_utf8_bom: bool,
    bytes_written: u64,
    scratch: Vec<u8>,
}

impl<'a> EncodedWriter<'a> {
    pub fn new(encoding: TextEncoding, sink: &'a mut dyn Write, force_utf8_bom: bool) -> Self {
        Self {
            encoding,
            sink,
            wrote_bom: false,
            force_utf8_bom,
            bytes_written: 0,
            scratch: Vec::with_capacity(8192),
        }
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    /// Marks the BOM as already emitted when resuming an open file writer after an async boundary.
    pub fn without_bom(mut self) -> Self {
        self.wrote_bom = true;
        self
    }

    pub fn write_str(&mut self, text: &str) -> Result<(), TransferError> {
        self.ensure_bom()?;
        if text.is_empty() {
            return Ok(());
        }
        match self.encoding {
            TextEncoding::Auto | TextEncoding::Utf8 | TextEncoding::Utf8Bom => {
                self.write_raw(text.as_bytes())
            }
            TextEncoding::Utf16Le => {
                self.scratch.clear();
                for unit in text.encode_utf16() {
                    self.scratch.extend_from_slice(&unit.to_le_bytes());
                }
                let data = std::mem::take(&mut self.scratch);
                let res = self.write_raw(&data);
                self.scratch = data;
                res
            }
            TextEncoding::Utf16Be => {
                self.scratch.clear();
                for unit in text.encode_utf16() {
                    self.scratch.extend_from_slice(&unit.to_be_bytes());
                }
                let data = std::mem::take(&mut self.scratch);
                let res = self.write_raw(&data);
                self.scratch = data;
                res
            }
            TextEncoding::Iso8859_1 => {
                self.scratch.clear();
                for ch in text.chars() {
                    if (ch as u32) <= 0xFF {
                        self.scratch.push(ch as u8);
                    } else {
                        return Err(TransferError::Encoding(format!(
                            "character '{}' cannot be represented in ISO-8859-1",
                            ch
                        )));
                    }
                }
                let data = std::mem::take(&mut self.scratch);
                let res = self.write_raw(&data);
                self.scratch = data;
                res
            }
            other => {
                let enc = other.encoding_rs().expect("multibyte encoding");
                let mut encoder = enc.new_encoder();
                let mut rest = text;
                while !rest.is_empty() {
                    let needed = encoder
                        .max_buffer_length_from_utf8_without_replacement(rest.len())
                        .unwrap_or(rest.len() * 2 + 8)
                        .clamp(16, 64 * 1024);
                    if self.scratch.len() < needed {
                        self.scratch.resize(needed, 0);
                    }
                    let (res, read, written) =
                        encoder.encode_from_utf8_without_replacement(rest, &mut self.scratch, true);
                    let data = std::mem::take(&mut self.scratch);
                    let wres = self.write_raw(&data[..written]);
                    self.scratch = data;
                    wres?;
                    rest = &rest[read..];
                    match res {
                        encoding_rs::EncoderResult::InputEmpty => break,
                        encoding_rs::EncoderResult::OutputFull => continue,
                        encoding_rs::EncoderResult::Unmappable(ch) => {
                            return Err(TransferError::Encoding(format!(
                                "character '{}' cannot be represented in {}",
                                ch,
                                other.label()
                            )));
                        }
                    }
                }
                Ok(())
            }
        }
    }

    pub fn finish(mut self) -> Result<u64, TransferError> {
        self.ensure_bom()?;
        self.sink.flush()?;
        Ok(self.bytes_written)
    }

    fn ensure_bom(&mut self) -> Result<(), TransferError> {
        if self.wrote_bom {
            return Ok(());
        }
        self.wrote_bom = true;
        let bom: &[u8] = match self.encoding {
            TextEncoding::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            TextEncoding::Utf8 if self.force_utf8_bom => &[0xEF, 0xBB, 0xBF],
            TextEncoding::Utf16Le => &[0xFF, 0xFE],
            TextEncoding::Utf16Be => &[0xFE, 0xFF],
            _ => return Ok(()),
        };
        self.write_raw(bom)
    }

    fn write_raw(&mut self, bytes: &[u8]) -> Result<(), TransferError> {
        self.sink.write_all(bytes)?;
        self.bytes_written += bytes.len() as u64;
        Ok(())
    }
}

/// Owned variant of [`EncodedWriter`] backed by a concrete `W: Write` (such as
/// [`crate::io::AtomicFileWriter`] or an append file handle).
pub struct EncodedSink<W: Write> {
    encoding: TextEncoding,
    sink: W,
    wrote_bom: bool,
    force_utf8_bom: bool,
    bytes_written: u64,
    scratch: Vec<u8>,
}

impl<W: Write> EncodedSink<W> {
    pub fn new(
        encoding: TextEncoding,
        sink: W,
        force_utf8_bom: bool,
        skip_initial_bom: bool,
    ) -> Self {
        Self {
            encoding,
            sink,
            wrote_bom: skip_initial_bom,
            force_utf8_bom,
            bytes_written: 0,
            scratch: Vec::with_capacity(8192),
        }
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    /// Marks the BOM as already emitted when resuming an open file writer after an async boundary.
    pub fn without_bom(mut self) -> Self {
        self.wrote_bom = true;
        self
    }

    pub fn write_str(&mut self, text: &str) -> Result<(), TransferError> {
        let mut inner = EncodedWriter {
            encoding: self.encoding,
            sink: &mut self.sink,
            wrote_bom: self.wrote_bom,
            force_utf8_bom: self.force_utf8_bom,
            bytes_written: 0,
            scratch: std::mem::take(&mut self.scratch),
        };
        let res = inner.write_str(text);
        self.wrote_bom = inner.wrote_bom;
        self.bytes_written += inner.bytes_written;
        self.scratch = inner.scratch;
        res
    }

    pub fn flush_and_into_inner(mut self) -> Result<(W, u64), TransferError> {
        if !self.wrote_bom {
            let mut inner = EncodedWriter {
                encoding: self.encoding,
                sink: &mut self.sink,
                wrote_bom: self.wrote_bom,
                force_utf8_bom: self.force_utf8_bom,
                bytes_written: 0,
                scratch: std::mem::take(&mut self.scratch),
            };
            inner.ensure_bom()?;
            self.wrote_bom = inner.wrote_bom;
            self.bytes_written += inner.bytes_written;
            self.scratch = inner.scratch;
        }
        self.sink.flush()?;
        Ok((self.sink, self.bytes_written))
    }
}

/// Checks whether appending with `encoding` matches any BOM at the start of an existing file.
pub fn validate_append_compatibility(
    path: &Path,
    encoding: TextEncoding,
    want_utf8_bom: bool,
) -> Result<bool, TransferError> {
    let Ok(mut file) = File::open(path) else {
        return Ok(false);
    };
    let len = file.metadata()?.len();
    if len == 0 {
        return Ok(false);
    }
    let mut head = [0u8; 4];
    let n = file.read(&mut head)?;
    let prefix = &head[..n];
    let expected_utf16_le = encoding == TextEncoding::Utf16Le;
    let expected_utf16_be = encoding == TextEncoding::Utf16Be;
    let file_utf16_le = prefix.starts_with(&[0xFF, 0xFE]);
    let file_utf16_be = prefix.starts_with(&[0xFE, 0xFF]);
    let file_utf8_bom = prefix.starts_with(&[0xEF, 0xBB, 0xBF]);
    if file_utf16_le != expected_utf16_le || file_utf16_be != expected_utf16_be {
        return Err(TransferError::Encoding(format!(
            "cannot append with {}: existing file BOM does not match",
            encoding.label()
        )));
    }
    if (encoding == TextEncoding::Utf8Bom || want_utf8_bom) && !file_utf8_bom {
        return Err(TransferError::Encoding(
            "cannot append with UTF-8 BOM onto a file without a UTF-8 BOM".into(),
        ));
    }
    if encoding == TextEncoding::Utf8 && !want_utf8_bom && file_utf8_bom {
        return Err(TransferError::Encoding(
            "cannot append plain UTF-8 onto a file that starts with a UTF-8 BOM".into(),
        ));
    }
    Ok(true)
}

/// Streams a text file in 64 KiB chunks through [`StreamingDecoder`] with cancellation support.
pub fn stream_decode_file(
    path: &Path,
    encoding: TextEncoding,
    cancel: &CancelFlag,
    mut on_text: impl FnMut(&str) -> Result<(), TransferError>,
) -> Result<(), TransferError> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut decoder = StreamingDecoder::new(encoding);
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        let n = reader.read(&mut buf)?;
        let eof = n == 0;
        decoder.push_bytes(&buf[..n], eof, &mut on_text)?;
        if eof {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_detect_handles_boms_and_split_utf8() {
        let samples = [
            ("\u{FEFF}SELECT '你好';", vec![]),
            ("SELECT '你好';", vec![0xFFu8, 0xFE]),
            ("SELECT '你好';", vec![0xFEu8, 0xFF]),
        ];
        // Split a 3-byte UTF-8 Chinese char right mid-sequence
        let utf8_bytes = "\u{FEFF}SELECT '你好';".as_bytes();
        let mut dec = StreamingDecoder::new(TextEncoding::Auto);
        let mut out = String::new();
        for chunk in utf8_bytes.chunks(2) {
            dec.push_bytes(chunk, false, |s| {
                out.push_str(s);
                Ok(())
            })
            .unwrap();
        }
        dec.push_bytes(&[], true, |s| {
            out.push_str(s);
            Ok(())
        })
        .unwrap();
        assert_eq!(out, "SELECT '你好';");

        // UTF-16LE BOM
        let mut le = vec![0xFF, 0xFE];
        for u in "SELECT '你好';".encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
        }
        let mut dec_le = StreamingDecoder::new(TextEncoding::Auto);
        let mut out_le = String::new();
        for chunk in le.chunks(3) {
            dec_le
                .push_bytes(chunk, false, |s| {
                    out_le.push_str(s);
                    Ok(())
                })
                .unwrap();
        }
        dec_le
            .push_bytes(&[], true, |s| {
                out_le.push_str(s);
                Ok(())
            })
            .unwrap();
        assert_eq!(out_le, "SELECT '你好';");
        let _ = samples;
    }

    #[test]
    fn strict_decode_and_encode_reject_invalid_sequences() {
        let mut dec = StreamingDecoder::new(TextEncoding::Utf8);
        let err = dec.push_bytes(&[0xC0, 0xAF], true, |_| Ok(())).unwrap_err();
        assert!(matches!(err, TransferError::Encoding(_)));

        let mut buf = Vec::new();
        let mut writer = EncodedWriter::new(TextEncoding::Iso8859_1, &mut buf, false);
        let err = writer.write_str("hello 世界").unwrap_err();
        assert!(matches!(err, TransferError::Encoding(_)));

        // Round-trip GB18030
        let mut gb = Vec::new();
        let mut w = EncodedWriter::new(TextEncoding::Gb18030, &mut gb, false);
        w.write_str("SELECT '数据导出';").unwrap();
        w.finish().unwrap();
        let mut dec_gb = StreamingDecoder::new(TextEncoding::Gb18030);
        let mut text = String::new();
        dec_gb
            .push_bytes(&gb, true, |s| {
                text.push_str(s);
                Ok(())
            })
            .unwrap();
        assert_eq!(text, "SELECT '数据导出';");
    }
}
