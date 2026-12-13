//! Plugin directory discovery, strict manifest parsing, and capability intersection.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use gpui_shell::plugin::{MANIFEST_FILE as SHELL_MANIFEST_FILE, ManifestProblem, PluginManifest};
use gpui_shell::{Capabilities, ExecuteGrant, HttpRequestGrant};
use naviduck_app_state::registry::CommandWhen;
use naviduck_model::plugins::{
    GrantedCapabilities, GrantedExecute, GrantedHttpRequest, NaviduckManifest,
    PluginCellFormatterDecl, PluginCommandDecl, PluginDriverDecl, PluginDriverFamily,
    PluginFormatDecl, PluginPanelDecl, PluginPermission, SUPPORTED_PLUGIN_API,
};
use naviduck_model::transfer::FormatOptionKind;
use rust_i18n::t;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

pub const NAVIDUCK_MANIFEST_FILE: &str = "naviduck.json";

const PLUGIN_DIR_PLACEHOLDER: &str = "${pluginDir}";
const DATA_DIR_PLACEHOLDER: &str = "${dataDir}";
const HOME_DIR_PLACEHOLDER: &str = "${homeDir}";

/// `capabilities` block extracted from a `gpui-shell.json` already validated by [`PluginManifest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestedCapabilities {
    pub storage: bool,
    pub clipboard_read: bool,
    pub clipboard_write: bool,
    pub read_roots: Vec<String>,
    pub write_roots: Vec<String>,
    pub network_hosts: Vec<String>,
    pub http_requests: Vec<GrantedHttpRequest>,
    pub execute: GrantedExecute,
    pub exit: bool,
    pub env_variables: Vec<String>,
}

impl Default for RequestedCapabilities {
    fn default() -> Self {
        Self {
            // Mirrors `gpui-shell`: `storage` defaults to `true` when omitted.
            storage: true,
            clipboard_read: false,
            clipboard_write: false,
            read_roots: Vec::new(),
            write_roots: Vec::new(),
            network_hosts: Vec::new(),
            http_requests: Vec::new(),
            execute: GrantedExecute::Denied,
            exit: false,
            env_variables: Vec::new(),
        }
    }
}

impl RequestedCapabilities {
    /// Converts every requested capability into an approved grant (default selection in the
    /// authorization dialog before the user unchecks items).
    pub fn to_granted_all(&self) -> GrantedCapabilities {
        GrantedCapabilities {
            storage: self.storage,
            clipboard_read: self.clipboard_read,
            clipboard_write: self.clipboard_write,
            read_roots: self.read_roots.clone(),
            write_roots: self.write_roots.clone(),
            network_hosts: self.network_hosts.clone(),
            http_requests: self.http_requests.clone(),
            execute: self.execute.clone(),
            exit: self.exit,
            env_variables: self.env_variables.clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.storage
            && !self.clipboard_read
            && !self.clipboard_write
            && self.read_roots.is_empty()
            && self.write_roots.is_empty()
            && self.network_hosts.is_empty()
            && self.http_requests.is_empty()
            && self.execute == GrantedExecute::Denied
            && !self.exit
            && self.env_variables.is_empty()
    }

    /// Builds frozen `gpui-shell::Capabilities` from the intersection of manifest requests
    /// and user-approved `granted` capabilities.
    pub fn build_shell_capabilities(
        &self,
        granted: &GrantedCapabilities,
        plugin_dir: &Path,
        data_dir: &Path,
    ) -> Capabilities {
        let home_dir = home_dir();
        let read_roots: Vec<PathBuf> = self
            .read_roots
            .iter()
            .filter(|root| granted.read_roots.contains(root))
            .filter_map(|raw| expand_path(raw, plugin_dir, data_dir, home_dir.as_deref()))
            .collect();
        let write_roots: Vec<PathBuf> = self
            .write_roots
            .iter()
            .filter(|root| granted.write_roots.contains(root))
            .filter_map(|raw| expand_path(raw, plugin_dir, data_dir, home_dir.as_deref()))
            .collect();

        let execute = match (&self.execute, &granted.execute) {
            (GrantedExecute::Unrestricted, GrantedExecute::Unrestricted) => {
                ExecuteGrant::Unrestricted
            }
            (GrantedExecute::Unrestricted, GrantedExecute::Allowed(cmds)) => {
                if cmds.is_empty() {
                    ExecuteGrant::Denied
                } else {
                    ExecuteGrant::Allowed(cmds.clone())
                }
            }
            (GrantedExecute::Allowed(req), GrantedExecute::Allowed(allow)) => {
                let intersected: Vec<String> = req
                    .iter()
                    .filter(|cmd| allow.contains(cmd))
                    .cloned()
                    .collect();
                if intersected.is_empty() {
                    ExecuteGrant::Denied
                } else {
                    ExecuteGrant::Allowed(intersected)
                }
            }
            (GrantedExecute::Allowed(req), GrantedExecute::Unrestricted) => {
                ExecuteGrant::Allowed(req.clone())
            }
            _ => ExecuteGrant::Denied,
        };

        let network_hosts: Vec<String> = self
            .network_hosts
            .iter()
            .filter(|host| {
                granted
                    .network_hosts
                    .iter()
                    .any(|g| g.eq_ignore_ascii_case(host))
            })
            .map(|host| host.to_ascii_lowercase())
            .collect();

        let http_requests: Vec<HttpRequestGrant> = self
            .http_requests
            .iter()
            .filter(|req| granted.http_requests.contains(req))
            .map(|req| {
                let mut grant = HttpRequestGrant::new(
                    req.host.clone(),
                    req.methods.clone(),
                    req.paths.clone(),
                    req.path_prefixes.clone(),
                )
                .scheme(req.scheme.clone());
                if let Some(port) = req.port {
                    grant = grant.port(port);
                }
                grant
            })
            .collect();

        let env_variables: Vec<String> = self
            .env_variables
            .iter()
            .filter(|var| {
                granted
                    .env_variables
                    .iter()
                    .any(|g| g.eq_ignore_ascii_case(var))
            })
            .cloned()
            .collect();

        Capabilities::new()
            .read_roots(read_roots)
            .write_roots(write_roots)
            .execute(execute)
            .network_hosts(network_hosts)
            .http_requests(http_requests)
            .storage(self.storage && granted.storage)
            .clipboard_read(self.clipboard_read && granted.clipboard_read)
            .clipboard_write(self.clipboard_write && granted.clipboard_write)
            .exit(self.exit && granted.exit)
            .env_variables(env_variables)
    }
}

/// Validated metadata for a runnable plugin directory.
#[derive(Clone, Debug)]
pub struct ValidatedPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    pub entry: String,
    pub shell_version: String,
    pub api_version: u32,
    pub manifest_hash: String,
    pub requested_capabilities: RequestedCapabilities,
    pub requested_permissions: Vec<PluginPermission>,
    pub commands: Vec<PluginCommandDecl>,
    pub formats: Vec<PluginFormatDecl>,
    pub cell_formatters: Vec<PluginCellFormatterDecl>,
    pub drivers: Vec<PluginDriverDecl>,
    pub panels: Vec<PluginPanelDecl>,
}

/// Result of inspecting one subdirectory inside `<config_dir>/plugins/`.
#[derive(Clone, Debug)]
pub enum DiscoveredEntry {
    Valid(Box<ValidatedPlugin>),
    Incompatible {
        fallback_id: String,
        name: String,
        version: String,
        dir: PathBuf,
        reason: String,
    },
    Invalid {
        fallback_id: String,
        name: String,
        version: String,
        dir: PathBuf,
        reason: String,
    },
}

impl DiscoveredEntry {
    pub fn id(&self) -> &str {
        match self {
            Self::Valid(v) => &v.id,
            Self::Incompatible { fallback_id, .. } | Self::Invalid { fallback_id, .. } => {
                fallback_id
            }
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Valid(v) => &v.name,
            Self::Incompatible { name, .. } | Self::Invalid { name, .. } => name,
        }
    }

    pub fn dir(&self) -> &Path {
        match self {
            Self::Valid(v) => &v.dir,
            Self::Incompatible { dir, .. } | Self::Invalid { dir, .. } => dir,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawShellWrapper {
    #[serde(default)]
    capabilities: Option<RawCapabilitiesFile>,
    #[serde(rename = "id")]
    _id: Option<serde_json::Value>,
    #[serde(rename = "name")]
    _name: Option<serde_json::Value>,
    #[serde(rename = "version")]
    _version: Option<serde_json::Value>,
    #[serde(rename = "shell-version")]
    _shell_version: Option<serde_json::Value>,
    #[serde(rename = "entry")]
    _entry: Option<serde_json::Value>,
    #[serde(rename = "dependencies")]
    _dependencies: Option<serde_json::Value>,
    #[serde(rename = "window")]
    _window: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCapabilitiesFile {
    #[serde(default)]
    fs: Option<RawFsGrant>,
    #[serde(default)]
    network: Option<RawNetworkGrant>,
    #[serde(default = "default_true")]
    storage: bool,
    #[serde(default)]
    clipboard: Option<RawClipboardGrant>,
    #[serde(default)]
    process: Option<RawProcessGrant>,
}

const fn default_true() -> bool {
    true
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFsGrant {
    #[serde(default)]
    read: Vec<String>,
    #[serde(default)]
    write: Vec<String>,
    #[serde(default)]
    execute: Option<RawExecuteGrant>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawExecuteGrant {
    Allowed(Vec<String>),
    Unrestricted(#[allow(dead_code)] String),
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNetworkGrant {
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    http: Vec<GrantedHttpRequest>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClipboardGrant {
    #[serde(default)]
    read: bool,
    #[serde(default)]
    write: bool,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProcessGrant {
    #[serde(default)]
    exit: bool,
    #[serde(default)]
    env: Vec<String>,
}

/// Discovers and validates all plugins inside `plugins_dir`.
///
/// Validation failures are isolated per directory and never abort discovery.
pub fn discover_plugins(plugins_dir: &Path) -> Vec<DiscoveredEntry> {
    let Ok(read_dir) = std::fs::read_dir(plugins_dir) else {
        return Vec::new();
    };

    let canonical_root = std::fs::canonicalize(plugins_dir).ok();
    let mut subdirs: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let lossy = name.to_string_lossy();
            !lossy.starts_with('.')
        })
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    subdirs.sort();

    let mut seen_ids: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut entries = Vec::new();

    for dir in subdirs {
        let has_shell = dir.join(SHELL_MANIFEST_FILE).exists();
        let has_navi = dir.join(NAVIDUCK_MANIFEST_FILE).exists();
        if !has_shell && !has_navi {
            continue;
        }
        let discovered = validate_plugin_dir(&dir, canonical_root.as_deref(), &mut seen_ids);
        entries.push(discovered);
    }

    entries
}

fn validate_plugin_dir(
    dir: &Path,
    canonical_root: Option<&Path>,
    seen_ids: &mut BTreeMap<String, PathBuf>,
) -> DiscoveredEntry {
    let dir_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown".to_owned());

    let make_invalid = |fallback_id: String, name: String, version: String, reason: String| {
        DiscoveredEntry::Invalid {
            fallback_id,
            name,
            version,
            dir: dir.to_path_buf(),
            reason,
        }
    };

    // Guard against symlinked directories pointing outside `<config_dir>/plugins`.
    let canonical_dir = match std::fs::canonicalize(dir) {
        Ok(p) => p,
        Err(err) => {
            return make_invalid(
                dir_name.clone(),
                dir_name,
                "-".to_owned(),
                t!("plugin.error.io", error = err.to_string()).into_owned(),
            );
        }
    };
    if let Some(root) = canonical_root
        && !canonical_dir.starts_with(root)
    {
        return make_invalid(
            dir_name.clone(),
            dir_name,
            "-".to_owned(),
            t!("plugin.error.path_escape").into_owned(),
        );
    }

    let shell_path = dir.join(SHELL_MANIFEST_FILE);
    let navi_path = dir.join(NAVIDUCK_MANIFEST_FILE);

    if !shell_path.exists() {
        return make_invalid(
            dir_name.clone(),
            dir_name,
            "-".to_owned(),
            t!("plugin.error.missing_file", file = SHELL_MANIFEST_FILE).into_owned(),
        );
    }
    if !navi_path.exists() {
        return make_invalid(
            dir_name.clone(),
            dir_name,
            "-".to_owned(),
            t!("plugin.error.missing_file", file = NAVIDUCK_MANIFEST_FILE).into_owned(),
        );
    }

    let shell_raw = match std::fs::read(&shell_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            return make_invalid(
                dir_name.clone(),
                dir_name,
                "-".to_owned(),
                t!("plugin.error.io", error = err.to_string()).into_owned(),
            );
        }
    };
    let navi_raw = match std::fs::read(&navi_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            return make_invalid(
                dir_name.clone(),
                dir_name,
                "-".to_owned(),
                t!("plugin.error.io", error = err.to_string()).into_owned(),
            );
        }
    };

    // Best-effort metadata for display when full validation fails.
    let (hint_id, hint_name, hint_version) = extract_shell_hints(&shell_raw, &dir_name);

    let shell_manifest = match PluginManifest::read(dir) {
        Ok(m) => m,
        Err(err) => {
            return match err.problem() {
                ManifestProblem::IncompatibleShellVersion { required, runtime } => {
                    DiscoveredEntry::Incompatible {
                        fallback_id: hint_id,
                        name: hint_name,
                        version: hint_version,
                        dir: dir.to_path_buf(),
                        reason: t!(
                            "plugin.error.shell_version",
                            required = required,
                            runtime = runtime
                        )
                        .into_owned(),
                    }
                }
                _ => make_invalid(
                    hint_id,
                    hint_name,
                    hint_version,
                    t!("plugin.error.shell_manifest", reason = err.to_string()).into_owned(),
                ),
            };
        }
    };

    let id = shell_manifest.id().to_owned();
    let name = shell_manifest.name().to_owned();
    let version = shell_manifest.version().to_owned();

    if let Some(first_dir) = seen_ids.get(&id) {
        return make_invalid(
            format!("{id} ({dir_name})"),
            name,
            version,
            t!(
                "plugin.error.duplicate_id",
                id = id,
                first = first_dir.display().to_string()
            )
            .into_owned(),
        );
    }

    // Verify the entry file exists and cannot escape the plugin root via symlink or `..`.
    let entry_path = dir.join(shell_manifest.entry());
    let Ok(canonical_entry) = std::fs::canonicalize(&entry_path) else {
        return make_invalid(
            id,
            name,
            version,
            t!("plugin.error.missing_entry", entry = shell_manifest.entry()).into_owned(),
        );
    };
    if !canonical_entry.starts_with(&canonical_dir) || !canonical_entry.is_file() {
        return make_invalid(
            id,
            name,
            version,
            t!("plugin.error.path_escape").into_owned(),
        );
    }

    let requested_capabilities = match parse_requested_capabilities(&shell_raw) {
        Ok(caps) => caps,
        Err(err) => {
            return make_invalid(
                id,
                name,
                version,
                t!("plugin.error.shell_manifest", reason = err).into_owned(),
            );
        }
    };

    // Inspect `api` major version before strict schema deserialization so future v2 manifests
    // report a clean incompatibility error instead of choking on newly added fields.
    let navi_value: serde_json::Value = match serde_json::from_slice(&navi_raw) {
        Ok(val) => val,
        Err(err) => {
            return make_invalid(
                id,
                name,
                version,
                t!("plugin.error.naviduck_manifest", reason = err.to_string()).into_owned(),
            );
        }
    };
    let Some(navi_obj) = navi_value.as_object() else {
        return make_invalid(
            id,
            name,
            version,
            t!(
                "plugin.error.naviduck_manifest",
                reason = "manifest root must be a JSON object"
            )
            .into_owned(),
        );
    };
    let Some(api_version) = navi_obj
        .get("api")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
    else {
        return make_invalid(
            id,
            name,
            version,
            t!(
                "plugin.error.naviduck_manifest",
                reason = "missing or invalid integer `api` field"
            )
            .into_owned(),
        );
    };

    if api_version != SUPPORTED_PLUGIN_API {
        return DiscoveredEntry::Incompatible {
            fallback_id: id,
            name,
            version,
            dir: dir.to_path_buf(),
            reason: t!(
                "plugin.error.api_version",
                required = api_version,
                supported = SUPPORTED_PLUGIN_API
            )
            .into_owned(),
        };
    }

    let navi_manifest: NaviduckManifest = match serde_json::from_value(navi_value) {
        Ok(m) => m,
        Err(err) => {
            return make_invalid(
                id,
                name,
                version,
                t!("plugin.error.naviduck_manifest", reason = err.to_string()).into_owned(),
            );
        }
    };

    let mut requested_permissions = Vec::new();
    let mut seen_perms = BTreeSet::new();
    for raw_perm in &navi_manifest.permissions {
        match PluginPermission::parse(raw_perm) {
            Ok(perm) => {
                if seen_perms.insert(perm) {
                    requested_permissions.push(perm);
                }
            }
            Err(err) => {
                return make_invalid(
                    id,
                    name,
                    version,
                    t!("plugin.error.naviduck_manifest", reason = err).into_owned(),
                );
            }
        }
    }

    if let Err(err) = validate_commands(&navi_manifest.commands) {
        return make_invalid(
            id,
            name,
            version,
            t!("plugin.error.naviduck_manifest", reason = err).into_owned(),
        );
    }

    if let Some((fmt_id, required)) = navi_manifest.formats.iter().find_map(|f| {
        let req = f.api_version.unwrap_or(api_version);
        (req != SUPPORTED_PLUGIN_API).then_some((f.id.as_str(), req))
    }) {
        return DiscoveredEntry::Incompatible {
            fallback_id: id,
            name,
            version,
            dir: dir.to_path_buf(),
            reason: t!(
                "plugin.error.format_api_version",
                format = fmt_id,
                required = required,
                supported = SUPPORTED_PLUGIN_API
            )
            .into_owned(),
        };
    }

    if let Err(err) = validate_formats(&navi_manifest.formats) {
        return make_invalid(
            id,
            name,
            version,
            t!("plugin.error.naviduck_manifest", reason = err).into_owned(),
        );
    }

    if let Err(err) = validate_cell_formatter_ids(&navi_manifest.cell_formatters) {
        return make_invalid(
            id,
            name,
            version,
            t!("plugin.error.naviduck_manifest", reason = err).into_owned(),
        );
    }

    if let Err(err) = validate_panels(&navi_manifest.panels, dir, &canonical_dir) {
        return make_invalid(
            id,
            name,
            version,
            t!("plugin.error.naviduck_manifest", reason = err).into_owned(),
        );
    }

    if let Err(err) = validate_drivers(&navi_manifest.drivers, dir, &canonical_dir) {
        return make_invalid(
            id,
            name,
            version,
            t!("plugin.error.naviduck_manifest", reason = err).into_owned(),
        );
    }

    let manifest_hash = compute_manifest_hash(&shell_raw, &navi_raw);
    seen_ids.insert(id.clone(), dir.to_path_buf());

    DiscoveredEntry::Valid(Box::new(ValidatedPlugin {
        id,
        name,
        version,
        dir: dir.to_path_buf(),
        entry: shell_manifest.entry().to_owned(),
        shell_version: shell_manifest.shell_version().to_owned(),
        api_version,
        manifest_hash,
        requested_capabilities,
        requested_permissions,
        commands: navi_manifest.commands,
        formats: navi_manifest.formats,
        cell_formatters: navi_manifest.cell_formatters,
        drivers: navi_manifest.drivers,
        panels: navi_manifest.panels,
    }))
}

const VALID_MENU_SLOTS: &[&str] = &[
    "tools",
    "file",
    "edit",
    "view",
    "grid.context",
    "query.context",
    "navigator.connection",
    "navigator.database",
    "navigator.table",
];

fn validate_commands(commands: &[PluginCommandDecl]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for cmd in commands {
        let id = cmd.id.as_str();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(format!("invalid command id `{id}`"));
        }
        if !seen.insert(id) {
            return Err(format!("duplicate command id `{id}`"));
        }
        let has_title = cmd.title.as_deref().is_some_and(|s| !s.trim().is_empty())
            || cmd
                .title_zh
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || cmd.titles.values().any(|s| !s.trim().is_empty());
        if !has_title {
            return Err(format!("command `{id}` must specify a non-empty title"));
        }
        if let Some(menu) = cmd.menu.as_deref()
            && !VALID_MENU_SLOTS.contains(&menu)
        {
            return Err(format!("command `{id}` has unknown menu slot `{menu}`"));
        }
        if let Some(when) = cmd.when.as_deref()
            && CommandWhen::parse(when).is_none()
        {
            return Err(format!(
                "command `{id}` has unknown when predicate `{when}`"
            ));
        }
    }
    Ok(())
}

fn validate_formats(formats: &[PluginFormatDecl]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for fmt in formats {
        let id = fmt.id.as_str();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(format!("invalid format id `{id}`"));
        }
        if !seen.insert(id) {
            return Err(format!("duplicate format id `{id}`"));
        }
        if fmt.name.trim().is_empty() && fmt.titles.values().all(|v| v.trim().is_empty()) {
            return Err(format!("format `{id}` must specify a non-empty name"));
        }
        if fmt
            .extensions
            .iter()
            .any(|ext| ext.trim().trim_start_matches('.').is_empty())
        {
            return Err(format!("format `{id}` has an empty file extension"));
        }
        if !fmt.import && !fmt.export && !fmt.result_set_export {
            return Err(format!(
                "format `{id}` must enable at least one of import, export, or result_set_export"
            ));
        }
        let mut seen_keys = HashSet::new();
        for opt in &fmt.options_schema {
            if opt.key.trim().is_empty() || !seen_keys.insert(opt.key.as_str()) {
                return Err(format!(
                    "format `{id}` has invalid or duplicate option key `{}`",
                    opt.key
                ));
            }
            let has_opt_title = opt.title.as_deref().is_some_and(|s| !s.trim().is_empty())
                || opt.titles.values().any(|s| !s.trim().is_empty());
            if !has_opt_title {
                return Err(format!(
                    "format `{id}` option `{}` must specify a non-empty title",
                    opt.key
                ));
            }
            if opt.kind == FormatOptionKind::Select && opt.choices.is_empty() {
                return Err(format!(
                    "format `{id}` enum option `{}` must specify non-empty choices",
                    opt.key
                ));
            }
        }
    }
    Ok(())
}

fn validate_cell_formatter_ids(formatters: &[PluginCellFormatterDecl]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for fmt in formatters {
        let id = fmt.id.as_str();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(format!("invalid cell formatter id `{id}`"));
        }
        if !seen.insert(id) {
            return Err(format!("duplicate cell formatter id `{id}`"));
        }
    }
    Ok(())
}

fn validate_panels(
    panels: &[PluginPanelDecl],
    dir: &Path,
    canonical_dir: &Path,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    for panel in panels {
        let id = panel.id.as_str();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(format!("invalid panel id `{id}`"));
        }
        if !seen.insert(id) {
            return Err(format!("duplicate panel id `{id}`"));
        }
        if let Some(size) = panel.size
            && (!size.is_finite() || size <= 0.0)
        {
            return Err(format!("panel `{id}` size must be a positive number"));
        }
        let entry = panel.entry.trim();
        let rel = Path::new(entry);
        if entry.is_empty()
            || rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(format!(
                "panel `{id}` entry script must be a safe relative path within plugin dir: `{entry}`"
            ));
        }
        let entry_path = dir.join(rel);
        let Ok(canonical_entry) = std::fs::canonicalize(&entry_path) else {
            return Err(format!("panel `{id}` entry script not found: `{entry}`"));
        };
        if !canonical_entry.starts_with(canonical_dir) || !canonical_entry.is_file() {
            return Err(format!(
                "panel `{id}` entry script escapes plugin directory: `{entry}`"
            ));
        }
    }
    Ok(())
}

const MAX_DRIVER_ICON_BYTES: u64 = 1024 * 1024;
const ALLOWED_ICON_EXTENSIONS: &[&str] = &["svg", "png", "jpg", "jpeg", "webp", "ico"];
const ALLOWED_DRIVER_FIELDS: &[&str] = &["host", "port", "user", "password", "database", "file"];

fn validate_plugin_relative_file(
    label: &str,
    raw_path: &str,
    dir: &Path,
    canonical_dir: &Path,
) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    let rel = Path::new(trimmed);
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!(
            "{label} must be a safe relative path within plugin dir: `{raw_path}`"
        ));
    }
    let full = dir.join(rel);
    let Ok(canonical_file) = std::fs::canonicalize(&full) else {
        return Err(format!("{label} not found: `{raw_path}`"));
    };
    if !canonical_file.starts_with(canonical_dir) || !canonical_file.is_file() {
        return Err(format!("{label} escapes plugin directory: `{raw_path}`"));
    }
    Ok(canonical_file)
}

/// Reads and re-validates a declared driver icon file inside `plugin_dir`.
pub fn load_driver_icon_bytes(plugin_dir: &Path, rel_path: &str) -> Result<Vec<u8>, String> {
    let canonical_dir = std::fs::canonicalize(plugin_dir)
        .map_err(|err| format!("unable to canonicalize plugin dir: {err}"))?;
    let canonical_file =
        validate_plugin_relative_file("driver icon", rel_path, plugin_dir, &canonical_dir)?;
    let ext = canonical_file
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !ALLOWED_ICON_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("driver icon has unsupported extension: `{ext}`"));
    }
    let meta = std::fs::metadata(&canonical_file)
        .map_err(|err| format!("unable to read driver icon metadata: {err}"))?;
    if meta.len() > MAX_DRIVER_ICON_BYTES {
        return Err(format!(
            "driver icon `{rel_path}` exceeds {MAX_DRIVER_ICON_BYTES} byte limit"
        ));
    }
    std::fs::read(&canonical_file).map_err(|err| format!("unable to read driver icon: {err}"))
}

fn validate_drivers(
    drivers: &[PluginDriverDecl],
    dir: &Path,
    canonical_dir: &Path,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    for drv in drivers {
        let id = drv.id.as_str();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(format!("invalid driver id `{id}`"));
        }
        if !seen.insert(id) {
            return Err(format!("duplicate driver id `{id}`"));
        }
        if drv.name.trim().is_empty() {
            return Err(format!("driver `{id}` must specify a non-empty name"));
        }
        if drv.family != PluginDriverFamily::Relational {
            return Err(format!(
                "driver `{id}` family must be `relational` in plugin API v1"
            ));
        }
        if drv.file_based && drv.supports_network == Some(true) {
            return Err(format!(
                "driver `{id}` cannot set both `file_based` and `supports_network`"
            ));
        }
        let mut seen_fields = HashSet::new();
        for field in &drv.fields {
            if !ALLOWED_DRIVER_FIELDS.contains(&field.as_str()) {
                return Err(format!("driver `{id}` has unknown field `{field}`"));
            }
            if !seen_fields.insert(field.as_str()) {
                return Err(format!("driver `{id}` has duplicate field `{field}`"));
            }
        }
        if let Some(icon) = drv.icon.as_deref() {
            let canonical_file = validate_plugin_relative_file(
                &format!("driver `{id}` icon"),
                icon,
                dir,
                canonical_dir,
            )?;
            let ext = canonical_file
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if !ALLOWED_ICON_EXTENSIONS.contains(&ext.as_str()) {
                return Err(format!(
                    "driver `{id}` icon `{icon}` has unsupported extension `{ext}`"
                ));
            }
            let meta = std::fs::metadata(&canonical_file)
                .map_err(|err| format!("driver `{id}` icon metadata error: {err}"))?;
            if meta.len() > MAX_DRIVER_ICON_BYTES {
                return Err(format!(
                    "driver `{id}` icon `{icon}` exceeds {MAX_DRIVER_ICON_BYTES} byte limit"
                ));
            }
        }
    }
    Ok(())
}

fn extract_shell_hints(raw: &[u8], dir_name: &str) -> (String, String, String) {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(raw) else {
        return (dir_name.to_owned(), dir_name.to_owned(), "-".to_owned());
    };
    let id = val
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(dir_name)
        .to_owned();
    let name = val
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_owned();
    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("-")
        .to_owned();
    (id, name, version)
}

fn parse_requested_capabilities(shell_raw: &[u8]) -> Result<RequestedCapabilities, String> {
    let wrapper: RawShellWrapper =
        serde_json::from_slice(shell_raw).map_err(|err| err.to_string())?;
    let Some(caps) = wrapper.capabilities else {
        return Ok(RequestedCapabilities::default());
    };
    let fs = caps.fs.unwrap_or_default();
    let net = caps.network.unwrap_or_default();
    let clipboard = caps.clipboard.unwrap_or_default();
    let process = caps.process.unwrap_or_default();

    let execute = match fs.execute {
        None => GrantedExecute::Denied,
        Some(RawExecuteGrant::Allowed(cmds)) => GrantedExecute::Allowed(cmds),
        Some(RawExecuteGrant::Unrestricted(_)) => GrantedExecute::Unrestricted,
    };

    Ok(RequestedCapabilities {
        storage: caps.storage,
        clipboard_read: clipboard.read,
        clipboard_write: clipboard.write,
        read_roots: fs.read,
        write_roots: fs.write,
        network_hosts: net.hosts,
        http_requests: net.http,
        execute,
        exit: process.exit,
        env_variables: process.env,
    })
}

pub fn compute_manifest_hash(shell_raw: &[u8], navi_raw: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(shell_raw);
    hasher.update([0u8]);
    hasher.update(navi_raw);
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

fn home_dir() -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| p.is_absolute())
}

fn expand_path(
    raw: &str,
    plugin_dir: &Path,
    data_dir: &Path,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    let mut expanded = raw
        .replace(
            PLUGIN_DIR_PLACEHOLDER,
            plugin_dir.to_string_lossy().as_ref(),
        )
        .replace(DATA_DIR_PLACEHOLDER, data_dir.to_string_lossy().as_ref());
    if expanded.contains(HOME_DIR_PLACEHOLDER) {
        expanded = expanded.replace(HOME_DIR_PLACEHOLDER, home_dir?.to_string_lossy().as_ref());
    }
    let path = PathBuf::from(expanded);
    Some(if path.is_absolute() {
        path
    } else {
        plugin_dir.join(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_plugins_root(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-plugin-manifest-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_sample_plugin(dir: &Path, shell_json: &str, navi_json: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("gpui-shell.json"), shell_json).unwrap();
        std::fs::write(dir.join("naviduck.json"), navi_json).unwrap();
        std::fs::write(
            dir.join("main.js"),
            "import { View } from 'gpui-kit'; export default class P extends View { render() { return null; } }",
        )
        .unwrap();
    }

    #[test]
    fn discovers_valid_plugin_and_rejects_missing_partner_file() {
        let root = temp_plugins_root("partner");
        write_sample_plugin(
            &root.join("alpha"),
            r#"{"id":"alpha","name":"Alpha","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"commands":[{"id":"hi","title":"Hi"}]}"#,
        );
        std::fs::create_dir_all(root.join("only-shell")).unwrap();
        std::fs::write(
            root.join("only-shell/gpui-shell.json"),
            r#"{"id":"only-shell","name":"OnlyShell","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(root.join("empty-folder")).unwrap();

        let entries = discover_plugins(&root);
        assert_eq!(entries.len(), 2);
        match &entries[0] {
            DiscoveredEntry::Valid(v) => {
                assert_eq!(v.id, "alpha");
                // storage defaults to true when omitted in gpui-shell.json
                assert!(v.requested_capabilities.storage);
            }
            other => panic!("expected Valid entry, got {other:?}"),
        }
        assert!(matches!(entries[1], DiscoveredEntry::Invalid { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_unknown_fields_in_manifests() {
        let root = temp_plugins_root("unknown-fields");
        write_sample_plugin(
            &root.join("bad-shell"),
            r#"{"id":"bad-shell","name":"Bad","version":"0.1.0","shell-version":"0.8.1","entry":"main.js","capabilites":{}}"#,
            r#"{"api":1}"#,
        );
        write_sample_plugin(
            &root.join("bad-navi"),
            r#"{"id":"bad-navi","name":"BadN","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"unexpected_key":123}"#,
        );

        let entries = discover_plugins(&root);
        assert_eq!(entries.len(), 2);
        assert!(matches!(entries[0], DiscoveredEntry::Invalid { .. }));
        assert!(matches!(entries[1], DiscoveredEntry::Invalid { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_api_and_shell_version_mismatch_as_incompatible() {
        let root = temp_plugins_root("incompat");
        write_sample_plugin(
            &root.join("a-future-api"),
            r#"{"id":"future-api","name":"FutureAPI","version":"1.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":2,"future_field":true}"#,
        );
        write_sample_plugin(
            &root.join("b-future-shell"),
            r#"{"id":"future-shell","name":"FutureShell","version":"1.0.0","shell-version":"99.0.0","entry":"main.js"}"#,
            r#"{"api":1}"#,
        );

        let entries = discover_plugins(&root);
        assert_eq!(entries.len(), 2);
        match &entries[0] {
            DiscoveredEntry::Incompatible { reason, .. } => {
                assert!(
                    reason.contains('2'),
                    "expected API v2 incompatibility reason, got `{reason}`"
                );
            }
            other => panic!("expected Incompatible for api v2, got {other:?}"),
        }
        match &entries[1] {
            DiscoveredEntry::Incompatible { reason, .. } => {
                assert!(
                    reason.contains("99.0.0"),
                    "expected shell version incompatibility reason, got `{reason}`"
                );
            }
            other => panic!("expected Incompatible for shell-version, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_path_traversal_and_duplicate_ids() {
        let root = temp_plugins_root("escape-dup");
        write_sample_plugin(
            &root.join("a-first"),
            r#"{"id":"dup","name":"First","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1}"#,
        );
        write_sample_plugin(
            &root.join("b-second"),
            r#"{"id":"dup","name":"Second","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1}"#,
        );
        write_sample_plugin(
            &root.join("c-escape"),
            r#"{"id":"esc","name":"Escape","version":"0.1.0","shell-version":"0.8.1","entry":"../outside.js"}"#,
            r#"{"api":1}"#,
        );

        let entries = discover_plugins(&root);
        assert_eq!(entries.len(), 3);
        assert!(matches!(entries[0], DiscoveredEntry::Valid(_)));
        assert!(matches!(entries[1], DiscoveredEntry::Invalid { .. }));
        assert!(matches!(entries[2], DiscoveredEntry::Invalid { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn capability_intersection_enforces_user_denials() {
        let req = RequestedCapabilities {
            storage: true,
            clipboard_read: true,
            read_roots: vec!["${dataDir}/cache".to_owned()],
            network_hosts: vec!["api.example.com".to_owned()],
            ..Default::default()
        };
        let mut granted = req.to_granted_all();
        granted.storage = false;
        granted.clipboard_read = false;
        granted.network_hosts.clear();

        let plugin_dir = Path::new("/tmp/plug");
        let data_dir = Path::new("/tmp/data");
        let caps = req.build_shell_capabilities(&granted, plugin_dir, data_dir);
        let debug = format!("{caps:?}");
        assert!(debug.contains("storage: false"), "unexpected: {debug}");
        assert!(
            debug.contains("clipboard_read: false"),
            "unexpected: {debug}"
        );
        assert!(debug.contains("/tmp/data/cache"), "unexpected: {debug}");
        assert!(!debug.contains("api.example.com"), "unexpected: {debug}");
    }

    #[test]
    fn rejects_invalid_command_slots_and_incompatible_format_api_version() {
        let root = temp_plugins_root("slice2-manifest");
        write_sample_plugin(
            &root.join("bad-menu"),
            r#"{"id":"bad-menu","name":"BadMenu","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"commands":[{"id":"c1","title":"Hi","menu":"unknown.slot"}]}"#,
        );
        write_sample_plugin(
            &root.join("bad-when"),
            r#"{"id":"bad-when","name":"BadWhen","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"commands":[{"id":"c1","title":"Hi","when":"bogus"}]}"#,
        );
        write_sample_plugin(
            &root.join("old-fmt"),
            r#"{"id":"old-fmt","name":"OldFmt","version":"0.1.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"formats":[{"id":"fmt","api_version":99,"name":"Fmt","extensions":["fmt"],"export":true}]}"#,
        );

        let entries = discover_plugins(&root);
        assert_eq!(entries.len(), 3);
        assert!(matches!(entries[0], DiscoveredEntry::Invalid { .. }));
        assert!(matches!(entries[1], DiscoveredEntry::Invalid { .. }));
        assert!(matches!(entries[2], DiscoveredEntry::Incompatible { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validates_driver_declarations_and_rejects_icon_escape_or_non_relational() {
        let root = temp_plugins_root("drivers");
        let outside = root.join("outside.svg");
        std::fs::write(&outside, "<svg/>").unwrap();

        let valid_dir = root.join("a-valid");
        std::fs::create_dir_all(valid_dir.join("icons")).unwrap();
        std::fs::write(valid_dir.join("icons/ch.svg"), "<svg/>").unwrap();
        write_sample_plugin(
            &valid_dir,
            r#"{"id":"com.example.ch","name":"CH","version":"1.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"drivers":[{"id":"clickhouse","name":"ClickHouse","family":"relational","icon":"icons/ch.svg","default_port":8123,"supports_network":true,"supports_ssl":true,"fields":["host","port","user","password","database"]}]}"#,
        );

        let escape_dir = root.join("b-icon-escape");
        write_sample_plugin(
            &escape_dir,
            r#"{"id":"com.example.esc","name":"Esc","version":"1.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"drivers":[{"id":"bad","name":"Bad","icon":"../outside.svg"}]}"#,
        );

        let non_rel_dir = root.join("c-non-rel");
        write_sample_plugin(
            &non_rel_dir,
            r#"{"id":"com.example.doc","name":"Doc","version":"1.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"drivers":[{"id":"doc","name":"Doc","family":"document"}]}"#,
        );

        let bad_field_dir = root.join("d-bad-field");
        write_sample_plugin(
            &bad_field_dir,
            r#"{"id":"com.example.fld","name":"Fld","version":"1.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            r#"{"api":1,"drivers":[{"id":"fld","name":"Fld","fields":["host","secret_key"]}]}"#,
        );

        let entries = discover_plugins(&root);
        assert_eq!(entries.len(), 4);
        match &entries[0] {
            DiscoveredEntry::Valid(v) => {
                assert_eq!(v.drivers.len(), 1);
                assert_eq!(v.drivers[0].id, "clickhouse");
                assert_eq!(v.drivers[0].default_port, Some(8123));
            }
            other => panic!("expected Valid driver plugin, got {other:?}"),
        }
        assert!(matches!(entries[1], DiscoveredEntry::Invalid { .. }));
        assert!(matches!(entries[2], DiscoveredEntry::Invalid { .. }));
        assert!(matches!(entries[3], DiscoveredEntry::Invalid { .. }));
        let _ = std::fs::remove_dir_all(&root);
    }
}
