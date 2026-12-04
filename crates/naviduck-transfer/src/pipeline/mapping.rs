//! Column type inference (`1,000`-row sample), smart matching, and `20`-row parse preview
//! for Import Wizard Step 6 (`F-IO-001`). Pure logic, zero GPUI dependencies.

use naviduck_db::ColumnInfo;
use naviduck_model::transfer::{DataFormatOptions, ExportValue, FieldMapping};
use naviduck_sql::dialect::Dialect;

use crate::codec::sql::is_plain_sql_number;
use crate::codec::value_format::parse_import_cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InferredKind {
    Bool,
    Integer,
    Decimal { max_precision: u32, max_scale: u32 },
    Date,
    DateTime,
    Text { max_chars: usize },
}

/// Infers SQL column definitions from up to the first `1,000` sample rows of an import source.
pub fn infer_field_mappings(
    headers: &[String],
    sample_rows: &[Vec<Option<String>>],
    dialect: &dyn Dialect,
) -> Vec<FieldMapping> {
    let window = &sample_rows[..sample_rows.len().min(1_000)];
    headers
        .iter()
        .enumerate()
        .map(|(col_idx, header)| {
            let inferred = infer_single_column(window, col_idx);
            let (sql_type, length, scale) = map_inferred_to_dialect(inferred, dialect);
            FieldMapping {
                source_name: header.clone(),
                source_index: col_idx,
                target_name: header.clone(),
                target_type: sql_type,
                length,
                scale,
                nullable: true,
                primary_key: false,
                included: true,
            }
        })
        .collect()
}

/// Smart-matches source columns onto `target_columns` (or generates new-table mappings when
/// `is_new_table` is true).
pub fn smart_match_fields(
    headers: &[String],
    sample_rows: &[Vec<Option<String>>],
    target_columns: &[ColumnInfo],
    is_new_table: bool,
    dialect: &dyn Dialect,
) -> Vec<FieldMapping> {
    if is_new_table || target_columns.is_empty() {
        return infer_field_mappings(headers, sample_rows, dialect);
    }

    let window = &sample_rows[..sample_rows.len().min(1_000)];
    headers
        .iter()
        .enumerate()
        .map(|(col_idx, header)| {
            let matched = find_matching_target_column(header, target_columns);
            if let Some(target) = matched {
                FieldMapping {
                    source_name: header.clone(),
                    source_index: col_idx,
                    target_name: target.name.clone(),
                    target_type: target.type_name.clone(),
                    length: None,
                    scale: None,
                    nullable: target.nullable,
                    primary_key: target.primary_key,
                    included: true,
                }
            } else {
                let inferred = infer_single_column(window, col_idx);
                let (sql_type, length, scale) = map_inferred_to_dialect(inferred, dialect);
                FieldMapping {
                    source_name: header.clone(),
                    source_index: col_idx,
                    target_name: String::new(),
                    target_type: sql_type,
                    length,
                    scale,
                    nullable: true,
                    primary_key: false,
                    included: false,
                }
            }
        })
        .collect()
}

/// Matches source fields strictly in positional order (`0 -> 0`, `1 -> 1`, ...).
pub fn match_fields_by_order(
    mappings: &mut [FieldMapping],
    target_columns: &[ColumnInfo],
    is_new_table: bool,
) {
    if is_new_table || target_columns.is_empty() {
        for m in mappings.iter_mut() {
            if m.target_name.trim().is_empty() {
                m.target_name = m.source_name.clone();
            }
            m.included = true;
        }
        return;
    }
    for (idx, m) in mappings.iter_mut().enumerate() {
        if let Some(target) = target_columns.get(idx) {
            m.target_name = target.name.clone();
            m.target_type = target.type_name.clone();
            m.nullable = target.nullable;
            m.primary_key = target.primary_key;
            m.included = true;
        } else {
            m.target_name.clear();
            m.primary_key = false;
            m.included = false;
        }
    }
}

/// Clears all target field selections.
pub fn clear_field_matches(mappings: &mut [FieldMapping], is_new_table: bool) {
    for m in mappings {
        if !is_new_table {
            m.target_name.clear();
        }
        m.primary_key = false;
        m.included = false;
    }
}

/// Generates a 20-row parsed value preview using current field mappings and formatting options.
pub fn preview_parsed_rows(
    sample_rows: &[Vec<Option<String>>],
    mappings: &[FieldMapping],
    df: &DataFormatOptions,
    null_for_empty: bool,
    max_rows: usize,
) -> Vec<Vec<String>> {
    let active: Vec<&FieldMapping> = mappings
        .iter()
        .filter(|m| m.included && !m.target_name.trim().is_empty())
        .collect();
    sample_rows
        .iter()
        .take(max_rows)
        .map(|row| {
            active
                .iter()
                .map(|m| {
                    let raw = row.get(m.source_index).and_then(|c| c.as_deref());
                    match parse_import_cell(raw, &m.target_type, df, null_for_empty) {
                        Ok(ExportValue::Null) => "NULL".to_string(),
                        Ok(ExportValue::Int(n)) => n.to_string(),
                        Ok(ExportValue::Numeric(s)) | Ok(ExportValue::Text(s)) => s,
                        Ok(ExportValue::Bool(b)) => if b { "true" } else { "false" }.to_string(),
                        Ok(ExportValue::Bytes(bytes)) => format!("<{} bytes>", bytes.len()),
                        Err(e) => format!("ERR: {e}"),
                    }
                })
                .collect()
        })
        .collect()
}

fn find_matching_target_column<'a>(
    source_name: &str,
    targets: &'a [ColumnInfo],
) -> Option<&'a ColumnInfo> {
    if let Some(exact) = targets
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(source_name.trim()))
    {
        return Some(exact);
    }
    let norm = normalize_ident(source_name);
    if norm.is_empty() {
        return None;
    }
    targets.iter().find(|t| normalize_ident(&t.name) == norm)
}

fn normalize_ident(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '_' | '-' | ' ' | '\t'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn infer_single_column(rows: &[Vec<Option<String>>], col_idx: usize) -> InferredKind {
    let mut non_empty = 0usize;
    let mut all_bool = true;
    let mut all_int = true;
    let mut all_decimal = true;
    let mut all_date = true;
    let mut all_datetime = true;
    let mut max_chars = 0usize;
    let mut max_precision = 0u32;
    let mut max_scale = 0u32;

    for row in rows {
        let Some(Some(raw)) = row.get(col_idx) else {
            continue;
        };
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        non_empty += 1;
        max_chars = max_chars.max(raw.chars().count());

        if !matches!(s.to_ascii_lowercase().as_str(), "true" | "false") {
            all_bool = false;
        }
        if s.parse::<i64>().is_err() {
            all_int = false;
        }
        if !is_plain_sql_number(s) || s.contains(['e', 'E']) {
            all_decimal = false;
        } else {
            let unsigned = s.trim_start_matches(['+', '-']);
            if let Some((int_p, frac_p)) = unsigned.split_once('.') {
                let sc = frac_p.len() as u32;
                let pr = (int_p.len() + frac_p.len()) as u32;
                max_scale = max_scale.max(sc);
                max_precision = max_precision.max(pr);
            } else {
                max_precision = max_precision.max(unsigned.len() as u32);
            }
        }
        if !looks_like_iso_date(s) {
            all_date = false;
        }
        if !looks_like_iso_datetime(s) {
            all_datetime = false;
        }
    }

    if non_empty == 0 {
        return InferredKind::Text { max_chars: 255 };
    }
    if all_bool {
        return InferredKind::Bool;
    }
    if all_int {
        return InferredKind::Integer;
    }
    if all_decimal {
        return InferredKind::Decimal {
            max_precision: (max_precision + 2).clamp(10, 38),
            max_scale: max_scale.clamp(2, 10),
        };
    }
    if all_date {
        return InferredKind::Date;
    }
    if all_datetime {
        return InferredKind::DateTime;
    }
    InferredKind::Text { max_chars }
}

fn looks_like_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

fn looks_like_iso_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 19
        && looks_like_iso_date(&s[..10])
        && matches!(b[10], b' ' | b'T')
        && b[13] == b':'
        && b[16] == b':'
        && b[11..13].iter().all(u8::is_ascii_digit)
        && b[14..16].iter().all(u8::is_ascii_digit)
        && b[17..19].iter().all(u8::is_ascii_digit)
}

fn map_inferred_to_dialect(
    kind: InferredKind,
    dialect: &dyn Dialect,
) -> (String, Option<u32>, Option<u32>) {
    let pick = |candidates: &[&str]| -> Option<String> {
        for cand in candidates {
            if let Some(ty) = dialect.column_type(cand) {
                return Some(ty.name.to_string());
            }
        }
        None
    };

    match kind {
        InferredKind::Bool => (
            pick(&["boolean", "bool", "tinyint", "bit"])
                .unwrap_or_else(|| dialect.default_column_type().to_string()),
            None,
            None,
        ),
        InferredKind::Integer => (
            pick(&["bigint", "integer", "int"])
                .unwrap_or_else(|| dialect.default_column_type().to_string()),
            None,
            None,
        ),
        InferredKind::Decimal {
            max_precision,
            max_scale,
        } => {
            if let Some(ty) = dialect
                .column_type("decimal")
                .or_else(|| dialect.column_type("numeric"))
            {
                use naviduck_sql::dialect::TypeArgs;
                match ty.args {
                    TypeArgs::LengthAndScale => {
                        (ty.name.to_string(), Some(max_precision), Some(max_scale))
                    }
                    TypeArgs::Length => (ty.name.to_string(), Some(max_precision), None),
                    TypeArgs::None => (ty.name.to_string(), None, None),
                }
            } else {
                (
                    pick(&["real", "double"]).unwrap_or_else(|| dialect.added_column_type().into()),
                    None,
                    None,
                )
            }
        }
        InferredKind::Date => (
            pick(&["date", "datetime", "timestamp"])
                .unwrap_or_else(|| dialect.added_column_type().to_string()),
            None,
            None,
        ),
        InferredKind::DateTime => (
            pick(&["datetime", "timestamp", "timestamptz"])
                .unwrap_or_else(|| dialect.added_column_type().to_string()),
            None,
            None,
        ),
        InferredKind::Text { max_chars } => {
            if max_chars <= 255
                && let Some(ty) = dialect
                    .column_type("varchar")
                    .or_else(|| dialect.column_type("nvarchar"))
            {
                use naviduck_sql::dialect::TypeArgs;
                let len = match max_chars {
                    0..=64 => 64,
                    65..=128 => 128,
                    _ => 255,
                };
                if ty.args == TypeArgs::Length {
                    return (ty.name.to_string(), Some(len), None);
                }
                return (ty.name.to_string(), None, None);
            }
            let fallback = pick(&["text", "clob", "varchar"])
                .unwrap_or_else(|| dialect.added_column_type().to_string());
            (fallback, None, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_postgres::PostgresDialect;
    use naviduck_sqlite::SqliteDialect;

    #[test]
    fn infers_types_and_smart_matches_columns() {
        let headers = vec![
            "User_Id".into(),
            "Amount".into(),
            "CreatedDate".into(),
            "Active".into(),
            "DisplayName".into(),
        ];
        let rows = vec![
            vec![
                Some("1".into()),
                Some("12.34".into()),
                Some("2026-04-01".into()),
                Some("true".into()),
                Some("Alice".into()),
            ],
            vec![
                Some("2".into()),
                Some("99.500".into()),
                Some("2026-04-02".into()),
                Some("false".into()),
                Some("Bob".into()),
            ],
        ];
        let new_pg = infer_field_mappings(&headers, &rows, &PostgresDialect);
        assert!(new_pg[0].target_type.to_lowercase().contains("int"));
        assert!(
            new_pg[1].target_type.to_lowercase().contains("numeric")
                || new_pg[1].target_type.to_lowercase().contains("decimal")
        );

        let target = vec![
            ColumnInfo {
                name: "user_id".into(),
                type_name: "INTEGER".into(),
                nullable: false,
                primary_key: true,
                default: None,
                comment: None,
            },
            ColumnInfo {
                name: "display_name".into(),
                type_name: "TEXT".into(),
                nullable: true,
                primary_key: false,
                default: None,
                comment: None,
            },
        ];
        let matched = smart_match_fields(&headers, &rows, &target, false, &SqliteDialect);
        assert!(matched[0].included);
        assert_eq!(matched[0].target_name, "user_id");
        assert!(matched[0].primary_key);
        assert!(!matched[1].included);
        assert!(matched[4].included);
        assert_eq!(matched[4].target_name, "display_name");
    }
}
