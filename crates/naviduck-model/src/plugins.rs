//! Pure domain models for `plugins.json` persistence and `naviduck.json` manifest parsing.
//!
//! Kept free of GPUI and `gpui-shell` dependencies so configuration migration and tests can
//! inspect plugin state directly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::json_store::JsonStore;
use crate::migration::CURRENT_VERSION;
use crate::paths;
use crate::transfer::FormatOptionSchema;

/// Plugin API major version supported by this build of naviduck.
pub const SUPPORTED_PLUGIN_API: u32 = 1;

/// Domain permissions declared in `naviduck.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PluginPermission {
    #[serde(rename = "connections.read")]
    ConnectionsRead,
    #[serde(rename = "query.execute")]
    QueryExecute,
    #[serde(rename = "grid.read")]
    GridRead,
    #[serde(rename = "editor.write")]
    EditorWrite,
}

impl PluginPermission {
    pub const ALL: [Self; 4] = [
        Self::ConnectionsRead,
        Self::QueryExecute,
        Self::GridRead,
        Self::EditorWrite,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConnectionsRead => "connections.read",
            Self::QueryExecute => "query.execute",
            Self::GridRead => "grid.read",
            Self::EditorWrite => "editor.write",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "connections.read" => Ok(Self::ConnectionsRead),
            "query.execute" => Ok(Self::QueryExecute),
            "grid.read" => Ok(Self::GridRead),
            "editor.write" => Ok(Self::EditorWrite),
            _ => Err(format!("unknown naviduck permission `{raw}`")),
        }
    }
}

/// Process execution grant stored in `plugins.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "commands", rename_all = "snake_case")]
pub enum GrantedExecute {
    #[default]
    Denied,
    Allowed(Vec<String>),
    Unrestricted,
}

/// Scoped HTTP request grant stored in `plugins.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantedHttpRequest {
    #[serde(default = "default_https")]
    pub scheme: String,
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub path_prefixes: Vec<String>,
}

fn default_https() -> String {
    "https".to_owned()
}

/// Persisted subset of `gpui-shell` capabilities approved by the user.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantedCapabilities {
    #[serde(default)]
    pub storage: bool,
    #[serde(default)]
    pub clipboard_read: bool,
    #[serde(default)]
    pub clipboard_write: bool,
    #[serde(default)]
    pub read_roots: Vec<String>,
    #[serde(default)]
    pub write_roots: Vec<String>,
    #[serde(default)]
    pub network_hosts: Vec<String>,
    #[serde(default)]
    pub http_requests: Vec<GrantedHttpRequest>,
    #[serde(default)]
    pub execute: GrantedExecute,
    #[serde(default)]
    pub exit: bool,
    #[serde(default)]
    pub env_variables: Vec<String>,
}

/// Per-plugin persisted state inside `<config_dir>/plugins.json` (never holds secrets).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPluginState {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub manifest_hash: String,
    #[serde(default)]
    pub granted_capabilities: GrantedCapabilities,
    #[serde(default)]
    pub granted_permissions: Vec<PluginPermission>,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// Top-level versioned `<config_dir>/plugins.json` document (`F-REL-004`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginsFile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub plugins: BTreeMap<String, SavedPluginState>,
}

const fn default_version() -> u32 {
    CURRENT_VERSION
}

impl Default for PluginsFile {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            plugins: BTreeMap::new(),
        }
    }
}

impl PluginsFile {
    pub fn file_path() -> PathBuf {
        Self::file_path_in(&paths::config_dir())
    }

    pub fn file_path_in(config_dir: &Path) -> PathBuf {
        config_dir.join("plugins.json")
    }

    /// Loads `plugins.json` from `config_dir`.
    ///
    /// Corrupted JSON is backed up to `plugins.json.bak` and falls back to all plugins disabled.
    /// Files with an incompatible future `"version"` also fall back to defaults in memory without
    /// overwriting the newer file on disk.
    pub fn load_from(config_dir: &Path) -> Self {
        let path = Self::file_path_in(config_dir);
        if crate::migration::has_incompatible_version(&path, CURRENT_VERSION) {
            tracing::warn!(
                path = %path.display(),
                supported = CURRENT_VERSION,
                "plugins.json has an incompatible configuration version; keeping plugins disabled"
            );
            return Self::default();
        }
        let mut loaded: Self = JsonStore::new(path).load();
        if loaded.version == 0 {
            loaded.version = CURRENT_VERSION;
        }
        loaded
    }

    pub fn load() -> Self {
        Self::load_from(&paths::config_dir())
    }

    pub fn save_to(&self, config_dir: &Path) -> std::io::Result<()> {
        let mut copy = self.clone();
        copy.version = CURRENT_VERSION;
        JsonStore::new(Self::file_path_in(config_dir)).save(&copy)
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&paths::config_dir())
    }
}

/// Command entry declared inside `naviduck.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginCommandDecl {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub title_zh: Option<String>,
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub menu: Option<String>,
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub shortcut: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default = "default_true")]
    pub show_in_palette: bool,
}

const fn default_true() -> bool {
    true
}

/// Transfer format declaration inside `naviduck.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginFormatDecl {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub api_version: Option<u32>,
    #[serde(default)]
    pub title_zh: Option<String>,
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub import: bool,
    #[serde(default)]
    pub export: bool,
    #[serde(default)]
    pub result_set_export: bool,
    #[serde(default)]
    pub requires_dialect: bool,
    #[serde(default)]
    pub multi_object_same_file: bool,
    #[serde(default)]
    pub supports_append: bool,
    #[serde(default = "default_true")]
    pub supports_encoding: bool,
    #[serde(default)]
    pub supports_fixed_width: bool,
    #[serde(default)]
    pub supports_tagged_records: bool,
    #[serde(default)]
    pub supports_sheet_selection: bool,
    #[serde(default)]
    pub options_schema: Vec<FormatOptionSchema>,
}

/// Theme-semantic color token names permitted for declarative `cell_formatters` (`03-plugin-api.md` §7).
///
/// Raw hex/rgb values are rejected at validation/compile time so formatted cells always adapt to
/// light/dark appearance and active themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SemanticColorToken {
    Label,
    LabelSecondary,
    LabelTertiary,
    DisabledText,
    Accent,
    Primary,
    Danger,
    Success,
    Warning,
    Info,
    IconBlue,
    IconGreen,
    IconOrange,
    IconPurple,
    IconYellow,
    IconTeal,
    GridEdited,
    GridDeleted,
    GridInserted,
    FindHighlight,
}

impl SemanticColorToken {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "label" => Ok(Self::Label),
            "label_secondary" | "muted" => Ok(Self::LabelSecondary),
            "label_tertiary" => Ok(Self::LabelTertiary),
            "disabled_text" => Ok(Self::DisabledText),
            "accent" => Ok(Self::Accent),
            "primary" => Ok(Self::Primary),
            "danger" | "error" => Ok(Self::Danger),
            "success" => Ok(Self::Success),
            "warning" => Ok(Self::Warning),
            "info" => Ok(Self::Info),
            "icon_blue" => Ok(Self::IconBlue),
            "icon_green" => Ok(Self::IconGreen),
            "icon_orange" => Ok(Self::IconOrange),
            "icon_purple" => Ok(Self::IconPurple),
            "icon_yellow" => Ok(Self::IconYellow),
            "icon_teal" => Ok(Self::IconTeal),
            "grid_edited" => Ok(Self::GridEdited),
            "grid_deleted" => Ok(Self::GridDeleted),
            "grid_inserted" => Ok(Self::GridInserted),
            "find_highlight" => Ok(Self::FindHighlight),
            other => Err(format!("unknown semantic color token `{other}`")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::LabelSecondary => "label_secondary",
            Self::LabelTertiary => "label_tertiary",
            Self::DisabledText => "disabled_text",
            Self::Accent => "accent",
            Self::Primary => "primary",
            Self::Danger => "danger",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::IconBlue => "icon_blue",
            Self::IconGreen => "icon_green",
            Self::IconOrange => "icon_orange",
            Self::IconPurple => "icon_purple",
            Self::IconYellow => "icon_yellow",
            Self::IconTeal => "icon_teal",
            Self::GridEdited => "grid_edited",
            Self::GridDeleted => "grid_deleted",
            Self::GridInserted => "grid_inserted",
            Self::FindHighlight => "find_highlight",
        }
    }
}

/// Unit for `unix_timestamp` cell formatter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnixTimestampUnit {
    #[default]
    S,
    Ms,
}

/// Timezone for `unix_timestamp` cell formatter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimestampTimezone {
    #[default]
    Utc,
    Local,
}

fn default_timestamp_format() -> String {
    "%Y-%m-%d %H:%M:%S".to_owned()
}

/// Match predicates inside a declarative `cell_formatters` rule (`AND` semantics).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellFormatterMatchDecl {
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub column: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
}

/// Display action for a declarative `cell_formatters` rule (`03-plugin-api.md` §7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CellFormatterDisplayDecl {
    UnixTimestamp {
        #[serde(default)]
        unit: UnixTimestampUnit,
        #[serde(default = "default_timestamp_format")]
        format: String,
        #[serde(default)]
        timezone: TimestampTimezone,
    },
    JsonPretty {
        #[serde(default)]
        max_len: Option<usize>,
    },
    EnumMap {
        #[serde(default, alias = "values")]
        map: BTreeMap<String, String>,
        #[serde(default)]
        fallback: Option<String>,
    },
    Number {
        #[serde(default)]
        decimals: Option<u8>,
        #[serde(default)]
        thousands: bool,
        #[serde(default)]
        prefix: Option<String>,
        #[serde(default)]
        suffix: Option<String>,
    },
    Template {
        template: String,
    },
    Color {
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        background: Option<String>,
    },
}

/// Declarative cell formatter rule declared inside `naviduck.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginCellFormatterDecl {
    pub id: String,
    #[serde(rename = "match", default)]
    pub match_rule: CellFormatterMatchDecl,
    pub display: CellFormatterDisplayDecl,
}

/// Initial dock placement for a plugin panel (`03-plugin-api.md` §3.2, §8).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginPanelPlacement {
    Left,
    #[default]
    Right,
    Bottom,
    Center,
}

/// Dock panel declaration inside `naviduck.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginPanelDecl {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub title_zh: Option<String>,
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    pub entry: String,
    #[serde(default)]
    pub placement: PluginPanelPlacement,
    #[serde(default)]
    pub size: Option<f32>,
    #[serde(default = "default_true")]
    pub closable: bool,
}

/// Database family declared by a plugin driver (`03-plugin-api.md` §12.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginDriverFamily {
    #[default]
    Relational,
    Document,
    KeyValue,
}

/// JS database driver declaration inside `naviduck.json` (`03-plugin-api.md` §3.2, §9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginDriverDecl {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub family: PluginDriverFamily,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub default_host: Option<String>,
    #[serde(default)]
    pub default_port: Option<u16>,
    #[serde(default)]
    pub default_user: Option<String>,
    #[serde(default)]
    pub default_database: Option<String>,
    #[serde(default)]
    pub file_based: bool,
    #[serde(default)]
    pub supports_network: Option<bool>,
    #[serde(default)]
    pub supports_ssl: bool,
    #[serde(default)]
    pub supports_ssh: bool,
    #[serde(default)]
    pub per_database_sessions: bool,
    #[serde(default)]
    pub has_schemas: bool,
    #[serde(default)]
    pub fields: Vec<String>,
}

/// Raw `naviduck.json` manifest schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NaviduckManifest {
    pub api: u32,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub commands: Vec<PluginCommandDecl>,
    #[serde(default)]
    pub formats: Vec<PluginFormatDecl>,
    #[serde(default)]
    pub cell_formatters: Vec<PluginCellFormatterDecl>,
    #[serde(default)]
    pub drivers: Vec<PluginDriverDecl>,
    #[serde(default)]
    pub panels: Vec<PluginPanelDecl>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-plugins-model-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn plugins_file_round_trips_version_one_and_preserves_corrupt_backup() {
        let dir = temp_dir("roundtrip");
        let mut file = PluginsFile::default();
        file.plugins.insert(
            "com.example.hello".into(),
            SavedPluginState {
                enabled: true,
                manifest_hash: "sha256:abc".into(),
                granted_capabilities: GrantedCapabilities {
                    storage: true,
                    read_roots: vec!["${pluginDir}".into()],
                    ..GrantedCapabilities::default()
                },
                granted_permissions: vec![PluginPermission::ConnectionsRead],
                last_error: None,
            },
        );
        file.save_to(&dir).unwrap();
        let raw = std::fs::read_to_string(dir.join("plugins.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["version"], 1);

        let loaded = PluginsFile::load_from(&dir);
        assert_eq!(loaded, file);

        // Corrupt JSON must be backed up to plugins.json.bak and fall back to disabled.
        std::fs::write(dir.join("plugins.json"), "{broken").unwrap();
        let recovered = PluginsFile::load_from(&dir);
        assert!(recovered.plugins.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join("plugins.json.bak")).unwrap(),
            "{broken"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugins_file_refuses_to_clobber_future_version() {
        let dir = temp_dir("future");
        let future = r#"{"version":99,"plugins":{"a":{"enabled":true}}}"#;
        std::fs::write(dir.join("plugins.json"), future).unwrap();

        let loaded = PluginsFile::load_from(&dir);
        assert!(loaded.plugins.is_empty());
        assert!(PluginsFile::default().save_to(&dir).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("plugins.json")).unwrap(),
            future
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_parses_cell_formatters_and_panels_and_validates_color_tokens() {
        let json = serde_json::json!({
            "api": 1,
            "cell_formatters": [
                {
                    "id": "unix-ts",
                    "match": { "types": ["int", "bigint"], "column": "(?i)_at$" },
                    "display": { "kind": "unix_timestamp", "unit": "s", "format": "%Y-%m-%d %H:%M:%S" }
                },
                {
                    "id": "status-color",
                    "match": { "column": "^status$", "value": "^failed$" },
                    "display": { "kind": "color", "token": "danger" }
                }
            ],
            "panels": [
                {
                    "id": "explorer",
                    "title": "Explorer",
                    "titles": { "en": "Explorer", "zh-CN": "浏览器" },
                    "entry": "panels/explorer.js",
                    "placement": "right",
                    "size": 280.0,
                    "closable": true
                }
            ]
        });
        let manifest: NaviduckManifest = serde_json::from_value(json).unwrap();
        assert_eq!(manifest.cell_formatters.len(), 2);
        assert_eq!(manifest.panels.len(), 1);
        assert_eq!(manifest.panels[0].placement, PluginPanelPlacement::Right);
        assert_eq!(manifest.panels[0].size, Some(280.0));

        assert_eq!(
            SemanticColorToken::parse("danger"),
            Ok(SemanticColorToken::Danger)
        );
        assert!(SemanticColorToken::parse("#ff0000").is_err());
        // raw-px: unit test verifies raw rgb() color strings are rejected
        assert!(SemanticColorToken::parse("rgb(1,2,3)").is_err());
        assert!(SemanticColorToken::parse("custom_neon").is_err());
    }
}
