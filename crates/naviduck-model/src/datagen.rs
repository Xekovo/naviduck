//! Pure data models and configuration schemas for Data Generation (`F-TOOL-006`, `F-DATA-015`,
//! `91-data-generation.md`). Zero GPUI dependencies.

use serde::{Deserialize, Serialize};

/// Category grouping for the 43 built-in column generators (`91-data-generation.md` §3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratorCategory {
    BasicNumeric,
    TextIdentity,
    PersonalContact,
    Geography,
    NetworkFinance,
    DateTime,
    RelationMisc,
}

impl GeneratorCategory {
    pub const ALL: &[Self] = &[
        Self::BasicNumeric,
        Self::TextIdentity,
        Self::PersonalContact,
        Self::Geography,
        Self::NetworkFinance,
        Self::DateTime,
        Self::RelationMisc,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::BasicNumeric => "basic_numeric",
            Self::TextIdentity => "text_identity",
            Self::PersonalContact => "personal_contact",
            Self::Geography => "geography",
            Self::NetworkFinance => "network_finance",
            Self::DateTime => "date_time",
            Self::RelationMisc => "relation_misc",
        }
    }
}

/// Built-in column data generators (`91-data-generation.md` §3.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratorKind {
    // Basic & Numeric (7)
    AutoIncrement,
    RandomInteger,
    RandomDecimal,
    Boolean,
    Constant,
    NullValue,
    BitFlags,
    // Text & Identity (8)
    Uuid,
    #[default]
    RandomString,
    Regex,
    LoremWords,
    CustomList,
    EnumSet,
    JsonDocument,
    RandomBytes,
    // Personal & Contact (10)
    FullName,
    FirstName,
    LastName,
    Username,
    Email,
    Phone,
    Gender,
    Age,
    CompanyName,
    JobTitle,
    // Geography (5)
    Country,
    ProvinceState,
    City,
    StreetAddress,
    PostalCode,
    // Network & Finance (7)
    Ipv4,
    Ipv6,
    MacAddress,
    Url,
    DomainName,
    CurrencyAmount,
    CreditCardLuhn,
    // Date & Time (4)
    Date,
    Time,
    DateTime,
    Year,
    // Relation & Misc (2)
    ForeignKeyLookup,
    ColorHex,
}

impl GeneratorKind {
    pub const ALL: &[Self] = &[
        Self::AutoIncrement,
        Self::RandomInteger,
        Self::RandomDecimal,
        Self::Boolean,
        Self::Constant,
        Self::NullValue,
        Self::BitFlags,
        Self::Uuid,
        Self::RandomString,
        Self::Regex,
        Self::LoremWords,
        Self::CustomList,
        Self::EnumSet,
        Self::JsonDocument,
        Self::RandomBytes,
        Self::FullName,
        Self::FirstName,
        Self::LastName,
        Self::Username,
        Self::Email,
        Self::Phone,
        Self::Gender,
        Self::Age,
        Self::CompanyName,
        Self::JobTitle,
        Self::Country,
        Self::ProvinceState,
        Self::City,
        Self::StreetAddress,
        Self::PostalCode,
        Self::Ipv4,
        Self::Ipv6,
        Self::MacAddress,
        Self::Url,
        Self::DomainName,
        Self::CurrencyAmount,
        Self::CreditCardLuhn,
        Self::Date,
        Self::Time,
        Self::DateTime,
        Self::Year,
        Self::ForeignKeyLookup,
        Self::ColorHex,
    ];

    pub const fn category(self) -> GeneratorCategory {
        match self {
            Self::AutoIncrement
            | Self::RandomInteger
            | Self::RandomDecimal
            | Self::Boolean
            | Self::Constant
            | Self::NullValue
            | Self::BitFlags => GeneratorCategory::BasicNumeric,
            Self::Uuid
            | Self::RandomString
            | Self::Regex
            | Self::LoremWords
            | Self::CustomList
            | Self::EnumSet
            | Self::JsonDocument
            | Self::RandomBytes => GeneratorCategory::TextIdentity,
            Self::FullName
            | Self::FirstName
            | Self::LastName
            | Self::Username
            | Self::Email
            | Self::Phone
            | Self::Gender
            | Self::Age
            | Self::CompanyName
            | Self::JobTitle => GeneratorCategory::PersonalContact,
            Self::Country
            | Self::ProvinceState
            | Self::City
            | Self::StreetAddress
            | Self::PostalCode => GeneratorCategory::Geography,
            Self::Ipv4
            | Self::Ipv6
            | Self::MacAddress
            | Self::Url
            | Self::DomainName
            | Self::CurrencyAmount
            | Self::CreditCardLuhn => GeneratorCategory::NetworkFinance,
            Self::Date | Self::Time | Self::DateTime | Self::Year => GeneratorCategory::DateTime,
            Self::ForeignKeyLookup | Self::ColorHex => GeneratorCategory::RelationMisc,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::AutoIncrement => "auto_increment",
            Self::RandomInteger => "random_integer",
            Self::RandomDecimal => "random_decimal",
            Self::Boolean => "boolean",
            Self::Constant => "constant",
            Self::NullValue => "null_value",
            Self::BitFlags => "bit_flags",
            Self::Uuid => "uuid",
            Self::RandomString => "random_string",
            Self::Regex => "regex",
            Self::LoremWords => "lorem_words",
            Self::CustomList => "custom_list",
            Self::EnumSet => "enum_set",
            Self::JsonDocument => "json_document",
            Self::RandomBytes => "random_bytes",
            Self::FullName => "full_name",
            Self::FirstName => "first_name",
            Self::LastName => "last_name",
            Self::Username => "username",
            Self::Email => "email",
            Self::Phone => "phone",
            Self::Gender => "gender",
            Self::Age => "age",
            Self::CompanyName => "company_name",
            Self::JobTitle => "job_title",
            Self::Country => "country",
            Self::ProvinceState => "province_state",
            Self::City => "city",
            Self::StreetAddress => "street_address",
            Self::PostalCode => "postal_code",
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
            Self::MacAddress => "mac_address",
            Self::Url => "url",
            Self::DomainName => "domain_name",
            Self::CurrencyAmount => "currency_amount",
            Self::CreditCardLuhn => "credit_card_luhn",
            Self::Date => "date",
            Self::Time => "time",
            Self::DateTime => "date_time",
            Self::Year => "year",
            Self::ForeignKeyLookup => "foreign_key_lookup",
            Self::ColorHex => "color_hex",
        }
    }
}

/// Locale corpus selector for personal, company, and geographic generators.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratorLocale {
    #[default]
    En,
    ZhCn,
}

/// Character set for [`GeneratorKind::RandomString`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StringCharset {
    #[default]
    Alphanumeric,
    Alphabetic,
    Numeric,
    PrintableAscii,
    Cjk,
}

/// UUID variant for [`GeneratorKind::Uuid`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UuidVariant {
    #[default]
    V4,
    V7,
}

/// Complete generator configuration for a single column (`91-data-generation.md` §2.2, §3.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnGeneratorConfig {
    pub kind: GeneratorKind,
    // AutoIncrement
    pub start: i64,
    pub step: i64,
    // Numeric / Decimal / Currency / Age / Year
    pub min_int: i64,
    pub max_int: i64,
    pub min_decimal: String,
    pub max_decimal: String,
    pub scale: u8,
    // Boolean
    pub true_weight: u8,
    // Constant
    pub constant_value: String,
    // BitFlags
    pub bit_width: u8,
    pub bit_as_integer: bool,
    // Uuid
    pub uuid_variant: UuidVariant,
    pub uppercase: bool,
    pub uuid_hyphens: bool,
    // String / Bytes / Lorem / Json
    pub min_len: usize,
    pub max_len: usize,
    pub charset: StringCharset,
    // Regex
    pub regex_pattern: String,
    // CustomList / EnumSet / Gender
    pub custom_items: Vec<String>,
    pub sequential: bool,
    pub enum_is_set: bool,
    // JsonDocument
    pub json_max_depth: u8,
    pub json_as_array: bool,
    // Locale-sensitive generators
    pub locale: GeneratorLocale,
    // Email / Phone / CreditCard / Country / Ipv4
    pub domain: String,
    pub phone_pattern: String,
    pub iso_code: bool,
    pub exclude_reserved_ip: bool,
    pub card_prefix: String,
    // Date / Time / DateTime
    pub start_date: String,
    pub end_date: String,
    pub start_time: String,
    pub end_time: String,
    pub start_datetime: String,
    pub end_datetime: String,
    // ForeignKeyLookup
    pub fk_schema: String,
    pub fk_table: String,
    pub fk_column: String,
}

impl Default for ColumnGeneratorConfig {
    fn default() -> Self {
        Self {
            kind: GeneratorKind::RandomString,
            start: 1,
            step: 1,
            min_int: 0,
            max_int: 100_000,
            min_decimal: "0.00".into(),
            max_decimal: "10000.00".into(),
            scale: 2,
            true_weight: 50,
            constant_value: String::new(),
            bit_width: 8,
            bit_as_integer: true,
            uuid_variant: UuidVariant::V4,
            uppercase: false,
            uuid_hyphens: true,
            min_len: 4,
            max_len: 24,
            charset: StringCharset::Alphanumeric,
            regex_pattern: "[A-Z]{3}-[0-9]{4}".into(),
            custom_items: vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
            sequential: false,
            enum_is_set: false,
            json_max_depth: 2,
            json_as_array: false,
            locale: GeneratorLocale::En,
            domain: "example.com".into(),
            phone_pattern: String::new(),
            iso_code: false,
            exclude_reserved_ip: true,
            card_prefix: "400000".into(),
            start_date: "2020-01-01".into(),
            end_date: "2026-12-31".into(),
            start_time: "00:00:00".into(),
            end_time: "23:59:59".into(),
            start_datetime: "2020-01-01 00:00:00".into(),
            end_datetime: "2026-12-31 23:59:59".into(),
            fk_schema: String::new(),
            fk_table: String::new(),
            fk_column: String::new(),
        }
    }
}

/// Execution options matching `DataGenerationOptionModule` (`91-data-generation.md` §2.4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataGenerationOptions {
    pub continue_on_error: bool,
    pub empty_tables: bool,
    pub use_transaction: bool,
    pub extended_insert: bool,
    pub multiple_insert_statements: bool,
    pub batch_size: usize,
}

impl Default for DataGenerationOptions {
    fn default() -> Self {
        Self {
            continue_on_error: false,
            empty_tables: false,
            use_transaction: true,
            extended_insert: true,
            multiple_insert_statements: false,
            batch_size: 1_000,
        }
    }
}

/// Per-column persisted configuration in a Data Generation profile.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataGenerationColumnProfile {
    pub column_name: String,
    pub included: bool,
    pub null_percent: u8,
    pub unique: bool,
    pub generator: ColumnGeneratorConfig,
}

/// Per-table persisted configuration in a Data Generation profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataGenerationTableProfile {
    pub table_name: String,
    pub selected: bool,
    pub number_of_rows: u64,
    pub seed: Option<u64>,
    pub columns: Vec<DataGenerationColumnProfile>,
}

impl Default for DataGenerationTableProfile {
    fn default() -> Self {
        Self {
            table_name: String::new(),
            selected: true,
            number_of_rows: 1_000,
            seed: None,
            columns: Vec::new(),
        }
    }
}

/// Versioned Data Generation profile (`profiles/<conn_id>/.transfer/data-generation/<name>.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataGenerationProfileData {
    pub connection_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub options: DataGenerationOptions,
    pub table_order: Vec<String>,
    pub tables: Vec<DataGenerationTableProfile>,
}
