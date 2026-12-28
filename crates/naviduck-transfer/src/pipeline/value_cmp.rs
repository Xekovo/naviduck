//! Canonical value comparison and collation-independent key tuple normalization
//! for Data Synchronization (`F-XFER-002`, `80-data-transfer-sync.md` §6.4).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use naviduck_model::transfer::ExportValue;
use naviduck_util::sql_type::TypeKind;
use serde::{Deserialize, Serialize};

use crate::codec::sql::is_plain_sql_number;

/// Collation-independent normalized key component used to match rows across endpoints.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum KeyAtom {
    Null,
    Number(String),
    Bool(bool),
    Bytes(Vec<u8>),
    Text(String),
}

/// Ordered composite key tuple uniquely identifying a row within a synchronized table.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KeyTuple(pub Vec<KeyAtom>);

impl KeyTuple {
    /// Builds a [`KeyTuple`] from a row slice at `key_indices` using optional column type hints.
    pub fn from_row(
        row: &[ExportValue],
        key_indices: &[usize],
        key_hints: &[Option<TypeKind>],
    ) -> Self {
        let atoms = key_indices
            .iter()
            .enumerate()
            .map(|(k_ix, &col_ix)| {
                let val = row.get(col_ix).unwrap_or(&ExportValue::Null);
                let hint = key_hints.get(k_ix).copied().flatten();
                key_atom_from_value(val, hint)
            })
            .collect();
        Self(atoms)
    }

    /// Formats a short single-line key summary suitable for deployment statement labels.
    pub fn summary(&self) -> String {
        self.0
            .iter()
            .map(|a| match a {
                KeyAtom::Null => "NULL".to_string(),
                KeyAtom::Number(n) => n.clone(),
                KeyAtom::Bool(b) => b.to_string(),
                KeyAtom::Bytes(b) => format!("0x{}", hex::encode(&b[..b.len().min(8)])),
                KeyAtom::Text(s) => s.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Normalizes a plain decimal numeric string without using `f64` so arbitrary precision
/// decimals compare accurately (`1.00` == `1`, `-0.0` == `0`, `100` != `100.01`).
///
/// Returns `None` if `raw` is not a plain decimal number (e.g. scientific notation or non-numeric text).
pub fn normalize_decimal(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !is_plain_sql_number(trimmed) || trimmed.contains(['e', 'E']) {
        return None;
    }
    let (negative, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (false, r)
    } else {
        (false, trimmed)
    };
    let (int_raw, frac_raw) = rest.split_once('.').unwrap_or((rest, ""));
    let int_trimmed = int_raw.trim_start_matches('0');
    let int_part = if int_trimmed.is_empty() {
        "0"
    } else {
        int_trimmed
    };
    let frac_part = frac_raw.trim_end_matches('0');
    if int_part == "0" && frac_part.is_empty() {
        return Some("0".to_string());
    }
    let mut out = String::with_capacity(1 + int_part.len() + 1 + frac_part.len());
    if negative {
        out.push('-');
    }
    out.push_str(int_part);
    if !frac_part.is_empty() {
        out.push('.');
        out.push_str(frac_part);
    }
    Some(out)
}

fn parse_bool_text(s: &str) -> Option<bool> {
    let t = s.trim();
    if t == "1" || t.eq_ignore_ascii_case("true") {
        Some(true)
    } else if t == "0" || t.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn as_bool(val: &ExportValue) -> Option<bool> {
    match val {
        ExportValue::Bool(b) => Some(*b),
        ExportValue::Int(1) => Some(true),
        ExportValue::Int(0) => Some(false),
        ExportValue::Numeric(s) | ExportValue::Text(s) => parse_bool_text(s),
        _ => None,
    }
}

fn as_decimal(val: &ExportValue) -> Option<String> {
    match val {
        ExportValue::Int(i) => Some(i.to_string()),
        ExportValue::Numeric(s) | ExportValue::Text(s) => normalize_decimal(s),
        _ => None,
    }
}

/// Normalizes ISO-like date/time text (`T` -> space, trailing all-zero fractional seconds stripped)
/// while preserving timezone suffixes and non-ISO formats verbatim.
pub fn normalize_temporal_text(raw: &str) -> String {
    let mut s = raw.to_string();
    let bytes = s.as_bytes();
    if bytes.len() >= 19
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
        && bytes[10] == b'T'
        && bytes[11..13].iter().all(u8::is_ascii_digit)
    {
        // Replace only the ISO 'T' separator between date and time.
        s.replace_range(10..11, " ");
    }
    if let Some(dot_idx) = s.rfind('.') {
        let frac = &s[dot_idx + 1..];
        if !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()) {
            let trimmed_frac = frac.trim_end_matches('0');
            if trimmed_frac.is_empty() {
                s.truncate(dot_idx);
            } else {
                s.truncate(dot_idx + 1 + trimmed_frac.len());
            }
        }
    }
    s
}

/// Converts a single [`ExportValue`] into a collation-independent [`KeyAtom`].
pub fn key_atom_from_value(val: &ExportValue, kind_hint: Option<TypeKind>) -> KeyAtom {
    match val {
        ExportValue::Null => KeyAtom::Null,
        ExportValue::Int(i) => KeyAtom::Number(i.to_string()),
        ExportValue::Numeric(s) => normalize_decimal(s)
            .map(KeyAtom::Number)
            .unwrap_or_else(|| KeyAtom::Text(s.clone())),
        ExportValue::Bool(b) => KeyAtom::Bool(*b),
        ExportValue::Bytes(b) => KeyAtom::Bytes(b.clone()),
        ExportValue::Text(s) => match kind_hint {
            Some(TypeKind::Number) => normalize_decimal(s)
                .map(KeyAtom::Number)
                .unwrap_or_else(|| KeyAtom::Text(s.clone())),
            Some(TypeKind::Bool) => parse_bool_text(s)
                .map(KeyAtom::Bool)
                .unwrap_or_else(|| KeyAtom::Text(s.clone())),
            Some(TypeKind::Time) => KeyAtom::Text(normalize_temporal_text(s)),
            _ => KeyAtom::Text(s.clone()),
        },
    }
}

/// Compares two cell values using Data Synchronization's canonical equality rules (§6.4):
/// - `Null` == `Null` only; `Bytes` == `Bytes` byte-for-byte only;
/// - Booleans unify `Bool`, `Int(0|1)`, and `Text("0"|"1"|"true"|"false")`;
/// - Numbers unify `Int` and decimal `Numeric`/`Text` via exact string normalization;
/// - Temporals normalize `T` separator and trailing zero fractional digits without altering timezones;
/// - Remaining text compares verbatim (preserving leading/trailing whitespace).
pub fn canonical_eq(left: &ExportValue, right: &ExportValue, col_kind: Option<TypeKind>) -> bool {
    match (left, right) {
        (ExportValue::Null, ExportValue::Null) => return true,
        (ExportValue::Null, _) | (_, ExportValue::Null) => return false,
        (ExportValue::Bytes(a), ExportValue::Bytes(b)) => return a == b,
        (ExportValue::Bytes(_), _) | (_, ExportValue::Bytes(_)) => return false,
        _ => {}
    }

    if (col_kind == Some(TypeKind::Bool)
        || matches!(left, ExportValue::Bool(_))
        || matches!(right, ExportValue::Bool(_)))
        && let (Some(b1), Some(b2)) = (as_bool(left), as_bool(right))
    {
        return b1 == b2;
    }

    if (col_kind == Some(TypeKind::Number)
        || (matches!(left, ExportValue::Int(_) | ExportValue::Numeric(_))
            && matches!(right, ExportValue::Int(_) | ExportValue::Numeric(_))))
        && let (Some(n1), Some(n2)) = (as_decimal(left), as_decimal(right))
    {
        return n1 == n2;
    }

    if col_kind == Some(TypeKind::Time)
        && let (ExportValue::Text(a), ExportValue::Text(b)) = (left, right)
    {
        return normalize_temporal_text(a) == normalize_temporal_text(b);
    }

    match (left, right) {
        (ExportValue::Text(a), ExportValue::Text(b)) => a == b,
        (ExportValue::Text(a), ExportValue::Numeric(b))
        | (ExportValue::Numeric(a), ExportValue::Text(b)) => a == b,
        (ExportValue::Numeric(a), ExportValue::Numeric(b)) => a == b,
        (ExportValue::Int(a), ExportValue::Int(b)) => a == b,
        (ExportValue::Bool(a), ExportValue::Bool(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_normalization_preserves_precision_and_zero_sign() {
        assert!(canonical_eq(
            &ExportValue::Int(1),
            &ExportValue::Numeric("1.00".into()),
            Some(TypeKind::Number),
        ));
        assert!(canonical_eq(
            &ExportValue::Numeric("-0.000".into()),
            &ExportValue::Int(0),
            Some(TypeKind::Number),
        ));
        assert!(canonical_eq(
            &ExportValue::Numeric("00123.4500".into()),
            &ExportValue::Numeric("+123.45".into()),
            Some(TypeKind::Number),
        ));
        assert!(!canonical_eq(
            &ExportValue::Numeric("100".into()),
            &ExportValue::Numeric("100.01".into()),
            Some(TypeKind::Number),
        ));
        assert!(!canonical_eq(
            &ExportValue::Numeric("9007199254740993".into()),
            &ExportValue::Numeric("9007199254740992".into()),
            Some(TypeKind::Number),
        ));
    }

    #[test]
    fn boolean_and_temporal_and_text_rules_match_spec() {
        assert!(canonical_eq(
            &ExportValue::Bool(true),
            &ExportValue::Int(1),
            Some(TypeKind::Bool),
        ));
        assert!(canonical_eq(
            &ExportValue::Bool(false),
            &ExportValue::Text("FALSE".into()),
            Some(TypeKind::Bool),
        ));
        assert!(!canonical_eq(
            &ExportValue::Bool(true),
            &ExportValue::Text("0".into()),
            Some(TypeKind::Bool),
        ));

        assert!(canonical_eq(
            &ExportValue::Text("2026-01-01T12:00:00.000000".into()),
            &ExportValue::Text("2026-01-01 12:00:00".into()),
            Some(TypeKind::Time),
        ));
        assert!(!canonical_eq(
            &ExportValue::Text("2026-01-01 12:00:00+02:00".into()),
            &ExportValue::Text("2026-01-01 12:00:00".into()),
            Some(TypeKind::Time),
        ));

        // Leading/trailing whitespace is preserved for text columns
        assert!(!canonical_eq(
            &ExportValue::Text("abc ".into()),
            &ExportValue::Text("abc".into()),
            Some(TypeKind::Text),
        ));
        assert!(canonical_eq(
            &ExportValue::Bytes(vec![1, 2, 3]),
            &ExportValue::Bytes(vec![1, 2, 3]),
            Some(TypeKind::Binary),
        ));
        assert!(!canonical_eq(
            &ExportValue::Bytes(vec![1, 2]),
            &ExportValue::Text("0102".into()),
            Some(TypeKind::Binary),
        ));
        assert!(canonical_eq(&ExportValue::Null, &ExportValue::Null, None));
        assert!(!canonical_eq(
            &ExportValue::Null,
            &ExportValue::Text(String::new()),
            None,
        ));
    }
}
