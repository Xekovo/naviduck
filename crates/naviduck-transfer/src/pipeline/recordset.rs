//! Data Transfer SQL projection, filter validation, and Recordset Generator (`F-XFER-001`, §5.3).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use jiff::civil::{Date, DateTime};
use naviduck_model::object::Scope;
use naviduck_model::transfer::{FieldMapItem, ObjectTransferMode, RecordRangeMode};
use naviduck_sql::dialect::Dialect;
use naviduck_sql::span::{self, Lex, SpanKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterValidationError {
    ContainsMultipleStatements,
    ContainsQueryParameter,
}

impl std::fmt::Display for FilterValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ContainsMultipleStatements => f.write_str("Filter expression cannot contain ';'"),
            Self::ContainsQueryParameter => {
                f.write_str("Filter expression cannot contain query parameters")
            }
        }
    }
}

/// Validates a custom `WHERE` filter snippet for Data Transfer recordsets.
///
/// Rejects any top-level statement terminator `;` and any `[$name]` query parameter marker.
pub fn validate_custom_filter(filter: &str, lex: Lex) -> Result<(), FilterValidationError> {
    let spans = span::spans(filter, lex);
    for sp in spans {
        if sp.kind == SpanKind::StatementEnd && sp.depth == 0 {
            return Err(FilterValidationError::ContainsMultipleStatements);
        }
        if sp.kind == SpanKind::Param {
            return Err(FilterValidationError::ContainsQueryParameter);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordsetGenError {
    CountOutOfRange,
    InvalidStartInt,
    InvalidEndInt,
    StartNotLessThanEnd,
    IntegerSpanTooNarrow,
    InvalidStartDate,
    InvalidEndDate,
    StartDateNotEarlier,
    DateSpanTooNarrow,
}

/// Splits `[start, end]` into `n` contiguous non-overlapping integer intervals.
///
/// Returns `(lo, hi, inclusive_end)` tuples: `[lo, hi)` for the first `n - 1` intervals and
/// `[lo, end]` for the last interval.
pub fn split_integer_ranges(
    start: i128,
    end: i128,
    n: usize,
) -> Result<Vec<(i128, i128, bool)>, RecordsetGenError> {
    if !(1..=10_000).contains(&n) {
        return Err(RecordsetGenError::CountOutOfRange);
    }
    if start >= end {
        return Err(RecordsetGenError::StartNotLessThanEnd);
    }
    let total = end
        .checked_sub(start)
        .ok_or(RecordsetGenError::StartNotLessThanEnd)?;
    if total < n as i128 {
        return Err(RecordsetGenError::IntegerSpanTooNarrow);
    }
    let n_i = n as i128;
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let k_i = k as i128;
        let lo = start + (total * k_i) / n_i;
        let hi = if k + 1 == n {
            end
        } else {
            start + (total * (k_i + 1)) / n_i
        };
        out.push((lo, hi, k + 1 == n));
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParsedTemporal {
    Date(Date),
    DateTime(DateTime),
}

impl ParsedTemporal {
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if let Ok(d) = trimmed.parse::<Date>() {
            return Some(Self::Date(d));
        }
        let normalized = trimmed.replace(' ', "T");
        if let Ok(dt) = normalized.parse::<DateTime>() {
            return Some(Self::DateTime(dt));
        }
        None
    }

    fn to_epoch_seconds(self) -> i128 {
        let dt = match self {
            Self::Date(d) => d.at(0, 0, 0, 0),
            Self::DateTime(dt) => dt,
        };
        let ts = dt
            .to_zoned(jiff::tz::TimeZone::UTC)
            .map(|z| z.timestamp().as_second())
            .unwrap_or(0);
        i128::from(ts)
    }

    fn format_epoch_seconds(secs: i128, include_time: bool) -> String {
        let secs_i64 = secs.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let ts = jiff::Timestamp::from_second(secs_i64).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        let dt = ts.to_zoned(jiff::tz::TimeZone::UTC).datetime();
        if include_time {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute(),
                dt.second()
            )
        } else {
            format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day())
        }
    }
}

/// Splits `[start, end]` into `n` contiguous non-overlapping date/datetime string intervals.
pub fn split_date_ranges(
    start_str: &str,
    end_str: &str,
    n: usize,
) -> Result<Vec<(String, String, bool)>, RecordsetGenError> {
    if !(1..=10_000).contains(&n) {
        return Err(RecordsetGenError::CountOutOfRange);
    }
    let start = ParsedTemporal::parse(start_str).ok_or(RecordsetGenError::InvalidStartDate)?;
    let end = ParsedTemporal::parse(end_str).ok_or(RecordsetGenError::InvalidEndDate)?;
    let s_secs = start.to_epoch_seconds();
    let e_secs = end.to_epoch_seconds();
    if s_secs >= e_secs {
        return Err(RecordsetGenError::StartDateNotEarlier);
    }
    let span = e_secs - s_secs;
    if span < n as i128 {
        return Err(RecordsetGenError::DateSpanTooNarrow);
    }
    let include_time = matches!(start, ParsedTemporal::DateTime(_))
        || matches!(end, ParsedTemporal::DateTime(_))
        || span < (n as i128) * 86_400;
    let n_i = n as i128;
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let k_i = k as i128;
        let lo = s_secs + (span * k_i) / n_i;
        let hi = if k + 1 == n {
            e_secs
        } else {
            s_secs + (span * (k_i + 1)) / n_i
        };
        out.push((
            ParsedTemporal::format_epoch_seconds(lo, include_time),
            ParsedTemporal::format_epoch_seconds(hi, include_time),
            k + 1 == n,
        ));
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratorKind {
    Integer,
    Date,
}

/// Generates `n` `WHERE`-ready SQL filter expressions for the Recordset Generator dialog.
pub fn generate_recordset_filters(
    dialect: &dyn Dialect,
    column: &str,
    kind: GeneratorKind,
    start_input: &str,
    end_input: &str,
    count_input: &str,
) -> Result<Vec<String>, RecordsetGenError> {
    let count: usize = count_input
        .trim()
        .parse()
        .map_err(|_| RecordsetGenError::CountOutOfRange)?;
    if !(1..=10_000).contains(&count) {
        return Err(RecordsetGenError::CountOutOfRange);
    }
    let col = dialect.quote_ident(column);
    match kind {
        GeneratorKind::Integer => {
            let start: i128 = start_input
                .trim()
                .parse()
                .map_err(|_| RecordsetGenError::InvalidStartInt)?;
            let end: i128 = end_input
                .trim()
                .parse()
                .map_err(|_| RecordsetGenError::InvalidEndInt)?;
            let ranges = split_integer_ranges(start, end, count)?;
            Ok(ranges
                .into_iter()
                .map(|(lo, hi, inclusive)| {
                    let op = if inclusive { "<=" } else { "<" };
                    format!("{col} >= {lo} AND {col} {op} {hi}")
                })
                .collect())
        }
        GeneratorKind::Date => {
            let ranges = split_date_ranges(start_input, end_input, count)?;
            Ok(ranges
                .into_iter()
                .map(|(lo, hi, inclusive)| {
                    let op = if inclusive { "<=" } else { "<" };
                    let lo_lit = dialect.string_literal(&lo);
                    let hi_lit = dialect.string_literal(&hi);
                    format!("{col} >= {lo_lit} AND {col} {op} {hi_lit}")
                })
                .collect())
        }
    }
}

/// Builds a deterministic paged `SELECT` query for `Relational::read_export_query`.
#[allow(clippy::too_many_arguments)]
pub fn build_select_page_sql(
    dialect: &dyn Dialect,
    scope: &Scope,
    table: &str,
    columns: &[String],
    filter: Option<&str>,
    order_by_cols: &[String],
    limit: Option<u64>,
    offset: u64,
) -> String {
    let proj = if columns.is_empty() {
        "*".to_string()
    } else {
        columns
            .iter()
            .map(|c| dialect.quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let qualified = dialect.qualified(scope, table);
    let mut sql = format!("SELECT {proj} FROM {qualified}");
    if let Some(f) = filter.map(str::trim).filter(|s| !s.is_empty()) {
        sql.push_str(&format!(" WHERE ({f})"));
    }
    if !order_by_cols.is_empty() {
        let order = order_by_cols
            .iter()
            .map(|c| format!("{} ASC", dialect.quote_ident(c)))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!(" ORDER BY {order}"));
    } else if limit.is_some() && (dialect.features().top_limit || dialect.features().fetch_first) {
        sql.push_str(" ORDER BY (SELECT NULL)");
    }
    if let Some(limit) = limit {
        sql.push(' ');
        sql.push_str(&dialect.fetch_page_clause(limit, offset));
    }
    sql
}

/// Returns preview `SELECT` statements shown in Data Transfer Step 2 "SQL Preview".
pub fn build_preview_sql_list(
    dialect: &dyn Dialect,
    scope: &Scope,
    source_name: &str,
    all_columns: &[String],
    order_by_cols: &[String],
    mode: &ObjectTransferMode,
) -> Vec<String> {
    let cols: Vec<String> = match (&mode.is_advanced, &mode.custom_fields) {
        (true, Some(fields)) => fields
            .iter()
            .filter(|f| f.included)
            .map(|f| f.source_name.clone())
            .collect(),
        _ => all_columns.to_vec(),
    };
    let cols = if cols.is_empty() {
        all_columns.to_vec()
    } else {
        cols
    };
    match &mode.range {
        RecordRangeMode::CustomRecordsets { filters, .. }
            if mode.is_advanced && !filters.is_empty() =>
        {
            filters
                .iter()
                .map(|f| {
                    build_select_page_sql(
                        dialect,
                        scope,
                        source_name,
                        &cols,
                        Some(f),
                        order_by_cols,
                        None,
                        0,
                    )
                })
                .collect()
        }
        RecordRangeMode::BatchRows { rows } if mode.is_advanced => {
            vec![build_select_page_sql(
                dialect,
                scope,
                source_name,
                &cols,
                None,
                order_by_cols,
                Some((*rows).max(1)),
                0,
            )]
        }
        _ => vec![build_select_page_sql(
            dialect,
            scope,
            source_name,
            &cols,
            None,
            order_by_cols,
            None,
            0,
        )],
    }
}

/// Resolves active source->target field mappings from an object's mode and source columns.
pub fn resolve_active_field_map(
    source_cols: &[String],
    source_types: &[String],
    mode: &ObjectTransferMode,
    ignore_lob: bool,
) -> Vec<FieldMapItem> {
    let base: Vec<FieldMapItem> = if mode.is_advanced
        && let Some(custom) = &mode.custom_fields
    {
        custom.clone()
    } else {
        source_cols
            .iter()
            .enumerate()
            .map(|(i, name)| FieldMapItem {
                source_name: name.clone(),
                target_name: name.clone(),
                type_name: source_types.get(i).cloned().unwrap_or_default(),
                included: true,
            })
            .collect()
    };
    base.into_iter()
        .filter(|f| {
            f.included
                && !f.target_name.trim().is_empty()
                && (!ignore_lob
                    || !matches!(
                        naviduck_util::sql_type::type_kind(&f.type_name),
                        naviduck_util::sql_type::TypeKind::Binary
                    ) && !is_lob_text(&f.type_name))
        })
        .collect()
}

fn is_lob_text(type_name: &str) -> bool {
    let base = type_name
        .trim()
        .split(|c: char| c == '(' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "longtext" | "mediumtext" | "clob" | "nclob" | "long" | "ntext"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_sqlite::SqliteDialect;

    #[test]
    fn custom_filter_rejects_semicolons_and_query_params() {
        assert_eq!(
            validate_custom_filter("id > 10 AND name <> ';'", Lex::SQLITE),
            Ok(())
        );
        assert_eq!(
            validate_custom_filter("id > 10; DROP TABLE t", Lex::SQLITE),
            Err(FilterValidationError::ContainsMultipleStatements)
        );
        assert_eq!(
            validate_custom_filter("id = [$user_id]", Lex::SQLITE),
            Err(FilterValidationError::ContainsQueryParameter)
        );
    }

    #[test]
    fn integer_and_date_generators_cover_contiguous_ranges_and_reject_invalid_inputs() {
        let d = SqliteDialect;
        let filters =
            generate_recordset_filters(&d, "id", GeneratorKind::Integer, "1", "10", "3").unwrap();
        assert_eq!(
            filters,
            vec![
                "\"id\" >= 1 AND \"id\" < 4",
                "\"id\" >= 4 AND \"id\" < 7",
                "\"id\" >= 7 AND \"id\" <= 10",
            ]
        );
        assert_eq!(
            generate_recordset_filters(&d, "id", GeneratorKind::Integer, "1", "2", "3"),
            Err(RecordsetGenError::IntegerSpanTooNarrow)
        );
        assert_eq!(
            generate_recordset_filters(&d, "id", GeneratorKind::Integer, "10", "5", "2"),
            Err(RecordsetGenError::StartNotLessThanEnd)
        );
        assert_eq!(
            generate_recordset_filters(&d, "id", GeneratorKind::Integer, "abc", "5", "2"),
            Err(RecordsetGenError::InvalidStartInt)
        );
        assert_eq!(
            generate_recordset_filters(&d, "id", GeneratorKind::Integer, "1", "5", "0"),
            Err(RecordsetGenError::CountOutOfRange)
        );

        let date_filters = generate_recordset_filters(
            &d,
            "created_at",
            GeneratorKind::Date,
            "2026-01-01",
            "2026-01-10",
            "3",
        )
        .unwrap();
        assert_eq!(
            date_filters,
            vec![
                "\"created_at\" >= '2026-01-01' AND \"created_at\" < '2026-01-04'",
                "\"created_at\" >= '2026-01-04' AND \"created_at\" < '2026-01-07'",
                "\"created_at\" >= '2026-01-07' AND \"created_at\" <= '2026-01-10'",
            ]
        );
        assert_eq!(
            generate_recordset_filters(
                &d,
                "created_at",
                GeneratorKind::Date,
                "2026-01-10",
                "2026-01-01",
                "2",
            ),
            Err(RecordsetGenError::StartDateNotEarlier)
        );
    }

    #[test]
    fn preview_sql_list_respects_custom_fields_and_recordsets() {
        let d = SqliteDialect;
        let scope = Scope::new("c", "main", None);
        let mode = ObjectTransferMode {
            is_advanced: true,
            target_name: "users_copy".into(),
            target_name_overridden: false,
            custom_fields: Some(vec![
                FieldMapItem {
                    source_name: "id".into(),
                    target_name: "id".into(),
                    type_name: "INTEGER".into(),
                    included: true,
                },
                FieldMapItem {
                    source_name: "secret".into(),
                    target_name: "secret".into(),
                    type_name: "TEXT".into(),
                    included: false,
                },
            ]),
            range: RecordRangeMode::CustomRecordsets {
                filters: vec!["id < 10".into(), "id >= 10".into()],
                use_transaction_per_recordset: true,
            },
            transfer_as_table: false,
        };
        let list = build_preview_sql_list(
            &d,
            &scope,
            "users",
            &["id".into(), "secret".into()],
            &["id".into()],
            &mode,
        );
        assert_eq!(
            list,
            vec![
                "SELECT \"id\" FROM \"main\".\"users\" WHERE (id < 10) ORDER BY \"id\" ASC",
                "SELECT \"id\" FROM \"main\".\"users\" WHERE (id >= 10) ORDER BY \"id\" ASC",
            ]
        );
    }
}
