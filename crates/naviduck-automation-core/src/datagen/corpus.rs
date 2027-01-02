//! Built-in static `en` and `zh-CN` corpora for personal, geographic, and text generators.
//! Contains no network lookups or external files; the `zh-CN` dataset is embedded from JSON.

use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct ZhCorpus {
    pub surnames: Vec<String>,
    pub given_names: Vec<String>,
    pub companies: Vec<String>,
    pub job_titles: Vec<String>,
    pub provinces: Vec<String>,
    pub cities: Vec<String>,
    pub streets: Vec<String>,
    pub street_suffix: String,
    pub lorem_words: Vec<String>,
    pub cjk_chars: String,
    pub genders: Vec<String>,
}

static ZH_CORPUS: OnceLock<ZhCorpus> = OnceLock::new();
static ZH_CJK_VEC: OnceLock<Vec<char>> = OnceLock::new();

pub fn zh() -> &'static ZhCorpus {
    ZH_CORPUS.get_or_init(|| {
        serde_json::from_str(include_str!("corpus_zh.json"))
            .expect("embedded corpus_zh.json must be valid JSON")
    })
}

pub fn zh_cjk_chars() -> &'static [char] {
    ZH_CJK_VEC.get_or_init(|| zh().cjk_chars.chars().collect())
}

pub const EN_FIRST_NAMES: &[&str] = &[
    "Alice",
    "Benjamin",
    "Charlotte",
    "Daniel",
    "Elena",
    "Felix",
    "Grace",
    "Henry",
    "Iris",
    "Julian",
    "Katherine",
    "Liam",
    "Maya",
    "Nathan",
    "Olivia",
    "Patrick",
    "Quinn",
    "Rachel",
    "Samuel",
    "Tessa",
    "Victor",
    "Wendy",
    "Xavier",
    "Yvonne",
    "Zachary",
    "Sophia",
    "Lucas",
    "Amelia",
    "Ethan",
    "Harper",
];

pub const EN_LAST_NAMES: &[&str] = &[
    "Anderson",
    "Bennett",
    "Carter",
    "Dawson",
    "Edwards",
    "Foster",
    "Garcia",
    "Hayes",
    "Ingram",
    "Jenkins",
    "Keller",
    "Lawson",
    "Mitchell",
    "Nelson",
    "Owens",
    "Parker",
    "Quincy",
    "Reynolds",
    "Stewart",
    "Turner",
    "Upton",
    "Vance",
    "Walker",
    "Young",
    "Zimmerman",
    "Brooks",
    "Coleman",
    "Fisher",
    "Hughes",
    "Morgan",
];

pub const EN_COMPANIES: &[&str] = &[
    "Northstar Data Systems",
    "BluePeak Analytics",
    "Redwood Cloud Labs",
    "Summit Logistics Group",
    "Harborview Financial",
    "Cascade Software Co.",
    "Ironbridge Technologies",
    "Clearwater Consulting",
    "Meridian Biotech",
    "Silverline Retail",
    "Crescent Energy Corp.",
    "Oakridge Manufacturing",
];

pub const EN_JOB_TITLES: &[&str] = &[
    "Software Engineer",
    "Database Administrator",
    "Product Manager",
    "Data Analyst",
    "Systems Architect",
    "QA Engineer",
    "Operations Lead",
    "Account Executive",
    "Financial Controller",
    "UX Designer",
];

pub const COUNTRIES: &[(&str, &str)] = &[
    ("United States", "US"),
    ("China", "CN"),
    ("Japan", "JP"),
    ("Germany", "DE"),
    ("United Kingdom", "GB"),
    ("France", "FR"),
    ("Canada", "CA"),
    ("Australia", "AU"),
    ("Singapore", "SG"),
    ("South Korea", "KR"),
    ("Netherlands", "NL"),
    ("Switzerland", "CH"),
];

pub const EN_PROVINCES: &[&str] = &[
    "California",
    "New York",
    "Texas",
    "Washington",
    "Massachusetts",
    "Ontario",
    "Bavaria",
    "England",
    "Tokyo",
    "Victoria",
];

pub const EN_CITIES: &[&str] = &[
    "San Francisco",
    "Seattle",
    "Austin",
    "Boston",
    "Chicago",
    "Toronto",
    "London",
    "Berlin",
    "Singapore",
    "Sydney",
];

pub const EN_STREETS: &[&str] = &[
    "Market St",
    "Pine Ave",
    "Oak Blvd",
    "Cedar Ln",
    "Maple Dr",
    "Harbor Way",
    "Sunset Rd",
    "Summit Pl",
    "River Pkwy",
    "Valley View",
];

pub const EN_LOREM_WORDS: &[&str] = &[
    "alpha", "beacon", "cascade", "delta", "ember", "flux", "granite", "harbor", "index", "kernel",
    "lattice", "matrix", "nexus", "orbit", "prism", "quorum", "ridge", "signal", "timber",
    "vector", "walnut", "zenith", "archive", "bridge", "cluster", "domain", "engine", "filter",
    "gateway", "ledger",
];

pub const DOMAINS: &[&str] = &[
    "example.com",
    "example.org",
    "example.net",
    "test.local",
    "sample.dev",
];

pub const JSON_KEYS: &[&str] = &[
    "status", "tier", "score", "region", "active", "source", "tag", "count", "note", "version",
];
