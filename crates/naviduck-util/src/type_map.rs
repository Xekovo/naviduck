//! Cross-dialect SQL column type mapping (`80-data-transfer-sync.md` §5.5).
//!
//! Pure function layer with zero GPUI or driver dependencies. Uses [`naviduck_sql::Dialect`]
//! capability metadata (`column_types()`, `default_column_type()`, `features()`) and never
//! branches on `Dialect::id()`.

use naviduck_sql::dialect::{ColumnType, Dialect, ImportColumnDef, TypeArgs};

use crate::sql_type::{
    Choices, Temporal, TypeKind, choices, is_integer_sql_type, temporal_kind, type_kind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeMapWarningKind {
    UnsignedWidened,
    EnumConvertedToVarchar,
    SetConvertedToVarchar,
    JsonConvertedToText,
    FallbackDefaultType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeMapWarning {
    pub kind: TypeMapWarningKind,
    pub source_type: String,
    pub mapped_type: String,
}

impl TypeMapWarning {
    pub fn summary(&self) -> String {
        match self.kind {
            TypeMapWarningKind::UnsignedWidened => format!(
                "Unsigned column `{}` widened to `{}` to preserve range",
                self.source_type, self.mapped_type
            ),
            TypeMapWarningKind::EnumConvertedToVarchar => format!(
                "ENUM `{}` converted to `{}`",
                self.source_type, self.mapped_type
            ),
            TypeMapWarningKind::SetConvertedToVarchar => format!(
                "SET `{}` converted to `{}`",
                self.source_type, self.mapped_type
            ),
            TypeMapWarningKind::JsonConvertedToText => format!(
                "JSON `{}` mapped to `{}`",
                self.source_type, self.mapped_type
            ),
            TypeMapWarningKind::FallbackDefaultType => format!(
                "Unsupported type `{}` mapped to default `{}`",
                self.source_type, self.mapped_type
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeMapResult {
    pub sql_type: String,
    pub length: Option<u32>,
    pub scale: Option<u32>,
    pub unsigned: bool,
    pub warnings: Vec<TypeMapWarning>,
}

impl TypeMapResult {
    pub fn into_import_column_def(
        self,
        name: String,
        nullable: bool,
        primary_key: bool,
    ) -> ImportColumnDef {
        let sql_type = if self.unsigned && self.length.is_none() && self.scale.is_none() {
            format!("{} UNSIGNED", self.sql_type)
        } else {
            self.sql_type
        };
        ImportColumnDef {
            name,
            sql_type,
            length: self.length,
            scale: self.scale,
            nullable,
            primary_key,
        }
    }
}

#[derive(Debug)]
struct ParsedSourceType {
    base_upper: String,
    length: Option<u32>,
    scale: Option<u32>,
    unsigned: bool,
}

fn parse_source_type(raw: &str) -> ParsedSourceType {
    let trimmed = raw.trim().trim_matches('"').trim_matches('`');
    let (before_paren, paren_inner) = match trimmed.find('(') {
        Some(open) => {
            let close = trimmed.rfind(')').unwrap_or(trimmed.len());
            let after = trimmed.get(close + 1..).unwrap_or("");
            let base = format!("{} {}", trimmed[..open].trim(), after.trim());
            (base, trimmed.get(open + 1..close))
        }
        None => (trimmed.to_string(), None),
    };

    let mut unsigned = false;
    let mut base_words = Vec::new();
    for word in before_paren.split_whitespace() {
        let clean = word.trim_end_matches("[]");
        if clean.eq_ignore_ascii_case("UNSIGNED") {
            unsigned = true;
            continue;
        }
        if clean.eq_ignore_ascii_case("ZEROFILL") || clean.eq_ignore_ascii_case("SIGNED") {
            continue;
        }
        base_words.push(clean.to_ascii_uppercase());
    }

    let mut length = None;
    let mut scale = None;
    if let Some(inner) = paren_inner {
        let mut parts = inner.split(',').map(str::trim);
        if let Some(l) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
            length = Some(l);
        }
        if let Some(s) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
            scale = Some(s);
        }
    }

    ParsedSourceType {
        base_upper: base_words.join(" "),
        length,
        scale,
        unsigned,
    }
}

fn pick_target_type(target: &dyn Dialect, candidates: &[&str]) -> Option<&'static ColumnType> {
    for c in candidates {
        if let Some(ct) = target.column_type(c) {
            return Some(ct);
        }
    }
    None
}

fn build_from_column_type(
    ct: &ColumnType,
    length: Option<u32>,
    scale: Option<u32>,
    unsigned: bool,
    warnings: Vec<TypeMapWarning>,
) -> TypeMapResult {
    let (out_len, out_scale) = match ct.args {
        TypeArgs::None => (None, None),
        TypeArgs::Length => (length.filter(|&l| l > 0), None),
        TypeArgs::LengthAndScale => (length.filter(|&l| l > 0), scale),
    };
    TypeMapResult {
        sql_type: ct.name.to_string(),
        length: out_len,
        scale: out_scale,
        unsigned,
        warnings,
    }
}

/// Maps a source SQL column type string onto the closest type supported by `target`.
pub fn map_column_type(source_type: &str, target: &dyn Dialect) -> TypeMapResult {
    let parsed = parse_source_type(source_type);
    let base = parsed.base_upper.as_str();
    let mut warnings = Vec::new();

    // 1. ENUM / SET
    if let Some(ch) = choices(source_type) {
        let (kind, min_len) = match ch {
            Choices::One(items) => (
                TypeMapWarningKind::EnumConvertedToVarchar,
                items
                    .iter()
                    .map(|s| s.chars().count())
                    .max()
                    .unwrap_or(0)
                    .max(32) as u32,
            ),
            Choices::Many(items) => {
                let joined: usize = items.iter().map(|s| s.chars().count() + 1).sum();
                (
                    TypeMapWarningKind::SetConvertedToVarchar,
                    joined.max(255) as u32,
                )
            }
        };
        if let Some(ct) = pick_target_type(target, &["VARCHAR", "CHARACTER VARYING", "TEXT"]) {
            let res = build_from_column_type(ct, Some(min_len), None, false, Vec::new());
            warnings.push(TypeMapWarning {
                kind,
                source_type: source_type.trim().to_string(),
                mapped_type: format_mapped_preview(&res),
            });
            return TypeMapResult { warnings, ..res };
        }
    }

    // 2. Boolean (BOOL / BOOLEAN / TINYINT(1) / BIT(1))
    let is_bool = type_kind(source_type) == TypeKind::Bool
        || (base == "TINYINT" && parsed.length == Some(1))
        || (base == "BIT" && parsed.length == Some(1));
    if is_bool && let Some(ct) = pick_target_type(target, &["BOOLEAN", "BOOL", "BIT"]) {
        return build_from_column_type(ct, None, None, false, warnings);
    }

    // 3. UUID
    if matches!(base, "UUID" | "UNIQUEIDENTIFIER") {
        if let Some(ct) = pick_target_type(target, &["UUID", "UNIQUEIDENTIFIER"]) {
            return build_from_column_type(ct, None, None, false, warnings);
        }
        if let Some(ct) = pick_target_type(target, &["CHAR", "VARCHAR", "TEXT"]) {
            return build_from_column_type(ct, Some(36), None, false, warnings);
        }
    }

    // 4. JSON
    if type_kind(source_type) == TypeKind::Json {
        let candidates = if base == "JSONB" {
            &["JSONB", "JSON"][..]
        } else {
            &["JSON", "JSONB"][..]
        };
        if let Some(ct) = pick_target_type(target, candidates) {
            return build_from_column_type(ct, None, None, false, warnings);
        }
        if let Some(ct) = pick_target_type(target, &["TEXT", "VARCHAR"]) {
            let res = build_from_column_type(ct, Some(65535), None, false, Vec::new());
            warnings.push(TypeMapWarning {
                kind: TypeMapWarningKind::JsonConvertedToText,
                source_type: source_type.trim().to_string(),
                mapped_type: format_mapped_preview(&res),
            });
            return TypeMapResult { warnings, ..res };
        }
    }

    // 5. Numbers (integers, decimals, floats)
    if type_kind(source_type) == TypeKind::Number || is_integer_sql_type(base) {
        if is_integer_sql_type(base) {
            if parsed.unsigned && !target.features().supports_unsigned {
                let (ct, l, s) = match base {
                    "TINYINT" | "MYSQL_TYPE_TINY" => (
                        pick_target_type(target, &["SMALLINT", "INT2", "INTEGER", "INT"]),
                        None,
                        None,
                    ),
                    "SMALLINT" | "INT2" | "MYSQL_TYPE_SHORT" | "YEAR" | "MYSQL_TYPE_YEAR" => (
                        pick_target_type(target, &["INTEGER", "INT", "INT4", "BIGINT"]),
                        None,
                        None,
                    ),
                    "MEDIUMINT" | "INT" | "INTEGER" | "INT4" | "MYSQL_TYPE_INT24"
                    | "MYSQL_TYPE_LONG" | "SERIAL" | "SMALLSERIAL" => (
                        pick_target_type(target, &["BIGINT", "INT8", "INTEGER"]),
                        None,
                        None,
                    ),
                    _ => (
                        pick_target_type(target, &["NUMERIC", "DECIMAL", "NUMBER", "BIGINT"]),
                        Some(20),
                        Some(0),
                    ),
                };
                if let Some(ct) = ct {
                    let res = build_from_column_type(ct, l, s, false, Vec::new());
                    warnings.push(TypeMapWarning {
                        kind: TypeMapWarningKind::UnsignedWidened,
                        source_type: source_type.trim().to_string(),
                        mapped_type: format_mapped_preview(&res),
                    });
                    return TypeMapResult { warnings, ..res };
                }
            }

            let candidates: &[&str] = match base {
                "TINYINT" | "MYSQL_TYPE_TINY" => &["TINYINT", "SMALLINT", "INT2", "INTEGER", "INT"],
                "SMALLINT" | "INT2" | "SMALLSERIAL" | "MYSQL_TYPE_SHORT" | "YEAR" => {
                    &["SMALLINT", "INT2", "INTEGER", "INT"]
                }
                "BIGINT" | "INT8" | "BIGSERIAL" | "MYSQL_TYPE_LONGLONG" => {
                    &["BIGINT", "INT8", "INTEGER", "INT"]
                }
                _ => &["INTEGER", "INT", "INT4"],
            };
            if let Some(ct) = pick_target_type(target, candidates) {
                let keep_unsigned = parsed.unsigned && target.features().supports_unsigned;
                return build_from_column_type(ct, None, None, keep_unsigned, warnings);
            }
        }

        if matches!(
            base,
            "DECIMAL"
                | "NUMERIC"
                | "NUMBER"
                | "DEC"
                | "FIXED"
                | "MONEY"
                | "SMALLMONEY"
                | "MYSQL_TYPE_DECIMAL"
                | "MYSQL_TYPE_NEWDECIMAL"
        ) && let Some(ct) = pick_target_type(target, &["NUMERIC", "DECIMAL", "NUMBER"])
        {
            return build_from_column_type(ct, parsed.length, parsed.scale, false, warnings);
        }

        let float_candidates: &[&str] =
            if matches!(base, "FLOAT" | "REAL" | "FLOAT4" | "MYSQL_TYPE_FLOAT") {
                &["REAL", "FLOAT4", "FLOAT", "DOUBLE PRECISION", "DOUBLE"]
            } else {
                &["DOUBLE PRECISION", "DOUBLE", "FLOAT8", "FLOAT", "REAL"]
            };
        if let Some(ct) = pick_target_type(target, float_candidates) {
            return build_from_column_type(ct, None, None, false, warnings);
        }
    }

    // 6. Binary
    if type_kind(source_type) == TypeKind::Binary {
        let is_sized_binary = matches!(base, "BINARY" | "VARBINARY");
        let candidates = if is_sized_binary {
            &["VARBINARY", "BINARY", "BYTEA", "BLOB"][..]
        } else {
            &["BLOB", "BYTEA", "VARBINARY"][..]
        };
        if let Some(ct) = pick_target_type(target, candidates) {
            let len = if is_sized_binary { parsed.length } else { None };
            return build_from_column_type(ct, len, None, false, warnings);
        }
    }

    // 7. Temporal
    if let Some(temp) = temporal_kind(source_type) {
        let candidates: &[&str] = match temp {
            Temporal::Date => &["DATE"],
            Temporal::Time => {
                if base.contains("TZ") || base.contains("WITH TIME ZONE") {
                    &["TIMETZ", "TIME WITH TIME ZONE", "TIME"]
                } else {
                    &["TIME", "TIME WITHOUT TIME ZONE"]
                }
            }
            Temporal::DateTime => {
                if base == "TIMESTAMPTZ"
                    || base.contains("WITH TIME ZONE")
                    || base == "DATETIMEOFFSET"
                {
                    &[
                        "TIMESTAMPTZ",
                        "TIMESTAMP WITH TIME ZONE",
                        "TIMESTAMP",
                        "DATETIME",
                    ]
                } else if base == "TIMESTAMP" || base == "MYSQL_TYPE_TIMESTAMP" {
                    &["TIMESTAMP", "TIMESTAMP WITHOUT TIME ZONE", "DATETIME"]
                } else {
                    &["DATETIME", "TIMESTAMP", "TIMESTAMP WITHOUT TIME ZONE"]
                }
            }
        };
        if let Some(ct) = pick_target_type(target, candidates) {
            return build_from_column_type(ct, parsed.length, None, false, warnings);
        }
    }

    // 8. Text / String
    if type_kind(source_type) == TypeKind::Text {
        if matches!(base, "CHAR" | "NCHAR" | "CHARACTER" | "BPCHAR")
            && let Some(ct) = pick_target_type(target, &["CHAR", "CHARACTER", "VARCHAR", "TEXT"])
        {
            return build_from_column_type(
                ct,
                Some(parsed.length.unwrap_or(1)),
                None,
                false,
                warnings,
            );
        }
        if matches!(
            base,
            "VARCHAR"
                | "NVARCHAR"
                | "CHARACTER VARYING"
                | "STRING"
                | "MYSQL_TYPE_VARCHAR"
                | "MYSQL_TYPE_VAR_STRING"
        ) && let Some(ct) = pick_target_type(target, &["VARCHAR", "CHARACTER VARYING", "TEXT"])
        {
            return build_from_column_type(
                ct,
                Some(parsed.length.unwrap_or(255)),
                None,
                false,
                warnings,
            );
        }
        if let Some(ct) = pick_target_type(target, &["TEXT", "VARCHAR", "CHARACTER VARYING"]) {
            return build_from_column_type(ct, parsed.length, None, false, warnings);
        }
    }

    // 9. Exact match on target column_types or fallback to default_column_type
    if let Some(ct) = target.column_type(base) {
        return build_from_column_type(ct, parsed.length, parsed.scale, false, warnings);
    }

    let fallback = target.default_column_type().to_string();
    warnings.push(TypeMapWarning {
        kind: TypeMapWarningKind::FallbackDefaultType,
        source_type: source_type.trim().to_string(),
        mapped_type: fallback.clone(),
    });
    TypeMapResult {
        sql_type: fallback,
        length: None,
        scale: None,
        unsigned: false,
        warnings,
    }
}

fn format_mapped_preview(res: &TypeMapResult) -> String {
    match (res.length, res.scale) {
        (Some(l), Some(s)) => format!("{}({l}, {s})", res.sql_type),
        (Some(l), None) => format!("{}({l})", res.sql_type),
        _ => res.sql_type.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::object::{ObjectKind, Scope};
    use naviduck_sql::dialect::{
        ContextSelection, DialectFeatures, ExplainStyle, TableOptionStyle,
    };
    use naviduck_sql::span::Lex;

    #[derive(Debug)]
    struct MockPgDialect;

    impl Dialect for MockPgDialect {
        fn id(&self) -> &'static str {
            "mock_pg"
        }
        fn lex(&self) -> Lex {
            Lex::POSTGRES
        }
        fn quote_ident(&self, name: &str) -> String {
            format!("\"{name}\"")
        }
        fn string_literal(&self, value: &str) -> String {
            format!("'{value}'")
        }
        fn qualify_prefix<'a>(&self, scope: &'a Scope) -> Option<&'a str> {
            scope.schema.as_deref()
        }
        fn object_kinds(&self) -> &'static [ObjectKind] {
            &[ObjectKind::Table]
        }
        fn begin_transaction(&self) -> &'static str {
            "BEGIN"
        }
        fn is_system_database(&self, _: &str) -> bool {
            false
        }
        fn is_system_schema(&self, _: &str) -> bool {
            false
        }
        fn extra_keywords(&self) -> &'static [&'static str] {
            &[]
        }
        fn extra_functions(&self) -> &'static [&'static str] {
            &[]
        }
        fn rename_object(&self, _: &Scope, _: ObjectKind, _: &str, _: &str) -> Option<String> {
            None
        }
        fn duplicate_table(
            &self,
            _: &Scope,
            _: &str,
            _: &str,
            _: bool,
            _: Option<&str>,
        ) -> Option<Vec<String>> {
            None
        }
        fn console_prompt(&self, _: &str, _: bool, _: bool) -> String {
            ">".into()
        }
        fn context_selection(&self) -> ContextSelection {
            ContextSelection::Schema
        }
        fn features(&self) -> DialectFeatures {
            DialectFeatures {
                has_schemas: true,
                supports_unsigned: false,
                ..DialectFeatures::default()
            }
        }
        fn table_option_style(&self) -> TableOptionStyle {
            TableOptionStyle::StorageParameters
        }
        fn explain_style(&self) -> ExplainStyle {
            ExplainStyle::JsonNodes
        }
        fn default_column_type(&self) -> &'static str {
            "text"
        }
        fn column_types(&self) -> &'static [ColumnType] {
            const TYPES: &[ColumnType] = &[
                ColumnType {
                    name: "integer",
                    synonyms: &["INT", "INT4"],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "smallint",
                    synonyms: &["INT2"],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "bigint",
                    synonyms: &["INT8"],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "character varying",
                    synonyms: &["VARCHAR"],
                    args: TypeArgs::Length,
                },
                ColumnType {
                    name: "text",
                    synonyms: &[],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "numeric",
                    synonyms: &["DECIMAL"],
                    args: TypeArgs::LengthAndScale,
                },
                ColumnType {
                    name: "double precision",
                    synonyms: &["DOUBLE", "FLOAT8"],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "boolean",
                    synonyms: &["BOOL"],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "timestamp with time zone",
                    synonyms: &["TIMESTAMPTZ"],
                    args: TypeArgs::Length,
                },
                ColumnType {
                    name: "timestamp without time zone",
                    synonyms: &["TIMESTAMP"],
                    args: TypeArgs::Length,
                },
                ColumnType {
                    name: "bytea",
                    synonyms: &["BLOB"],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "jsonb",
                    synonyms: &[],
                    args: TypeArgs::None,
                },
                ColumnType {
                    name: "uuid",
                    synonyms: &[],
                    args: TypeArgs::None,
                },
            ];
            TYPES
        }
    }

    #[test]
    fn widens_unsigned_integers_and_drops_unsupported_length_args() {
        let pg = MockPgDialect;
        let tiny_u = map_column_type("tinyint unsigned", &pg);
        assert_eq!(tiny_u.sql_type, "smallint");
        assert_eq!(tiny_u.length, None);
        assert_eq!(tiny_u.warnings[0].kind, TypeMapWarningKind::UnsignedWidened);

        let int_u = map_column_type("int(11) unsigned", &pg);
        assert_eq!(int_u.sql_type, "bigint");
        assert_eq!(int_u.length, None);

        let big_u = map_column_type("bigint unsigned", &pg);
        assert_eq!(big_u.sql_type, "numeric");
        assert_eq!(big_u.length, Some(20));
        assert_eq!(big_u.scale, Some(0));

        let int_signed = map_column_type("int(11)", &pg);
        assert_eq!(int_signed.sql_type, "integer");
        assert_eq!(int_signed.length, None);
        assert!(int_signed.warnings.is_empty());
    }

    #[test]
    fn maps_boolean_enum_blob_decimal_json_and_fallback() {
        let pg = MockPgDialect;
        assert_eq!(map_column_type("tinyint(1)", &pg).sql_type, "boolean");
        assert_eq!(map_column_type("longblob", &pg).sql_type, "bytea");
        assert_eq!(map_column_type("json", &pg).sql_type, "jsonb");

        let dec = map_column_type("decimal(12, 4)", &pg);
        assert_eq!(dec.sql_type, "numeric");
        assert_eq!((dec.length, dec.scale), (Some(12), Some(4)));

        let en = map_column_type("enum('draft','published_ready')", &pg);
        assert_eq!(en.sql_type, "character varying");
        assert_eq!(en.length, Some(32));
        assert_eq!(
            en.warnings[0].kind,
            TypeMapWarningKind::EnumConvertedToVarchar
        );

        let unk = map_column_type("geometrycollection", &pg);
        assert_eq!(unk.sql_type, "text");
        assert_eq!(
            unk.warnings[0].kind,
            TypeMapWarningKind::FallbackDefaultType
        );
    }
}
