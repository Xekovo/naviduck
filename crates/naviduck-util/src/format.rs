//! Text conversions that do not belong to a single feature.

/// Bytes of `text` as lowercase hex pairs separated by spaces.
pub fn encode_hex(text: &str) -> String {
    let encoded = hex::encode(text.as_bytes());
    encoded
        .as_bytes()
        .chunks(2)
        .map(|pair| std::str::from_utf8(pair).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `data_length` as Navicat shows it: 1024-based, exact values without a fraction (`16 KB`).
pub fn format_bytes(text: &str) -> String {
    let Ok(n) = text.trim().parse::<u64>() else {
        return text.to_string();
    };
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    if unit == 0 {
        return format!("{n} B");
    }
    if value.fract() == 0. {
        format!("{} {}", value as u64, UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `None` when the hex is malformed or the bytes are not UTF-8.
pub fn decode_hex(text: &str) -> Option<String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = hex::decode(compact).ok()?;
    String::from_utf8(bytes).ok()
}

pub fn pretty_json(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

/// Builds a RFC 8089 `file://` URL from a filesystem path, percent-encoding spaces, `#`, `%`,
/// `?`, and non-ASCII UTF-8 bytes while preserving `/` separators.
pub fn file_url_from_path(path: &std::path::Path) -> String {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let raw = abs.to_string_lossy();
    let normalized = if cfg!(windows) {
        let s = raw.replace('\\', "/");
        if s.starts_with('/') {
            s
        } else {
            format!("/{s}")
        }
    } else if raw.starts_with('/') {
        raw.into_owned()
    } else {
        format!("/{raw}")
    };

    let mut out = String::with_capacity("file://".len() + normalized.len() * 2);
    out.push_str("file://");
    for (idx, byte) in normalized.bytes().enumerate() {
        let keep_colon = cfg!(windows) && idx == 2 && byte == b':';
        let is_unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/')
            || keep_colon;
        if is_unreserved {
            out.push(byte as char);
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn hex_round_trips_and_rejects_bad_bytes() {
        let text = "Pénélope\n";
        let hex = encode_hex(text);
        assert_eq!(decode_hex(&hex).as_deref(), Some(text));
        assert_eq!(decode_hex("70 65"), Some("pe".into()));
        assert!(decode_hex("zz").is_none());
        assert!(decode_hex("f").is_none());
        assert!(decode_hex("ff").is_none());
    }

    #[test]
    fn byte_sizes_use_1024_and_drop_a_zero_fraction() {
        assert_eq!(format_bytes("16384"), "16 KB");
        assert_eq!(format_bytes("1536"), "1.5 KB");
        assert_eq!(format_bytes("12"), "12 B");
        assert_eq!(format_bytes("n/a"), "n/a");
    }

    #[test]
    fn json_pretty_print() {
        assert_eq!(
            pretty_json("{\"a\":1}").as_deref(),
            Some("{\n  \"a\": 1\n}")
        );
        assert!(pretty_json("not json").is_none());
    }

    #[test]
    fn file_url_percent_encodes_spaces_hash_percent_and_cjk() {
        if cfg!(windows) {
            let url = file_url_from_path(Path::new(r"C:\tmp\a b\中文#1%.html"));
            assert_eq!(url, "file:///C:/tmp/a%20b/%E4%B8%AD%E6%96%87%231%25.html");
        } else {
            let url = file_url_from_path(Path::new("/tmp/a b/中文#1%.html"));
            assert_eq!(url, "file:///tmp/a%20b/%E4%B8%AD%E6%96%87%231%25.html");
        }
    }
}
