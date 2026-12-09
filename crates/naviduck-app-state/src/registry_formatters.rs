//! Precompiled declarative cell formatters for result grids (`03-plugin-api.md` §7).
//!
//! Rules are declared statically in `naviduck.json` and compiled once when a plugin activates so
//! `GridDelegate::render_td` performs zero JS invocations and only pure Rust matching/formatting.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui_kit::{Global, SharedString};
use naviduck_model::plugins::{
    CellFormatterDisplayDecl, PluginCellFormatterDecl, SemanticColorToken, TimestampTimezone,
    UnixTimestampUnit,
};
use naviduck_util::sql_type::{TypeKind, type_kind};
use regex::{Regex, RegexBuilder};

use crate::registry::{Registry, RegistryError, Source};

const REGEX_SIZE_LIMIT_BYTES: usize = 1 << 20;

/// Result of evaluating all matching formatters for a single non-null cell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormattedCell {
    pub text: Option<String>,
    pub foreground: Option<SemanticColorToken>,
    pub background: Option<SemanticColorToken>,
}

/// Reason a declarative `cell_formatters` rule failed validation or compilation.
#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum CellFormatterCompileError {
    #[error("cell formatter id cannot be empty")]
    EmptyId,
    #[error("cell formatter id `{0}` cannot contain `/`")]
    SlashInId(String),
    #[error("unix_timestamp formatter `{0}` requires a non-empty format string")]
    EmptyTimestampFormat(String),
    #[error("invalid {field} regex `{pattern}`: {message}")]
    InvalidRegex {
        field: &'static str,
        pattern: String,
        message: String,
    },
    #[error("invalid {field} semantic color `{token}`: {message}")]
    InvalidColorToken {
        field: &'static str,
        token: String,
        message: String,
    },
    #[error("color formatter must specify at least one of `token` or `background`")]
    EmptyColorDisplay,
}

#[derive(Clone, Debug)]
enum TypeMatcher {
    Kind(TypeKind),
    ExactOrBase(String),
}

impl TypeMatcher {
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let kind = match trimmed.to_ascii_lowercase().as_str() {
            "number" => Some(TypeKind::Number),
            "text" => Some(TypeKind::Text),
            "time" => Some(TypeKind::Time),
            "bool" | "boolean" => Some(TypeKind::Bool),
            "binary" => Some(TypeKind::Binary),
            "json" => Some(TypeKind::Json),
            _ => None,
        };
        match kind {
            Some(kind) => Some(Self::Kind(kind)),
            None => Some(Self::ExactOrBase(trimmed.to_owned())),
        }
    }

    fn matches(&self, full_type_name: &str, base_type_name: &str, kind: TypeKind) -> bool {
        match self {
            Self::Kind(expected) => kind == *expected,
            Self::ExactOrBase(pattern) => {
                full_type_name.eq_ignore_ascii_case(pattern)
                    || (!base_type_name.is_empty() && base_type_name.eq_ignore_ascii_case(pattern))
            }
        }
    }
}

#[derive(Clone, Debug)]
enum CompiledDisplay {
    UnixTimestamp {
        unit: UnixTimestampUnit,
        format: String,
        timezone: TimestampTimezone,
    },
    JsonPretty {
        max_len: Option<usize>,
    },
    EnumMap {
        map: BTreeMap<String, String>,
        fallback: Option<String>,
    },
    Number {
        decimals: Option<u8>,
        thousands: bool,
        prefix: Option<String>,
        suffix: Option<String>,
    },
    Template {
        template: String,
    },
    Color {
        foreground: Option<SemanticColorToken>,
        background: Option<SemanticColorToken>,
    },
}

/// Precompiled declarative formatter rule stored in [`CellFormatterRegistry`].
#[derive(Clone, Debug)]
pub struct CompiledCellFormatter {
    pub key: SharedString,
    pub id: String,
    type_matchers: Vec<TypeMatcher>,
    column_regex: Option<Regex>,
    value_regex: Option<Regex>,
    display: CompiledDisplay,
}

impl CompiledCellFormatter {
    /// Validates and precompiles a single manifest rule for `plugin_id`.
    pub fn compile(
        plugin_id: &str,
        decl: &PluginCellFormatterDecl,
    ) -> Result<Self, CellFormatterCompileError> {
        let id = decl.id.trim();
        if id.is_empty() {
            return Err(CellFormatterCompileError::EmptyId);
        }
        if id.contains('/') {
            return Err(CellFormatterCompileError::SlashInId(decl.id.clone()));
        }

        let column_regex = compile_optional_regex("column", decl.match_rule.column.as_deref())?;
        let value_regex = compile_optional_regex("value", decl.match_rule.value.as_deref())?;
        let type_matchers = decl
            .match_rule
            .types
            .iter()
            .filter_map(|t| TypeMatcher::parse(t))
            .collect();

        let display = match &decl.display {
            CellFormatterDisplayDecl::UnixTimestamp {
                unit,
                format,
                timezone,
            } => {
                if format.trim().is_empty() {
                    return Err(CellFormatterCompileError::EmptyTimestampFormat(
                        decl.id.clone(),
                    ));
                }
                CompiledDisplay::UnixTimestamp {
                    unit: *unit,
                    format: format.clone(),
                    timezone: *timezone,
                }
            }
            CellFormatterDisplayDecl::JsonPretty { max_len } => {
                CompiledDisplay::JsonPretty { max_len: *max_len }
            }
            CellFormatterDisplayDecl::EnumMap { map, fallback } => CompiledDisplay::EnumMap {
                map: map.clone(),
                fallback: fallback.clone(),
            },
            CellFormatterDisplayDecl::Number {
                decimals,
                thousands,
                prefix,
                suffix,
            } => CompiledDisplay::Number {
                decimals: *decimals,
                thousands: *thousands,
                prefix: prefix.clone(),
                suffix: suffix.clone(),
            },
            CellFormatterDisplayDecl::Template { template } => CompiledDisplay::Template {
                template: template.clone(),
            },
            CellFormatterDisplayDecl::Color { token, background } => {
                let foreground = token
                    .as_deref()
                    .map(|raw| parse_color_token("token", raw))
                    .transpose()?;
                let background = background
                    .as_deref()
                    .map(|raw| parse_color_token("background", raw))
                    .transpose()?;
                if foreground.is_none() && background.is_none() {
                    return Err(CellFormatterCompileError::EmptyColorDisplay);
                }
                CompiledDisplay::Color {
                    foreground,
                    background,
                }
            }
        };

        Ok(Self {
            key: format!("{plugin_id}/{id}").into(),
            id: id.to_owned(),
            type_matchers,
            column_regex,
            value_regex,
            display,
        })
    }

    /// Evaluates static column-level predicates (`types` and `column` regex).
    ///
    /// Called only when grid columns or formatter registrations change.
    pub fn matches_column(&self, column_name: &str, column_type: Option<&str>) -> bool {
        if !self.type_matchers.is_empty() {
            let Some(raw_type) = column_type.map(str::trim).filter(|t| !t.is_empty()) else {
                return false;
            };
            let base = sql_base_type_name(raw_type);
            let kind = type_kind(raw_type);
            if !self
                .type_matchers
                .iter()
                .any(|matcher| matcher.matches(raw_type, base, kind))
            {
                return false;
            }
        }

        if let Some(re) = &self.column_regex
            && !re.is_match(column_name)
        {
            return false;
        }

        true
    }

    /// Applies this rule to `raw_value` when its optional `value` regex matches.
    pub fn apply_to_value(&self, raw_value: &str, out: &mut FormattedCell) {
        if let Some(re) = &self.value_regex
            && !re.is_match(raw_value)
        {
            return;
        }

        match &self.display {
            CompiledDisplay::UnixTimestamp {
                unit,
                format,
                timezone,
            } => {
                if let Some(formatted) = format_unix_timestamp(raw_value, *unit, format, *timezone)
                {
                    out.text = Some(formatted);
                }
            }
            CompiledDisplay::JsonPretty { max_len } => {
                if let Some(formatted) = format_json_pretty(raw_value, *max_len) {
                    out.text = Some(formatted);
                }
            }
            CompiledDisplay::EnumMap { map, fallback } => {
                if let Some(mapped) = map
                    .get(raw_value)
                    .or_else(|| map.get(raw_value.trim()))
                    .cloned()
                    .or_else(|| fallback.clone())
                {
                    out.text = Some(mapped);
                }
            }
            CompiledDisplay::Number {
                decimals,
                thousands,
                prefix,
                suffix,
            } => {
                if let Some(formatted) = format_number(
                    raw_value,
                    *decimals,
                    *thousands,
                    prefix.as_deref(),
                    suffix.as_deref(),
                ) {
                    out.text = Some(formatted);
                }
            }
            CompiledDisplay::Template { template } => {
                out.text = Some(template.replace("{value}", raw_value));
            }
            CompiledDisplay::Color {
                foreground,
                background,
            } => {
                if let Some(fg) = *foreground {
                    out.foreground = Some(fg);
                }
                if let Some(bg) = *background {
                    out.background = Some(bg);
                }
            }
        }
    }
}

/// Evaluates all column-matched formatters in registration order for one cell value.
pub fn evaluate_column_formatters(
    formatters: &[Arc<CompiledCellFormatter>],
    raw_value: &str,
) -> Option<FormattedCell> {
    if formatters.is_empty() {
        return None;
    }
    let mut out = FormattedCell::default();
    for formatter in formatters {
        formatter.apply_to_value(raw_value, &mut out);
    }
    if out.text.is_some() || out.foreground.is_some() || out.background.is_some() {
        Some(out)
    } else {
        None
    }
}

/// Global registry of active declarative cell formatters keyed by `<plugin_id>/<fmt_id>`.
#[derive(Default)]
pub struct CellFormatterRegistry {
    inner: Registry<Arc<CompiledCellFormatter>>,
    revision: u64,
}

impl Global for CellFormatterRegistry {}

impl CellFormatterRegistry {
    /// Monotonically increasing counter bumped whenever entries are added or removed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn register(
        &mut self,
        source: Source,
        formatter: CompiledCellFormatter,
    ) -> Result<(), RegistryError> {
        let key = formatter.key.clone();
        self.inner.register(key, source, Arc::new(formatter))?;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    pub fn unregister_source(&mut self, source: &Source) {
        let before = self.inner.len();
        self.inner.unregister_source(source);
        if self.inner.len() != before {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn get(&self, key: &str) -> Option<&Arc<CompiledCellFormatter>> {
        self.inner.get(key)
    }

    pub fn iter(
        &self,
    ) -> impl Iterator<Item = (&SharedString, &Source, &Arc<CompiledCellFormatter>)> {
        self.inner.iter()
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Collects all registered formatters matching `(column_name, column_type)`.
    pub fn match_column(
        &self,
        column_name: &str,
        column_type: Option<&str>,
    ) -> Vec<Arc<CompiledCellFormatter>> {
        self.inner
            .iter()
            .filter(|(_, _, f)| f.matches_column(column_name, column_type))
            .map(|(_, _, f)| Arc::clone(f))
            .collect()
    }
}

fn compile_optional_regex(
    field: &'static str,
    pattern: Option<&str>,
) -> Result<Option<Regex>, CellFormatterCompileError> {
    let Some(pattern) = pattern else {
        return Ok(None);
    };
    RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT_BYTES)
        .build()
        .map(Some)
        .map_err(|err| CellFormatterCompileError::InvalidRegex {
            field,
            pattern: pattern.to_owned(),
            message: err.to_string(),
        })
}

fn parse_color_token(
    field: &'static str,
    raw: &str,
) -> Result<SemanticColorToken, CellFormatterCompileError> {
    SemanticColorToken::parse(raw).map_err(|message| CellFormatterCompileError::InvalidColorToken {
        field,
        token: raw.to_owned(),
        message,
    })
}

fn sql_base_type_name(type_name: &str) -> &str {
    type_name
        .trim()
        .split(|ch: char| ch == '(' || ch.is_whitespace())
        .next()
        .unwrap_or("")
        .trim_end_matches("[]")
}

fn format_unix_timestamp(
    raw: &str,
    unit: UnixTimestampUnit,
    format: &str,
    timezone: TimestampTimezone,
) -> Option<String> {
    let n: i64 = raw.trim().parse().ok()?;
    let ts = match unit {
        UnixTimestampUnit::S => jiff::Timestamp::from_second(n).ok()?,
        UnixTimestampUnit::Ms => jiff::Timestamp::from_millisecond(n).ok()?,
    };
    let tz = match timezone {
        TimestampTimezone::Utc => jiff::tz::TimeZone::UTC,
        TimestampTimezone::Local => jiff::tz::TimeZone::system(),
    };
    let zoned = ts.to_zoned(tz);
    let formatted = zoned.strftime(format).to_string();
    if formatted.is_empty() {
        None
    } else {
        Some(formatted)
    }
}

fn format_json_pretty(raw: &str, max_len: Option<usize>) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let pretty = serde_json::to_string_pretty(&parsed).ok()?;
    let single_line = pretty.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    Some(truncate_chars(&single_line, max_len))
}

fn truncate_chars(text: &str, max_len: Option<usize>) -> String {
    let Some(limit) = max_len else {
        return text.to_owned();
    };
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    if limit == 0 {
        return String::new();
    }
    let keep = limit.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

fn format_number(
    raw: &str,
    decimals: Option<u8>,
    thousands: bool,
    prefix: Option<&str>,
    suffix: Option<&str>,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val: f64 = trimmed.parse().ok()?;
    if !val.is_finite() {
        return None;
    }

    let rendered = match decimals {
        Some(prec) => {
            let formatted = format!("{val:.prec$}", prec = usize::from(prec));
            // Normalize "-0" / "-0.00" produced by floating point rounding near zero.
            if let Some(rest) = formatted.strip_prefix('-')
                && rest.bytes().all(|b| b == b'0' || b == b'.')
            {
                rest.to_owned()
            } else {
                formatted
            }
        }
        None => trimmed.to_owned(),
    };

    let grouped = if thousands {
        insert_thousands_separators(&rendered)
    } else {
        rendered
    };

    let mut out = String::with_capacity(
        prefix.map_or(0, str::len) + grouped.len() + suffix.map_or(0, str::len),
    );
    if let Some(p) = prefix {
        out.push_str(p);
    }
    out.push_str(&grouped);
    if let Some(s) = suffix {
        out.push_str(s);
    }
    Some(out)
}

fn insert_thousands_separators(rendered: &str) -> String {
    let (sign, rest) = if let Some(r) = rendered.strip_prefix('-') {
        ("-", r)
    } else if let Some(r) = rendered.strip_prefix('+') {
        ("+", r)
    } else {
        ("", rendered)
    };
    // Skip exponent notation to avoid misplacing commas in scientific values.
    if rest.contains(['e', 'E']) {
        return rendered.to_owned();
    }
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    if int_part.len() <= 3 || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return rendered.to_owned();
    }

    let mut with_commas = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (int_part.len() - idx).is_multiple_of(3) {
            with_commas.push(',');
        }
        with_commas.push(ch);
    }

    let mut out = String::with_capacity(
        sign.len() + with_commas.len() + frac_part.map_or(0, |f| f.len() + 1),
    );
    out.push_str(sign);
    out.push_str(&with_commas);
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use naviduck_model::plugins::CellFormatterMatchDecl;

    use super::*;

    fn decl(
        id: &str,
        match_rule: CellFormatterMatchDecl,
        display: CellFormatterDisplayDecl,
    ) -> PluginCellFormatterDecl {
        PluginCellFormatterDecl {
            id: id.into(),
            match_rule,
            display,
        }
    }

    #[test]
    fn column_match_checks_types_and_column_regex() {
        let rule = CompiledCellFormatter::compile(
            "com.example.fmt",
            &decl(
                "ts",
                CellFormatterMatchDecl {
                    types: vec!["bigint".into(), "int".into()],
                    column: Some("^(created|updated)_at$".into()),
                    value: None,
                },
                CellFormatterDisplayDecl::UnixTimestamp {
                    unit: UnixTimestampUnit::S,
                    format: "%Y-%m-%d %H:%M:%S".into(),
                    timezone: TimestampTimezone::Utc,
                },
            ),
        )
        .unwrap();

        assert!(rule.matches_column("created_at", Some("bigint(20) unsigned")));
        assert!(rule.matches_column("updated_at", Some("INT")));
        assert!(!rule.matches_column("other_col", Some("bigint")));
        assert!(!rule.matches_column("created_at", Some("varchar(64)")));
        assert!(!rule.matches_column("created_at", None));
    }

    #[test]
    fn type_matcher_supports_type_kind_categories() {
        let rule = CompiledCellFormatter::compile(
            "com.example.fmt",
            &decl(
                "nums",
                CellFormatterMatchDecl {
                    types: vec!["number".into()],
                    column: None,
                    value: None,
                },
                CellFormatterDisplayDecl::Number {
                    decimals: Some(2),
                    thousands: true,
                    prefix: Some("$".into()),
                    suffix: None,
                },
            ),
        )
        .unwrap();

        assert!(rule.matches_column("amount", Some("decimal(10,2)")));
        assert!(rule.matches_column("count", Some("bigint")));
        assert!(!rule.matches_column("name", Some("varchar(50)")));
    }

    #[test]
    fn formats_all_six_display_kinds() {
        let ts = Arc::new(
            CompiledCellFormatter::compile(
                "p",
                &decl(
                    "ts",
                    CellFormatterMatchDecl::default(),
                    CellFormatterDisplayDecl::UnixTimestamp {
                        unit: UnixTimestampUnit::Ms,
                        format: "%Y-%m-%d %H:%M:%S".into(),
                        timezone: TimestampTimezone::Utc,
                    },
                ),
            )
            .unwrap(),
        );
        assert_eq!(
            evaluate_column_formatters(&[ts], "1700000000123")
                .unwrap()
                .text
                .as_deref(),
            Some("2023-11-14 22:13:20")
        );

        let json = Arc::new(
            CompiledCellFormatter::compile(
                "p",
                &decl(
                    "json",
                    CellFormatterMatchDecl::default(),
                    CellFormatterDisplayDecl::JsonPretty { max_len: Some(20) },
                ),
            )
            .unwrap(),
        );
        let j = evaluate_column_formatters(&[json], r#"{"a":1,"nested":{"b":2}}"#)
            .unwrap()
            .text
            .unwrap();
        assert!(j.starts_with('{') && j.ends_with('…'));
        assert!(j.chars().count() <= 20);

        let mut map = BTreeMap::new();
        map.insert("1".into(), "Active".into());
        let enums = Arc::new(
            CompiledCellFormatter::compile(
                "p",
                &decl(
                    "enum",
                    CellFormatterMatchDecl::default(),
                    CellFormatterDisplayDecl::EnumMap {
                        map,
                        fallback: Some("Unknown".into()),
                    },
                ),
            )
            .unwrap(),
        );
        assert_eq!(
            evaluate_column_formatters(std::slice::from_ref(&enums), "1")
                .unwrap()
                .text
                .as_deref(),
            Some("Active")
        );
        assert_eq!(
            evaluate_column_formatters(&[enums], "99")
                .unwrap()
                .text
                .as_deref(),
            Some("Unknown")
        );

        let num = Arc::new(
            CompiledCellFormatter::compile(
                "p",
                &decl(
                    "num",
                    CellFormatterMatchDecl::default(),
                    CellFormatterDisplayDecl::Number {
                        decimals: Some(2),
                        thousands: true,
                        prefix: Some("$".into()),
                        suffix: Some(" USD".into()),
                    },
                ),
            )
            .unwrap(),
        );
        assert_eq!(
            evaluate_column_formatters(std::slice::from_ref(&num), "1234567.8")
                .unwrap()
                .text
                .as_deref(),
            Some("$1,234,567.80 USD")
        );
        assert_eq!(
            evaluate_column_formatters(&[num], "-1234.5")
                .unwrap()
                .text
                .as_deref(),
            Some("$-1,234.50 USD")
        );

        let tpl = Arc::new(
            CompiledCellFormatter::compile(
                "p",
                &decl(
                    "tpl",
                    CellFormatterMatchDecl::default(),
                    CellFormatterDisplayDecl::Template {
                        template: "#{value}".into(),
                    },
                ),
            )
            .unwrap(),
        );
        assert_eq!(
            evaluate_column_formatters(&[tpl], "42")
                .unwrap()
                .text
                .as_deref(),
            Some("#42")
        );

        let color = Arc::new(
            CompiledCellFormatter::compile(
                "p",
                &decl(
                    "err",
                    CellFormatterMatchDecl {
                        value: Some("^ERROR".into()),
                        ..Default::default()
                    },
                    CellFormatterDisplayDecl::Color {
                        token: Some("danger".into()),
                        background: Some("find_highlight".into()),
                    },
                ),
            )
            .unwrap(),
        );
        let styled =
            evaluate_column_formatters(std::slice::from_ref(&color), "ERROR: boom").unwrap();
        assert_eq!(styled.foreground, Some(SemanticColorToken::Danger));
        assert_eq!(styled.background, Some(SemanticColorToken::FindHighlight));
        assert!(evaluate_column_formatters(&[color], "OK").is_none());
    }

    #[test]
    fn rejects_invalid_regex_and_raw_color_tokens() {
        let bad_regex = CompiledCellFormatter::compile(
            "p",
            &decl(
                "bad_re",
                CellFormatterMatchDecl {
                    column: Some("[unclosed".into()),
                    ..Default::default()
                },
                CellFormatterDisplayDecl::Template {
                    template: "{value}".into(),
                },
            ),
        );
        assert!(matches!(
            bad_regex,
            Err(CellFormatterCompileError::InvalidRegex {
                field: "column",
                ..
            })
        ));

        let raw_hex = CompiledCellFormatter::compile(
            "p",
            &decl(
                "raw_hex",
                CellFormatterMatchDecl::default(),
                CellFormatterDisplayDecl::Color {
                    token: Some("#ff0000".into()),
                    background: None,
                },
            ),
        );
        assert!(matches!(
            raw_hex,
            Err(CellFormatterCompileError::InvalidColorToken { field: "token", .. })
        ));
    }

    #[test]
    fn registry_tracks_revision_and_unregisters_by_source() {
        let mut reg = CellFormatterRegistry::default();
        assert_eq!(reg.revision(), 0);
        let fmt = CompiledCellFormatter::compile(
            "com.example.a",
            &decl(
                "r1",
                CellFormatterMatchDecl::default(),
                CellFormatterDisplayDecl::Template {
                    template: "{value}".into(),
                },
            ),
        )
        .unwrap();
        reg.register(Source::Plugin("com.example.a".into()), fmt)
            .unwrap();
        assert_eq!(reg.revision(), 1);
        assert_eq!(reg.len(), 1);

        reg.unregister_source(&Source::Plugin("com.example.a".into()));
        assert_eq!(reg.revision(), 2);
        assert!(reg.is_empty());
    }
}
