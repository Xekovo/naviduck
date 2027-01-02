//! Deterministic generator execution (`43` kinds), length/range clamping, Luhn check digits,
//! uniqueness enforcement, and `auto_match_generator` (`91-data-generation.md` §3.1–§3.3).

use std::collections::{HashMap, HashSet};

use jiff::civil::{Date, DateTime, Time};
use jiff::{SignedDuration, ToSpan as _};
use rand::{Rng as _, RngCore as _};
use rand_chacha::ChaCha8Rng;

use naviduck_db::ForeignKey;
use naviduck_model::datagen::{
    ColumnGeneratorConfig, GeneratorKind, GeneratorLocale, StringCharset, UuidVariant,
};
use naviduck_model::transfer::ExportValue;
use naviduck_transfer_core::codec::sql::is_plain_sql_number;
use naviduck_util::sql_type::{self, Choices, Temporal, TypeKind};

use super::corpus;
use super::regex_gen::{RegexAst, generate_from_ast, validate_regex_pattern};

/// Column metadata enriched from `ColumnInfo`, `ForeignKey`, and optional `TableDesign`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnMeta {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub auto_increment: bool,
    pub generated: bool,
    pub identity: bool,
    pub default: Option<String>,
    pub max_length: Option<usize>,
    pub decimal_scale: Option<u8>,
    pub foreign_key: Option<ForeignKey>,
}

impl ColumnMeta {
    /// Default inclusion rule (`91-data-generation.md` §2.2): auto-increment, identity, and
    /// `GENERATED ALWAYS` columns are excluded by default so the database supplies them.
    pub fn default_included(&self) -> bool {
        !(self.auto_increment || self.generated || self.identity)
    }

    pub fn allows_null_percent(&self) -> bool {
        self.nullable && !self.primary_key
    }
}

/// Sampled parent key pools keyed by `(schema_lower, table_lower, column_lower)`.
pub type FkPoolMap = HashMap<(String, String, String), Vec<ExportValue>>;

pub fn fk_pool_key(schema: &str, table: &str, column: &str) -> (String, String, String) {
    (
        schema.trim().to_ascii_lowercase(),
        table.trim().to_ascii_lowercase(),
        column.trim().to_ascii_lowercase(),
    )
}

/// Parses `(N)` or `(P, S)` from a SQL column type string.
pub fn parse_type_precision_scale(type_name: &str) -> (Option<usize>, Option<u8>) {
    let Some(open) = type_name.find('(') else {
        return (None, None);
    };
    let Some(close_rel) = type_name[open + 1..].find(')') else {
        return (None, None);
    };
    let inner = &type_name[open + 1..open + 1 + close_rel];
    let mut parts = inner.split(',').map(|s| s.trim());
    let first = parts.next().and_then(|s| s.parse::<usize>().ok());
    let second = parts.next().and_then(|s| s.parse::<u8>().ok());
    (first, second)
}

/// Returns the inclusive signed/unsigned integer bounds implied by `type_name`.
pub fn sql_integer_bounds(type_name: &str) -> (i64, i64) {
    let lower = type_name.to_ascii_lowercase();
    let unsigned = lower.contains("unsigned");
    let base = lower
        .split(|c: char| c == '(' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .trim_end_matches("[]");
    match base {
        "tinyint" => {
            if unsigned {
                (0, 255)
            } else {
                (-128, 127)
            }
        }
        "smallint" | "int2" | "smallserial" => {
            if unsigned {
                (0, 65_535)
            } else {
                (-32_768, 32_767)
            }
        }
        "mediumint" | "mysql_type_int24" => {
            if unsigned {
                (0, 16_777_215)
            } else {
                (-8_388_608, 8_388_607)
            }
        }
        "year" | "mysql_type_year" => (1901, 2155),
        "int" | "integer" | "int4" | "serial" | "mysql_type_long" => {
            if unsigned {
                (0, u32::MAX as i64)
            } else {
                (i32::MIN as i64, i32::MAX as i64)
            }
        }
        _ => {
            if unsigned {
                (0, i64::MAX)
            } else {
                (i64::MIN, i64::MAX)
            }
        }
    }
}

/// Auto-matches a column's default [`ColumnGeneratorConfig`] (`91-data-generation.md` §3.2).
pub fn auto_match_generator(col: &ColumnMeta) -> ColumnGeneratorConfig {
    let mut cfg = ColumnGeneratorConfig::default();
    if let Some(scale) = col.decimal_scale {
        cfg.scale = scale.min(10);
    }
    if let Some(max_len) = col.max_length {
        cfg.max_len = cfg.max_len.min(max_len).max(1);
        cfg.min_len = cfg.min_len.min(cfg.max_len);
    }

    // 1. Foreign key reference takes precedence.
    if let Some(fk) = &col.foreign_key {
        cfg.kind = GeneratorKind::ForeignKeyLookup;
        cfg.fk_schema = fk.schema.clone();
        cfg.fk_table = fk.table.clone();
        cfg.fk_column = fk.referenced.clone();
        return cfg;
    }

    let type_lower = col.type_name.to_ascii_lowercase();
    let name_lower = col.name.to_ascii_lowercase();

    // 2. Enum / Set explicit choices.
    if let Some(choices) = sql_type::choices(&col.type_name) {
        cfg.kind = GeneratorKind::EnumSet;
        match choices {
            Choices::One(items) => {
                cfg.custom_items = items;
                cfg.enum_is_set = false;
            }
            Choices::Many(items) => {
                cfg.custom_items = items;
                cfg.enum_is_set = true;
            }
        }
        return cfg;
    }

    // 3. Non-FK primary key.
    if col.primary_key {
        if sql_type::is_integer_sql_type(&col.type_name) {
            cfg.kind = GeneratorKind::AutoIncrement;
            cfg.start = 1;
            cfg.step = 1;
            return cfg;
        }
        if type_lower.contains("uuid")
            || type_lower.contains("uniqueidentifier")
            || col.max_length == Some(36)
        {
            cfg.kind = GeneratorKind::Uuid;
            return cfg;
        }
    }

    // 4. Temporal / Boolean / Binary / Json explicit SQL types before name heuristics.
    if let Some(temporal) = sql_type::temporal_kind(&col.type_name) {
        cfg.kind = match temporal {
            Temporal::Date => GeneratorKind::Date,
            Temporal::Time => GeneratorKind::Time,
            Temporal::DateTime => GeneratorKind::DateTime,
        };
        return cfg;
    }
    if type_lower.starts_with("year") {
        cfg.kind = GeneratorKind::Year;
        return cfg;
    }
    if type_lower.starts_with("uuid") || type_lower.starts_with("uniqueidentifier") {
        cfg.kind = GeneratorKind::Uuid;
        return cfg;
    }
    match sql_type::type_kind(&col.type_name) {
        TypeKind::Bool => {
            cfg.kind = GeneratorKind::Boolean;
            return cfg;
        }
        TypeKind::Binary => {
            cfg.kind = GeneratorKind::RandomBytes;
            return cfg;
        }
        TypeKind::Json => {
            cfg.kind = GeneratorKind::JsonDocument;
            return cfg;
        }
        _ => {}
    }

    // 5. Column-name heuristics for Text / Number columns.
    let kind = sql_type::type_kind(&col.type_name);
    if kind == TypeKind::Text || kind == TypeKind::Other {
        if name_lower.contains("email") {
            cfg.kind = GeneratorKind::Email;
            return cfg;
        }
        if name_lower.contains("phone")
            || name_lower.contains("mobile")
            || name_lower.contains("tel")
        {
            cfg.kind = GeneratorKind::Phone;
            return cfg;
        }
        if name_lower.contains("uuid") || name_lower.contains("guid") {
            cfg.kind = GeneratorKind::Uuid;
            return cfg;
        }
        if name_lower.contains("url") || name_lower.contains("website") {
            cfg.kind = GeneratorKind::Url;
            return cfg;
        }
        if name_lower == "ip" || name_lower.ends_with("_ip") || name_lower.contains("ip_addr") {
            cfg.kind = GeneratorKind::Ipv4;
            return cfg;
        }
        if name_lower.contains("mac") {
            cfg.kind = GeneratorKind::MacAddress;
            return cfg;
        }
        if name_lower.contains("zip") || name_lower.contains("postal") {
            cfg.kind = GeneratorKind::PostalCode;
            return cfg;
        }
        if name_lower.contains("city") {
            cfg.kind = GeneratorKind::City;
            return cfg;
        }
        if name_lower.contains("country") {
            cfg.kind = GeneratorKind::Country;
            return cfg;
        }
        if name_lower.contains("company") || name_lower.contains("org") {
            cfg.kind = GeneratorKind::CompanyName;
            return cfg;
        }
        if name_lower.contains("username") {
            cfg.kind = GeneratorKind::Username;
            return cfg;
        }
        if name_lower.contains("name") {
            cfg.kind = GeneratorKind::FullName;
            return cfg;
        }
    }

    if kind == TypeKind::Number {
        if (name_lower.contains("price") || name_lower.contains("amount"))
            && !sql_type::is_integer_sql_type(&col.type_name)
        {
            cfg.kind = GeneratorKind::CurrencyAmount;
            return cfg;
        }
        if sql_type::is_integer_sql_type(&col.type_name) {
            cfg.kind = GeneratorKind::RandomInteger;
            let (lo, hi) = sql_integer_bounds(&col.type_name);
            cfg.min_int = 0.clamp(lo, hi);
            cfg.max_int = 100_000.clamp(lo, hi);
            if cfg.min_int > cfg.max_int {
                cfg.min_int = lo;
                cfg.max_int = hi;
            }
        } else {
            cfg.kind = GeneratorKind::RandomDecimal;
        }
        return cfg;
    }

    cfg.kind = GeneratorKind::RandomString;
    cfg
}

/// Validates a column's generator configuration before previewing or executing.
pub fn validate_column_config(
    col: &ColumnMeta,
    cfg: &ColumnGeneratorConfig,
    unique: bool,
    row_count: u64,
) -> Result<(), String> {
    if cfg.kind == GeneratorKind::Regex {
        validate_regex_pattern(&cfg.regex_pattern)
            .map_err(|e| format!("column '{}': invalid regex: {e}", col.name))?;
    }
    if matches!(
        cfg.kind,
        GeneratorKind::RandomDecimal | GeneratorKind::CurrencyAmount
    ) {
        let min_v = cfg
            .min_decimal
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("column '{}': invalid min decimal", col.name))?;
        let max_v = cfg
            .max_decimal
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("column '{}': invalid max decimal", col.name))?;
        if min_v > max_v {
            return Err(format!("column '{}': min exceeds max", col.name));
        }
    }
    if cfg.kind == GeneratorKind::Date {
        let s = parse_date(&cfg.start_date).map_err(|e| format!("column '{}': {e}", col.name))?;
        let e = parse_date(&cfg.end_date).map_err(|e| format!("column '{}': {e}", col.name))?;
        if s > e {
            return Err(format!("column '{}': start date after end date", col.name));
        }
    }
    if cfg.kind == GeneratorKind::Time {
        let s = parse_time(&cfg.start_time).map_err(|e| format!("column '{}': {e}", col.name))?;
        let e = parse_time(&cfg.end_time).map_err(|e| format!("column '{}': {e}", col.name))?;
        if s > e {
            return Err(format!("column '{}': start time after end time", col.name));
        }
    }
    if cfg.kind == GeneratorKind::DateTime {
        let s = parse_datetime(&cfg.start_datetime)
            .map_err(|e| format!("column '{}': {e}", col.name))?;
        let e =
            parse_datetime(&cfg.end_datetime).map_err(|e| format!("column '{}': {e}", col.name))?;
        if s > e {
            return Err(format!(
                "column '{}': start datetime after end datetime",
                col.name
            ));
        }
    }
    if cfg.kind == GeneratorKind::ForeignKeyLookup
        && (cfg.fk_table.trim().is_empty() || cfg.fk_column.trim().is_empty())
    {
        return Err(format!(
            "column '{}': foreign key target table/column is empty",
            col.name
        ));
    }

    if unique && row_count > 1 {
        let domain_cap: Option<u64> = match cfg.kind {
            GeneratorKind::Constant | GeneratorKind::NullValue => Some(1),
            GeneratorKind::Boolean => Some(2),
            GeneratorKind::CustomList | GeneratorKind::Gender => {
                let unique_items: HashSet<&str> = cfg
                    .custom_items
                    .iter()
                    .map(String::as_str)
                    .filter(|s| !s.is_empty())
                    .collect();
                Some(unique_items.len() as u64)
            }
            GeneratorKind::EnumSet => {
                let n = cfg.custom_items.len();
                if cfg.enum_is_set {
                    if n >= 20 {
                        None
                    } else {
                        Some((1u64 << n).saturating_sub(1))
                    }
                } else {
                    Some(n as u64)
                }
            }
            GeneratorKind::RandomInteger => {
                let (lo, hi) = sql_integer_bounds(&col.type_name);
                let min_v = cfg.min_int.min(cfg.max_int).clamp(lo, hi);
                let max_v = cfg.min_int.max(cfg.max_int).clamp(lo, hi);
                Some((max_v as i128 - min_v as i128 + 1).max(0) as u64)
            }
            GeneratorKind::Age => {
                let lo = cfg.min_int.clamp(0, 120);
                let hi = cfg.max_int.clamp(lo, 120);
                Some((hi - lo + 1) as u64)
            }
            GeneratorKind::Year => {
                let lo = cfg.min_int.clamp(1901, 2155);
                let hi = cfg.max_int.clamp(lo, 2155);
                Some((hi - lo + 1) as u64)
            }
            _ => None,
        };
        if let Some(cap) = domain_cap
            && cap < row_count
        {
            return Err(format!(
                "column '{}': unique constraint requires {row_count} distinct values, but generator domain only provides {cap}",
                col.name
            ));
        }
    }
    Ok(())
}

/// Stateful per-column generator supporting compiled regex AST caching and uniqueness tracking.
pub struct CompiledColumnGenerator {
    pub meta: ColumnMeta,
    pub config: ColumnGeneratorConfig,
    pub null_percent: u8,
    pub unique: bool,
    regex_ast: Option<RegexAst>,
    seen: Option<HashSet<String>>,
}

impl CompiledColumnGenerator {
    pub fn compile(
        meta: ColumnMeta,
        config: ColumnGeneratorConfig,
        null_percent: u8,
        unique: bool,
        row_count: u64,
    ) -> Result<Self, String> {
        validate_column_config(&meta, &config, unique, row_count)?;
        let regex_ast = if config.kind == GeneratorKind::Regex {
            Some(validate_regex_pattern(&config.regex_pattern)?)
        } else {
            None
        };
        let effective_null = if meta.allows_null_percent() {
            null_percent.min(100)
        } else {
            0
        };
        Ok(Self {
            meta,
            config,
            null_percent: effective_null,
            unique,
            regex_ast,
            seen: unique.then(HashSet::new),
        })
    }

    pub fn reset_unique(&mut self) {
        if let Some(seen) = &mut self.seen {
            seen.clear();
        }
    }

    pub fn next_value(
        &mut self,
        row_index: u64,
        rng: &mut ChaCha8Rng,
        fk_pools: &FkPoolMap,
    ) -> Result<ExportValue, String> {
        if self.null_percent > 0 && self.null_percent < 100 {
            if rng.random_range(0u8..100u8) < self.null_percent {
                return Ok(ExportValue::Null);
            }
        } else if self.null_percent == 100 {
            return Ok(ExportValue::Null);
        }

        let max_attempts = if self.unique { 128 } else { 1 };
        for attempt in 0..max_attempts {
            let val = generate_single_value(
                &self.config,
                &self.meta,
                self.regex_ast.as_ref(),
                row_index.wrapping_add(attempt as u64),
                rng,
                fk_pools,
            )?;
            let clamped = clamp_value_for_column(val, &self.meta);
            let Some(seen) = &mut self.seen else {
                return Ok(clamped);
            };
            if matches!(clamped, ExportValue::Null) {
                return Ok(clamped);
            }
            let key = export_value_key(&clamped);
            if seen.insert(key) {
                return Ok(clamped);
            }
        }
        Err(format!(
            "column '{}': exhausted retries generating a unique value",
            self.meta.name
        ))
    }
}

fn export_value_key(v: &ExportValue) -> String {
    match v {
        ExportValue::Null => "N".into(),
        ExportValue::Int(i) => format!("I:{i}"),
        ExportValue::Numeric(n) => format!("D:{n}"),
        ExportValue::Bool(b) => format!("B:{b}"),
        ExportValue::Text(t) => format!("T:{t}"),
        ExportValue::Bytes(b) => format!("X:{}", hex::encode(b)),
    }
}

fn clamp_value_for_column(val: ExportValue, meta: &ColumnMeta) -> ExportValue {
    let Some(max_len) = meta.max_length else {
        return val;
    };
    if max_len == 0 {
        return val;
    }
    match val {
        ExportValue::Text(s) if sql_type::type_kind(&meta.type_name) == TypeKind::Text => {
            if s.chars().count() > max_len {
                ExportValue::Text(s.chars().take(max_len).collect())
            } else {
                ExportValue::Text(s)
            }
        }
        ExportValue::Bytes(mut b) if sql_type::type_kind(&meta.type_name) == TypeKind::Binary => {
            if b.len() > max_len {
                b.truncate(max_len);
            }
            ExportValue::Bytes(b)
        }
        other => other,
    }
}

fn generate_single_value(
    cfg: &ColumnGeneratorConfig,
    meta: &ColumnMeta,
    regex_ast: Option<&RegexAst>,
    row_index: u64,
    rng: &mut ChaCha8Rng,
    fk_pools: &FkPoolMap,
) -> Result<ExportValue, String> {
    match cfg.kind {
        GeneratorKind::AutoIncrement => {
            let v = cfg
                .start
                .saturating_add((row_index as i64).saturating_mul(cfg.step));
            Ok(ExportValue::Int(v))
        }
        GeneratorKind::RandomInteger => {
            let (type_lo, type_hi) = sql_integer_bounds(&meta.type_name);
            let lo = cfg.min_int.min(cfg.max_int).clamp(type_lo, type_hi);
            let hi = cfg.min_int.max(cfg.max_int).clamp(type_lo, type_hi);
            let v = if lo >= hi {
                lo
            } else {
                rng.random_range(lo..=hi)
            };
            Ok(ExportValue::Int(v))
        }
        GeneratorKind::RandomDecimal | GeneratorKind::CurrencyAmount => {
            let lo = cfg.min_decimal.trim().parse::<f64>().unwrap_or(0.0);
            let hi = cfg.max_decimal.trim().parse::<f64>().unwrap_or(10_000.0);
            let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            let val = if (hi - lo).abs() < f64::EPSILON {
                lo
            } else {
                rng.random_range(lo..=hi)
            };
            let scale = usize::from(cfg.scale.min(10));
            Ok(ExportValue::Numeric(format!("{val:.scale$}")))
        }
        GeneratorKind::Boolean => {
            let w = cfg.true_weight.min(100) as f64 / 100.0;
            Ok(ExportValue::Bool(rng.random_bool(w)))
        }
        GeneratorKind::Constant => {
            let raw = &cfg.constant_value;
            if sql_type::type_kind(&meta.type_name) == TypeKind::Number {
                if let Ok(i) = raw.trim().parse::<i64>() {
                    return Ok(ExportValue::Int(i));
                }
                if is_plain_sql_number(raw) {
                    return Ok(ExportValue::Numeric(raw.trim().to_string()));
                }
            }
            Ok(ExportValue::Text(raw.clone()))
        }
        GeneratorKind::NullValue => Ok(ExportValue::Null),
        GeneratorKind::BitFlags => {
            let w = cfg.bit_width.clamp(1, 63);
            let max_mask = (1u64 << w) - 1;
            let bits = rng.random_range(0..=max_mask);
            if cfg.bit_as_integer {
                Ok(ExportValue::Int(bits as i64))
            } else {
                let width = usize::from(w);
                Ok(ExportValue::Text(format!("{bits:0width$b}")))
            }
        }
        GeneratorKind::Uuid => {
            let mut bytes = [0u8; 16];
            rng.fill_bytes(&mut bytes);
            match cfg.uuid_variant {
                UuidVariant::V4 => {
                    bytes[6] = (bytes[6] & 0x0f) | 0x40;
                    bytes[8] = (bytes[8] & 0x3f) | 0x80;
                }
                UuidVariant::V7 => {
                    let ts_ms = 1_700_000_000_000u64.wrapping_add(row_index);
                    bytes[0..6].copy_from_slice(&ts_ms.to_be_bytes()[2..8]);
                    bytes[6] = (bytes[6] & 0x0f) | 0x70;
                    bytes[8] = (bytes[8] & 0x3f) | 0x80;
                }
            }
            let u = uuid::Uuid::from_bytes(bytes);
            let mut s = if cfg.uuid_hyphens {
                u.hyphenated().to_string()
            } else {
                u.simple().to_string()
            };
            if cfg.uppercase {
                s = s.to_ascii_uppercase();
            }
            Ok(ExportValue::Text(s))
        }
        GeneratorKind::RandomString => {
            let min_l = cfg.min_len.min(cfg.max_len);
            let max_l = cfg.max_len.max(min_l).min(4096);
            let len = if min_l == max_l {
                min_l
            } else {
                rng.random_range(min_l..=max_l)
            };
            let s = gen_random_string(len, cfg.charset, rng);
            Ok(ExportValue::Text(s))
        }
        GeneratorKind::Regex => {
            let ast = regex_ast.ok_or_else(|| "regex AST missing".to_string())?;
            Ok(ExportValue::Text(generate_from_ast(ast, rng)))
        }
        GeneratorKind::LoremWords => {
            let min_w = cfg.min_len.max(1).min(cfg.max_len.max(1));
            let max_w = cfg.max_len.max(min_w).min(128);
            let count = if min_w == max_w {
                min_w
            } else {
                rng.random_range(min_w..=max_w)
            };
            let out: Vec<String> = match cfg.locale {
                GeneratorLocale::ZhCn => {
                    let pool = &corpus::zh().lorem_words;
                    (0..count)
                        .map(|_| pool[rng.random_range(0..pool.len())].clone())
                        .collect()
                }
                GeneratorLocale::En => (0..count)
                    .map(|_| {
                        corpus::EN_LOREM_WORDS[rng.random_range(0..corpus::EN_LOREM_WORDS.len())]
                            .to_string()
                    })
                    .collect(),
            };
            let sep = if cfg.locale == GeneratorLocale::ZhCn {
                ""
            } else {
                " "
            };
            Ok(ExportValue::Text(out.join(sep)))
        }
        GeneratorKind::CustomList | GeneratorKind::Gender => {
            let items: Vec<&str> = cfg
                .custom_items
                .iter()
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            if items.is_empty() {
                if cfg.kind == GeneratorKind::Gender {
                    let zh_genders = &corpus::zh().genders;
                    let len = if cfg.locale == GeneratorLocale::ZhCn {
                        zh_genders.len()
                    } else {
                        2
                    };
                    let idx = if cfg.sequential {
                        (row_index as usize) % len
                    } else {
                        rng.random_range(0..len)
                    };
                    let val = if cfg.locale == GeneratorLocale::ZhCn {
                        zh_genders[idx].clone()
                    } else {
                        ["M", "F"][idx].to_string()
                    };
                    return Ok(ExportValue::Text(val));
                }
                return Err("custom list has no items".into());
            }
            let idx = if cfg.sequential {
                (row_index as usize) % items.len()
            } else {
                rng.random_range(0..items.len())
            };
            Ok(ExportValue::Text(items[idx].to_string()))
        }
        GeneratorKind::EnumSet => {
            let items = &cfg.custom_items;
            if items.is_empty() {
                return Err(format!(
                    "column '{}': enum/set has no candidate values",
                    meta.name
                ));
            }
            if !cfg.enum_is_set {
                let idx = rng.random_range(0..items.len());
                Ok(ExportValue::Text(items[idx].clone()))
            } else {
                let count = rng.random_range(1..=items.len().min(3));
                let mut picked = Vec::with_capacity(count);
                for _ in 0..count * 2 {
                    let cand = &items[rng.random_range(0..items.len())];
                    if !picked.contains(cand) {
                        picked.push(cand.clone());
                        if picked.len() == count {
                            break;
                        }
                    }
                }
                Ok(ExportValue::Text(picked.join(",")))
            }
        }
        GeneratorKind::JsonDocument => {
            let depth = cfg.json_max_depth.clamp(1, 4);
            let max_keys = cfg.max_len.clamp(1, 8);
            let val = gen_json_value(depth, max_keys, cfg.json_as_array, rng);
            let s = serde_json::to_string(&val).map_err(|e| e.to_string())?;
            Ok(ExportValue::Text(s))
        }
        GeneratorKind::RandomBytes => {
            let min_b = cfg.min_len.min(cfg.max_len);
            let max_b = cfg.max_len.max(min_b).min(4096);
            let len = if min_b == max_b {
                min_b
            } else {
                rng.random_range(min_b..=max_b)
            };
            let mut bytes = vec![0u8; len];
            rng.fill_bytes(&mut bytes);
            Ok(ExportValue::Bytes(bytes))
        }
        GeneratorKind::FullName => Ok(ExportValue::Text(gen_full_name(cfg.locale, rng))),
        GeneratorKind::FirstName => Ok(ExportValue::Text(gen_first_name(cfg.locale, rng))),
        GeneratorKind::LastName => Ok(ExportValue::Text(gen_last_name(cfg.locale, rng))),
        GeneratorKind::Username => {
            let f = corpus::EN_FIRST_NAMES[rng.random_range(0..corpus::EN_FIRST_NAMES.len())]
                .to_ascii_lowercase();
            let num: u16 = rng.random_range(10..9999);
            Ok(ExportValue::Text(format!("{f}_{num}")))
        }
        GeneratorKind::Email => {
            let f = corpus::EN_FIRST_NAMES[rng.random_range(0..corpus::EN_FIRST_NAMES.len())]
                .to_ascii_lowercase();
            let l = corpus::EN_LAST_NAMES[rng.random_range(0..corpus::EN_LAST_NAMES.len())]
                .to_ascii_lowercase();
            let num: u16 = rng.random_range(1..9999);
            let domain = if cfg.domain.trim().is_empty() {
                corpus::DOMAINS[rng.random_range(0..corpus::DOMAINS.len())]
            } else {
                cfg.domain.trim()
            };
            Ok(ExportValue::Text(format!("{f}.{l}{num}@{domain}")))
        }
        GeneratorKind::Phone => {
            if !cfg.phone_pattern.trim().is_empty() {
                let mut out = String::with_capacity(cfg.phone_pattern.len());
                for ch in cfg.phone_pattern.chars() {
                    if ch == '#' {
                        out.push(char::from(b'0' + rng.random_range(0..10u8)));
                    } else {
                        out.push(ch);
                    }
                }
                return Ok(ExportValue::Text(out));
            }
            let s = match cfg.locale {
                GeneratorLocale::ZhCn => {
                    let prefixes = ["138", "139", "150", "186", "188"];
                    let p = prefixes[rng.random_range(0..prefixes.len())];
                    let tail: u32 = rng.random_range(1000_0000..9999_9999);
                    format!("{p}{tail}")
                }
                GeneratorLocale::En => {
                    let area: u16 = rng.random_range(200..999);
                    let mid: u16 = rng.random_range(200..999);
                    let end: u16 = rng.random_range(1000..9999);
                    format!("+1-{area}-{mid}-{end}")
                }
            };
            Ok(ExportValue::Text(s))
        }
        GeneratorKind::Age => {
            let lo = cfg.min_int.clamp(0, 120);
            let hi = cfg.max_int.clamp(lo, 120);
            Ok(ExportValue::Int(rng.random_range(lo..=hi)))
        }
        GeneratorKind::CompanyName => {
            let val = match cfg.locale {
                GeneratorLocale::ZhCn => {
                    let pool = &corpus::zh().companies;
                    pool[rng.random_range(0..pool.len())].clone()
                }
                GeneratorLocale::En => corpus::EN_COMPANIES
                    [rng.random_range(0..corpus::EN_COMPANIES.len())]
                .to_string(),
            };
            Ok(ExportValue::Text(val))
        }
        GeneratorKind::JobTitle => {
            let val = match cfg.locale {
                GeneratorLocale::ZhCn => {
                    let pool = &corpus::zh().job_titles;
                    pool[rng.random_range(0..pool.len())].clone()
                }
                GeneratorLocale::En => corpus::EN_JOB_TITLES
                    [rng.random_range(0..corpus::EN_JOB_TITLES.len())]
                .to_string(),
            };
            Ok(ExportValue::Text(val))
        }
        GeneratorKind::Country => {
            let (name, iso) = corpus::COUNTRIES[rng.random_range(0..corpus::COUNTRIES.len())];
            Ok(ExportValue::Text(
                if cfg.iso_code { iso } else { name }.to_string(),
            ))
        }
        GeneratorKind::ProvinceState => {
            let val = match cfg.locale {
                GeneratorLocale::ZhCn => {
                    let pool = &corpus::zh().provinces;
                    pool[rng.random_range(0..pool.len())].clone()
                }
                GeneratorLocale::En => corpus::EN_PROVINCES
                    [rng.random_range(0..corpus::EN_PROVINCES.len())]
                .to_string(),
            };
            Ok(ExportValue::Text(val))
        }
        GeneratorKind::City => {
            let val = match cfg.locale {
                GeneratorLocale::ZhCn => {
                    let pool = &corpus::zh().cities;
                    pool[rng.random_range(0..pool.len())].clone()
                }
                GeneratorLocale::En => {
                    corpus::EN_CITIES[rng.random_range(0..corpus::EN_CITIES.len())].to_string()
                }
            };
            Ok(ExportValue::Text(val))
        }
        GeneratorKind::StreetAddress => {
            let num: u16 = rng.random_range(1..999);
            let s = match cfg.locale {
                GeneratorLocale::ZhCn => {
                    let zh = corpus::zh();
                    let st = &zh.streets[rng.random_range(0..zh.streets.len())];
                    format!("{st}{num}{}", zh.street_suffix)
                }
                GeneratorLocale::En => {
                    let st = corpus::EN_STREETS[rng.random_range(0..corpus::EN_STREETS.len())];
                    format!("{num} {st}")
                }
            };
            Ok(ExportValue::Text(s))
        }
        GeneratorKind::PostalCode => {
            let s = match cfg.locale {
                GeneratorLocale::ZhCn => format!("{:06}", rng.random_range(100000u32..999999u32)),
                GeneratorLocale::En => format!("{:05}", rng.random_range(10000u32..99999u32)),
            };
            Ok(ExportValue::Text(s))
        }
        GeneratorKind::Ipv4 => {
            let mut a: u8 = rng.random_range(1..=223);
            if cfg.exclude_reserved_ip && matches!(a, 10 | 127 | 169 | 172 | 192) {
                a = 203;
            }
            let b: u8 = rng.random_range(0..=255);
            let c: u8 = rng.random_range(0..=255);
            let d: u8 = rng.random_range(1..=254);
            Ok(ExportValue::Text(format!("{a}.{b}.{c}.{d}")))
        }
        GeneratorKind::Ipv6 => {
            let mut parts = [0u16; 8];
            for p in &mut parts {
                *p = rng.random();
            }
            parts[0] = 0x2001;
            parts[1] = 0x0db8;
            Ok(ExportValue::Text(format!(
                "{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}:{:04x}",
                parts[0], parts[1], parts[2], parts[3], parts[4], parts[5], parts[6], parts[7]
            )))
        }
        GeneratorKind::MacAddress => {
            let mut b = [0u8; 6];
            rng.fill_bytes(&mut b);
            b[0] = (b[0] & 0xfe) | 0x02;
            let s = if cfg.uppercase {
                format!(
                    "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
                    b[0], b[1], b[2], b[3], b[4], b[5]
                )
            } else {
                format!(
                    "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                    b[0], b[1], b[2], b[3], b[4], b[5]
                )
            };
            Ok(ExportValue::Text(s))
        }
        GeneratorKind::Url => {
            let dom = corpus::DOMAINS[rng.random_range(0..corpus::DOMAINS.len())];
            let slug = gen_random_string(8, StringCharset::Alphanumeric, rng).to_ascii_lowercase();
            Ok(ExportValue::Text(format!("https://{dom}/items/{slug}")))
        }
        GeneratorKind::DomainName => {
            let sub = gen_random_string(6, StringCharset::Alphabetic, rng).to_ascii_lowercase();
            let dom = corpus::DOMAINS[rng.random_range(0..corpus::DOMAINS.len())];
            Ok(ExportValue::Text(format!("{sub}.{dom}")))
        }
        GeneratorKind::CreditCardLuhn => {
            let card = gen_luhn_card(&cfg.card_prefix, 16, rng);
            Ok(ExportValue::Text(card))
        }
        GeneratorKind::Date => {
            let s = parse_date(&cfg.start_date)?;
            let e = parse_date(&cfg.end_date)?;
            let days = s.until(e).map(|sp| sp.get_days()).unwrap_or(0).max(0);
            let offset = if days == 0 {
                0
            } else {
                rng.random_range(0..=days)
            };
            let picked = s + offset.days();
            Ok(ExportValue::Text(format!(
                "{:04}-{:02}-{:02}",
                picked.year(),
                picked.month(),
                picked.day()
            )))
        }
        GeneratorKind::Time => {
            let s = parse_time(&cfg.start_time)?;
            let e = parse_time(&cfg.end_time)?;
            let s_sec = time_to_secs(s);
            let e_sec = time_to_secs(e).max(s_sec);
            let picked_sec = if s_sec == e_sec {
                s_sec
            } else {
                rng.random_range(s_sec..=e_sec)
            };
            let h = picked_sec / 3600;
            let m = (picked_sec % 3600) / 60;
            let sec = picked_sec % 60;
            Ok(ExportValue::Text(format!("{h:02}:{m:02}:{sec:02}")))
        }
        GeneratorKind::DateTime => {
            let s = parse_datetime(&cfg.start_datetime)?;
            let e = parse_datetime(&cfg.end_datetime)?;
            let span_secs = s.duration_until(e).as_secs().max(0);
            let offset = if span_secs == 0 {
                0
            } else {
                rng.random_range(0..=span_secs)
            };
            let picked = s + SignedDuration::from_secs(offset);
            Ok(ExportValue::Text(format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                picked.year(),
                picked.month(),
                picked.day(),
                picked.hour(),
                picked.minute(),
                picked.second()
            )))
        }
        GeneratorKind::Year => {
            let lo = cfg.min_int.clamp(1901, 2155);
            let hi = cfg.max_int.clamp(lo, 2155);
            Ok(ExportValue::Int(rng.random_range(lo..=hi)))
        }
        GeneratorKind::ForeignKeyLookup => {
            let key = fk_pool_key(&cfg.fk_schema, &cfg.fk_table, &cfg.fk_column);
            let pool = fk_pools.get(&key).filter(|p| !p.is_empty());
            match pool {
                Some(values) => Ok(values[rng.random_range(0..values.len())].clone()),
                None => {
                    if meta.nullable && !meta.primary_key {
                        Ok(ExportValue::Null)
                    } else {
                        Err(format!(
                            "column '{}': referenced parent {}.{} has no available key values",
                            meta.name, cfg.fk_table, cfg.fk_column
                        ))
                    }
                }
            }
        }
        GeneratorKind::ColorHex => {
            let r: u8 = rng.random();
            let g: u8 = rng.random();
            let b: u8 = rng.random();
            let s = if cfg.uppercase {
                format!("#{r:02X}{g:02X}{b:02X}")
            } else {
                format!("#{r:02x}{g:02x}{b:02x}")
            };
            Ok(ExportValue::Text(s))
        }
    }
}

/// Generates a Luhn-valid numeric card string starting with `prefix` (default `400000`).
pub fn gen_luhn_card(prefix: &str, total_len: usize, rng: &mut ChaCha8Rng) -> String {
    let clean_prefix: String = prefix
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(total_len.saturating_sub(1))
        .collect();
    let base_prefix = if clean_prefix.is_empty() {
        "400000".to_string()
    } else {
        clean_prefix
    };
    let len = total_len.max(base_prefix.len() + 1);
    let mut digits: Vec<u8> = base_prefix.bytes().map(|b| b - b'0').collect();
    while digits.len() < len - 1 {
        digits.push(rng.random_range(0..10));
    }
    let check = luhn_check_digit(&digits);
    digits.push(check);
    digits.into_iter().map(|d| char::from(b'0' + d)).collect()
}

pub fn luhn_check_digit(payload_digits: &[u8]) -> u8 {
    let mut sum = 0u32;
    for (idx_from_right, &d) in payload_digits.iter().rev().enumerate() {
        let mut v = u32::from(d);
        if idx_from_right % 2 == 0 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    ((10 - (sum % 10)) % 10) as u8
}

pub fn is_valid_luhn(digits_str: &str) -> bool {
    if digits_str.len() < 2 || !digits_str.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut sum = 0u32;
    for (idx_from_right, b) in digits_str.bytes().rev().enumerate() {
        let mut v = u32::from(b - b'0');
        if idx_from_right % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum.is_multiple_of(10)
}

fn gen_random_string(len: usize, charset: StringCharset, rng: &mut ChaCha8Rng) -> String {
    let mut out = String::with_capacity(len);
    match charset {
        StringCharset::Alphanumeric => {
            const POOL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
            for _ in 0..len {
                out.push(POOL[rng.random_range(0..POOL.len())] as char);
            }
        }
        StringCharset::Alphabetic => {
            const POOL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
            for _ in 0..len {
                out.push(POOL[rng.random_range(0..POOL.len())] as char);
            }
        }
        StringCharset::Numeric => {
            for _ in 0..len {
                out.push(char::from(b'0' + rng.random_range(0..10u8)));
            }
        }
        StringCharset::PrintableAscii => {
            for _ in 0..len {
                out.push(char::from(rng.random_range(0x21u8..=0x7eu8)));
            }
        }
        StringCharset::Cjk => {
            let pool = corpus::zh_cjk_chars();
            for _ in 0..len {
                out.push(pool[rng.random_range(0..pool.len())]);
            }
        }
    }
    out
}

fn gen_first_name(locale: GeneratorLocale, rng: &mut ChaCha8Rng) -> String {
    match locale {
        GeneratorLocale::ZhCn => {
            let pool = &corpus::zh().given_names;
            pool[rng.random_range(0..pool.len())].clone()
        }
        GeneratorLocale::En => {
            corpus::EN_FIRST_NAMES[rng.random_range(0..corpus::EN_FIRST_NAMES.len())].to_string()
        }
    }
}

fn gen_last_name(locale: GeneratorLocale, rng: &mut ChaCha8Rng) -> String {
    match locale {
        GeneratorLocale::ZhCn => {
            let pool = &corpus::zh().surnames;
            pool[rng.random_range(0..pool.len())].clone()
        }
        GeneratorLocale::En => {
            corpus::EN_LAST_NAMES[rng.random_range(0..corpus::EN_LAST_NAMES.len())].to_string()
        }
    }
}

fn gen_full_name(locale: GeneratorLocale, rng: &mut ChaCha8Rng) -> String {
    match locale {
        GeneratorLocale::ZhCn => {
            let zh = corpus::zh();
            let s = &zh.surnames[rng.random_range(0..zh.surnames.len())];
            let g = &zh.given_names[rng.random_range(0..zh.given_names.len())];
            format!("{s}{g}")
        }
        GeneratorLocale::En => {
            let f = corpus::EN_FIRST_NAMES[rng.random_range(0..corpus::EN_FIRST_NAMES.len())];
            let l = corpus::EN_LAST_NAMES[rng.random_range(0..corpus::EN_LAST_NAMES.len())];
            format!("{f} {l}")
        }
    }
}

fn gen_json_value(
    depth: u8,
    max_keys: usize,
    as_array: bool,
    rng: &mut ChaCha8Rng,
) -> serde_json::Value {
    if depth <= 1 {
        return match rng.random_range(0..4) {
            0 => serde_json::Value::String(gen_random_string(6, StringCharset::Alphanumeric, rng)),
            1 => serde_json::Value::from(rng.random_range(0..1000i64)),
            2 => serde_json::Value::Bool(rng.random_bool(0.5)),
            _ => serde_json::Value::Null,
        };
    }
    if as_array {
        let len = rng.random_range(1..=max_keys.min(5));
        let items = (0..len)
            .map(|_| gen_json_value(depth - 1, max_keys, false, rng))
            .collect();
        return serde_json::Value::Array(items);
    }
    let key_count = rng.random_range(1..=max_keys.min(corpus::JSON_KEYS.len()));
    let mut map = serde_json::Map::new();
    for i in 0..key_count {
        let k = corpus::JSON_KEYS
            [(i + rng.random_range(0..corpus::JSON_KEYS.len())) % corpus::JSON_KEYS.len()];
        let val = if depth > 2 && rng.random_bool(0.25) {
            gen_json_value(depth - 1, max_keys, false, rng)
        } else {
            gen_json_value(1, max_keys, false, rng)
        };
        map.insert(k.to_string(), val);
    }
    serde_json::Value::Object(map)
}

fn parse_date(s: &str) -> Result<Date, String> {
    s.trim()
        .parse::<Date>()
        .map_err(|_| format!("invalid date '{s}' (expected YYYY-MM-DD)"))
}

fn parse_time(s: &str) -> Result<Time, String> {
    s.trim()
        .parse::<Time>()
        .map_err(|_| format!("invalid time '{s}' (expected HH:MM:SS)"))
}

fn parse_datetime(s: &str) -> Result<DateTime, String> {
    let trimmed = s.trim();
    let normalized = trimmed.replace(' ', "T");
    normalized
        .parse::<DateTime>()
        .map_err(|_| format!("invalid datetime '{s}' (expected YYYY-MM-DD HH:MM:SS)"))
}

fn time_to_secs(t: Time) -> i64 {
    i64::from(t.hour()) * 3600 + i64::from(t.minute()) * 60 + i64::from(t.second())
}
