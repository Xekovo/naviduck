//! Inline field editing parser and type inference (70-models-er.md §6).
//!
//! Uses `Dialect` capability methods (`column_type`, `default_column_type`) rather than
//! branching on `Dialect::id()`.

use naviduck_sql::dialect::{Dialect, TypeArgs};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineFieldSpec {
    pub name: String,
    pub primary_key: bool,
    pub sql_type: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InferredKind {
    Integer,
    Decimal,
    Float,
    Date,
    VarChar,
}

/// Infers a logical/SQL type category from a column name using Navicat's field-hint rules.
pub fn infer_kind_from_name(name: &str) -> InferredKind {
    let lower = name.trim().to_ascii_lowercase();
    if lower.ends_with("id")
        || lower.ends_with("no")
        || lower.ends_with("num")
        || lower.contains("qty")
        || lower.contains("number")
        || lower.contains("age")
        || lower.contains("count")
    {
        return InferredKind::Integer;
    }
    if lower.contains("price") || lower.contains("cost") || lower.contains("salary") {
        return InferredKind::Decimal;
    }
    if lower.contains("size")
        || lower.contains("height")
        || lower.contains("width")
        || lower.contains("length")
        || lower.contains("weight")
        || lower.contains("speed")
        || lower.contains("distance")
    {
        return InferredKind::Float;
    }
    if lower.contains("date") || lower.contains("time") {
        return InferredKind::Date;
    }
    InferredKind::VarChar
}

/// Formats an inferred type in the spelling used by `dialect` (or generic SQL when `None`).
pub fn dialect_type_for(kind: InferredKind, dialect: Option<&dyn Dialect>) -> String {
    let Some(d) = dialect else {
        return match kind {
            InferredKind::Integer => "INTEGER".into(),
            InferredKind::Decimal => "DECIMAL(10,2)".into(),
            InferredKind::Float => "FLOAT".into(),
            InferredKind::Date => "DATE".into(),
            InferredKind::VarChar => "VARCHAR(255)".into(),
        };
    };

    let candidates: &[&str] = match kind {
        InferredKind::Integer => &["INTEGER", "INT"],
        InferredKind::Decimal => &["DECIMAL", "NUMERIC"],
        InferredKind::Float => &["FLOAT", "REAL", "DOUBLE PRECISION"],
        InferredKind::Date => &["DATE", "DATETIME", "TIMESTAMP"],
        InferredKind::VarChar => &["VARCHAR", "CHARACTER VARYING", "TEXT"],
    };

    for cand in candidates {
        if let Some(ty) = d.column_type(cand) {
            return match (kind, ty.args) {
                (InferredKind::Decimal, TypeArgs::LengthAndScale) => format!("{}(10,2)", ty.name),
                (InferredKind::VarChar, TypeArgs::Length) => format!("{}(255)", ty.name),
                _ => ty.name.to_string(),
            };
        }
    }

    match kind {
        InferredKind::Integer => d.default_column_type().to_string(),
        InferredKind::Decimal => "DECIMAL(10,2)".into(),
        InferredKind::Float => "FLOAT".into(),
        InferredKind::Date => "DATE".into(),
        InferredKind::VarChar => "VARCHAR(255)".into(),
    }
}

/// Parses an inline canvas field entry such as `*itemNo:int`, `itemName:varchar(255)`,
/// `*order_id`, or `unit_price`.
pub fn parse_inline_field(input: &str, dialect: Option<&dyn Dialect>) -> Option<InlineFieldSpec> {
    let mut rest = input.trim();
    if rest.is_empty() {
        return None;
    }
    let primary_key = if let Some(after) = rest.strip_prefix('*') {
        rest = after.trim_start();
        true
    } else {
        false
    };
    let (name_part, explicit_type) = match rest.split_once(':') {
        Some((n, t)) => (n.trim(), Some(t.trim()).filter(|t| !t.is_empty())),
        None => (rest.trim(), None),
    };
    if name_part.is_empty() {
        return None;
    }
    let sql_type = match explicit_type {
        Some(ty) => ty.to_string(),
        None => dialect_type_for(infer_kind_from_name(name_part), dialect),
    };
    Some(InlineFieldSpec {
        name: name_part.to_string(),
        primary_key,
        sql_type,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_field_parser_infers_types_and_respects_dialects() {
        let mysql = naviduck_mysql::MysqlDialect;
        let pg = naviduck_postgres::PostgresDialect;
        let sqlite = naviduck_sqlite::SqliteDialect;

        let cases = [
            ("*user_id", true, "int", "integer", "INTEGER"),
            ("orderNo", false, "int", "integer", "INTEGER"),
            ("line_num", false, "int", "integer", "INTEGER"),
            ("item_qty", false, "int", "integer", "INTEGER"),
            (
                "unit_price",
                false,
                "decimal(10,2)",
                "numeric(10,2)",
                "DECIMAL(10,2)",
            ),
            (
                "total_cost",
                false,
                "decimal(10,2)",
                "numeric(10,2)",
                "DECIMAL(10,2)",
            ),
            ("box_width", false, "double", "real", "REAL"),
            ("created_date", false, "date", "date", "DATE"),
            (
                "customer_name",
                false,
                "varchar(255)",
                "character varying(255)",
                "VARCHAR(255)",
            ),
            ("*itemNo:bigint", true, "bigint", "bigint", "bigint"),
            ("note:text", false, "text", "text", "text"),
        ];

        for (raw, pk, exp_my, exp_pg, exp_sq) in cases {
            let my = parse_inline_field(raw, Some(&mysql)).unwrap();
            let p = parse_inline_field(raw, Some(&pg)).unwrap();
            let sq = parse_inline_field(raw, Some(&sqlite)).unwrap();
            assert_eq!(my.primary_key, pk, "{raw}");
            assert_eq!(my.sql_type, exp_my, "mysql {raw}");
            assert_eq!(p.sql_type, exp_pg, "pg {raw}");
            assert_eq!(sq.sql_type, exp_sq, "sqlite {raw}");
        }
        assert!(parse_inline_field("   ", None).is_none());
        assert!(parse_inline_field("*", None).is_none());
    }
}
