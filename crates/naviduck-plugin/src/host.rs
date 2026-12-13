//! Global plugin host state machine: discovery, authorization, command registration, and lifecycle.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, SharedString, Window,
};
use naviduck_app_state::actions::{OpenPluginPanel, RunPluginCommand};
use naviduck_app_state::registry::{
    CellFormatterRegistry, CommandGroup, CommandInfo, CommandRegistry, CommandTarget, CommandTitle,
    CommandWhen, CompiledCellFormatter, FormatEntry, FormatRegistry, PanelRegistry,
    PluginPanelMeta, Source,
};
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::Driver;
use naviduck_model::paths;
use naviduck_model::plugins::{
    GrantedCapabilities, PluginCommandDecl, PluginPermission, PluginsFile, SUPPORTED_PLUGIN_API,
    SavedPluginState,
};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{ConnState, Sessions};
use rust_i18n::t;

use crate::bridge::PluginBridge;
use crate::drivers::JsDriver;
use crate::formats::PluginTransferFormat;
use crate::manifest::{DiscoveredEntry, ValidatedPlugin, discover_plugins, load_driver_icon_bytes};
use crate::panel::{
    dehydrate_panels_for_plugin, hydrate_panels_for_plugin, notify_all_plugin_panels,
    register_discovered_plugin_panels, register_panel_builder,
};
use crate::runtime::{HostBridgeLog, PluginInstance, PluginNotification, PluginResponse};
use crate::shortcuts::{remove_plugin_key_bindings, reserved_shortcuts, try_bind_plugin_shortcut};

/// Lifecycle state of one discovered plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    Disabled,
    Invalid(String),
    Incompatible(String),
    NeedsAuthorization,
    Active,
    /// Enabled in `plugins.json`, temporarily unloaded on macOS while all main windows are closed.
    Paused,
    Failed(String),
}

/// UI-ready state for one discovered plugin entry.
#[derive(Clone, Debug)]
pub struct PluginRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    pub validated: Option<ValidatedPlugin>,
    pub status: PluginStatus,
    pub enabled_in_prefs: bool,
    pub saved_hash: Option<String>,
    pub granted_capabilities: GrantedCapabilities,
    pub granted_permissions: Vec<PluginPermission>,
    pub last_error: Option<String>,
    pub shortcut_warnings: Vec<String>,
    pub registered_commands: Vec<String>,
    pub registered_formats: Vec<String>,
    pub registered_formatters: Vec<String>,
    pub registered_drivers: Vec<String>,
    pub registered_panels: Vec<String>,
}

impl PluginRecord {
    /// True when the user has already approved the plugin's exact manifest hash.
    pub fn has_current_authorization(&self) -> bool {
        let (Some(v), Some(hash)) = (&self.validated, &self.saved_hash) else {
            return false;
        };
        !hash.is_empty() && hash == &v.manifest_hash
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status, PluginStatus::Active)
    }
}

struct GlobalPluginHost(Entity<PluginHost>);
impl Global for GlobalPluginHost {}

/// Central coordinator for plugin discovery, authorization, QuickJS runtimes, and commands.
pub struct PluginHost {
    config_dir: PathBuf,
    state_file: PluginsFile,
    records: Vec<PluginRecord>,
    instances: BTreeMap<String, PluginInstance>,
    main_windows: Vec<AnyWindowHandle>,
    active_window: Option<AnyWindowHandle>,
    bridge_log: Arc<Mutex<HostBridgeLog>>,
}

impl PluginHost {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalPluginHost>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalPluginHost>().map(|g| g.0.clone())
    }

    pub fn init(cx: &mut App) {
        Self::init_in(paths::config_dir(), cx);
    }

    pub fn init_in(config_dir: PathBuf, cx: &mut App) {
        if let Some(existing) = Self::try_global(cx) {
            existing.update(cx, |host, cx| {
                host.config_dir = config_dir;
                host.state_file = PluginsFile::load_from(&host.config_dir);
                host.refresh_discovery(None, cx);
            });
            return;
        }
        let state_file = PluginsFile::load_from(&config_dir);
        let entity = cx.new(|_| Self {
            config_dir,
            state_file,
            records: Vec::new(),
            instances: BTreeMap::new(),
            main_windows: Vec::new(),
            active_window: None,
            bridge_log: Arc::new(Mutex::new(HostBridgeLog::default())),
        });
        cx.set_global(GlobalPluginHost(entity.clone()));
        entity.update(cx, |host, cx| host.refresh_discovery(None, cx));
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.config_dir.join("plugins")
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn records(&self) -> &[PluginRecord] {
        &self.records
    }

    pub fn record(&self, plugin_id: &str) -> Option<&PluginRecord> {
        self.records.iter().find(|r| r.id == plugin_id)
    }

    pub fn notifications(&self) -> Vec<PluginNotification> {
        self.bridge_log
            .lock()
            .map(|g| g.notifications.clone())
            .unwrap_or_default()
    }

    pub fn responses(&self) -> Vec<PluginResponse> {
        self.bridge_log
            .lock()
            .map(|g| g.responses.clone())
            .unwrap_or_default()
    }

    /// Mounts the JS panel view for `plugin_id` if active, or returns `Ok(None)` when inactive.
    pub(crate) fn mount_panel_view(
        &self,
        plugin_id: &str,
        entry: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Option<Entity<gpui_shell::ScriptView>>, String> {
        let Some(instance) = self.instances.get(plugin_id) else {
            return Ok(None);
        };
        instance.mount_panel(entry, window, cx).map(Some)
    }

    /// Registers a main window with the host and activates any enabled/paused plugins on it.
    /// Re-attaching an already-known window never reloads active plugins.
    pub fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prune_closed_windows(cx);
        let handle = window.window_handle();
        if !self.main_windows.contains(&handle) {
            self.main_windows.push(handle);
        }
        self.active_window = Some(handle);
        self.activate_pending_on_window(window, cx);
        cx.notify();
    }

    /// Removes a closing main window. If other main windows remain open, migrates active runtimes
    /// only if they were anchored to the closing window; if the last main window closed (macOS),
    /// pauses enabled plugins and unloads their JS runtimes cleanly.
    pub fn detach_window(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        self.main_windows.retain(|h| *h != handle);
        let fallback = self.main_windows.last().copied();
        if self.active_window == Some(handle) {
            self.active_window = fallback;
        }

        let affected_ids: Vec<String> = self
            .instances
            .iter()
            .filter(|(_, inst)| inst.window_handle == handle)
            .map(|(id, _)| id.clone())
            .collect();

        if affected_ids.is_empty() {
            return;
        }

        for id in &affected_ids {
            self.unload_runtime_and_commands(id, cx);
        }

        if let Some(next_handle) = self.active_window {
            let ids_to_restore = affected_ids;
            cx.defer(move |cx| {
                if let Some(host) = Self::try_global(cx) {
                    let _ = next_handle.update(cx, |_, window, cx| {
                        host.update(cx, |this, cx| {
                            for id in &ids_to_restore {
                                this.activate_one(id, window, cx);
                            }
                            cx.notify();
                        });
                    });
                }
            });
        } else {
            for record in &mut self.records {
                if record.enabled_in_prefs && record.has_current_authorization() {
                    record.status = PluginStatus::Paused;
                }
            }
            cx.notify();
        }
    }

    /// Re-scans `<config_dir>/plugins/` while keeping any already-active plugin alive if its
    /// manifest hash and enabled status are unchanged.
    pub fn refresh_discovery(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let discovered = discover_plugins(&self.plugins_dir());
        let mut next_records = Vec::with_capacity(discovered.len());
        let mut surviving_valid = HashSet::new();

        for entry in discovered {
            match entry {
                DiscoveredEntry::Invalid {
                    fallback_id,
                    name,
                    version,
                    dir,
                    reason,
                } => {
                    self.unload_runtime_and_commands(&fallback_id, cx);
                    let saved = self.state_file.plugins.get(&fallback_id).cloned();
                    next_records.push(PluginRecord {
                        id: fallback_id,
                        name,
                        version,
                        dir,
                        validated: None,
                        status: PluginStatus::Invalid(reason.clone()),
                        enabled_in_prefs: saved.as_ref().is_some_and(|s| s.enabled),
                        saved_hash: saved.as_ref().map(|s| s.manifest_hash.clone()),
                        granted_capabilities: saved
                            .as_ref()
                            .map(|s| s.granted_capabilities.clone())
                            .unwrap_or_default(),
                        granted_permissions: saved
                            .as_ref()
                            .map(|s| s.granted_permissions.clone())
                            .unwrap_or_default(),
                        last_error: Some(reason),
                        shortcut_warnings: Vec::new(),
                        registered_commands: Vec::new(),
                        registered_formats: Vec::new(),
                        registered_formatters: Vec::new(),
                        registered_drivers: Vec::new(),
                        registered_panels: Vec::new(),
                    });
                }
                DiscoveredEntry::Incompatible {
                    fallback_id,
                    name,
                    version,
                    dir,
                    reason,
                } => {
                    self.unload_runtime_and_commands(&fallback_id, cx);
                    let saved = self.state_file.plugins.get(&fallback_id).cloned();
                    next_records.push(PluginRecord {
                        id: fallback_id,
                        name,
                        version,
                        dir,
                        validated: None,
                        status: PluginStatus::Incompatible(reason.clone()),
                        enabled_in_prefs: saved.as_ref().is_some_and(|s| s.enabled),
                        saved_hash: saved.as_ref().map(|s| s.manifest_hash.clone()),
                        granted_capabilities: saved
                            .as_ref()
                            .map(|s| s.granted_capabilities.clone())
                            .unwrap_or_default(),
                        granted_permissions: saved
                            .as_ref()
                            .map(|s| s.granted_permissions.clone())
                            .unwrap_or_default(),
                        last_error: Some(reason),
                        shortcut_warnings: Vec::new(),
                        registered_commands: Vec::new(),
                        registered_formats: Vec::new(),
                        registered_formatters: Vec::new(),
                        registered_drivers: Vec::new(),
                        registered_panels: Vec::new(),
                    });
                }
                DiscoveredEntry::Valid(validated) => {
                    let id = validated.id.clone();
                    let panel_ids: Vec<String> =
                        validated.panels.iter().map(|p| p.id.clone()).collect();
                    register_discovered_plugin_panels(&id, &panel_ids, cx);
                    surviving_valid.insert(id.clone());
                    let saved = self.state_file.plugins.get(&id).cloned();
                    let prev_record = self.records.iter().find(|r| r.id == id);

                    let enabled = saved.as_ref().is_some_and(|s| s.enabled);
                    let hash_matches = saved.as_ref().is_some_and(|s| {
                        !s.manifest_hash.is_empty() && s.manifest_hash == validated.manifest_hash
                    });

                    // Preserve already-active runtime when opening Preferences or refreshing unchanged plugins.
                    let already_running = self.instances.contains_key(&id)
                        && prev_record.is_some_and(|r| {
                            r.validated
                                .as_ref()
                                .is_some_and(|pv| pv.manifest_hash == validated.manifest_hash)
                        });

                    if already_running && enabled && hash_matches {
                        let prev = prev_record.expect("checked above");
                        next_records.push(PluginRecord {
                            id,
                            name: validated.name.clone(),
                            version: validated.version.clone(),
                            dir: validated.dir.clone(),
                            validated: Some(*validated),
                            status: prev.status.clone(),
                            enabled_in_prefs: true,
                            saved_hash: saved.as_ref().map(|s| s.manifest_hash.clone()),
                            granted_capabilities: saved
                                .as_ref()
                                .map(|s| s.granted_capabilities.clone())
                                .unwrap_or_default(),
                            granted_permissions: saved
                                .as_ref()
                                .map(|s| s.granted_permissions.clone())
                                .unwrap_or_default(),
                            last_error: saved.as_ref().and_then(|s| s.last_error.clone()),
                            shortcut_warnings: prev.shortcut_warnings.clone(),
                            registered_commands: prev.registered_commands.clone(),
                            registered_formats: prev.registered_formats.clone(),
                            registered_formatters: prev.registered_formatters.clone(),
                            registered_drivers: prev.registered_drivers.clone(),
                            registered_panels: prev.registered_panels.clone(),
                        });
                        continue;
                    }

                    self.unload_runtime_and_commands(&id, cx);

                    let status = if !enabled {
                        PluginStatus::Disabled
                    } else if !hash_matches {
                        PluginStatus::NeedsAuthorization
                    } else {
                        PluginStatus::Paused
                    };

                    next_records.push(PluginRecord {
                        id,
                        name: validated.name.clone(),
                        version: validated.version.clone(),
                        dir: validated.dir.clone(),
                        validated: Some(*validated),
                        status,
                        enabled_in_prefs: enabled,
                        saved_hash: saved.as_ref().map(|s| s.manifest_hash.clone()),
                        granted_capabilities: saved
                            .as_ref()
                            .map(|s| s.granted_capabilities.clone())
                            .unwrap_or_default(),
                        granted_permissions: saved
                            .as_ref()
                            .map(|s| s.granted_permissions.clone())
                            .unwrap_or_default(),
                        last_error: saved.as_ref().and_then(|s| s.last_error.clone()),
                        shortcut_warnings: Vec::new(),
                        registered_commands: Vec::new(),
                        registered_formats: Vec::new(),
                        registered_formatters: Vec::new(),
                        registered_drivers: Vec::new(),
                        registered_panels: Vec::new(),
                    });
                }
            }
        }

        let stale_running: Vec<String> = self
            .instances
            .keys()
            .filter(|id| !surviving_valid.contains(*id))
            .cloned()
            .collect();
        for id in stale_running {
            self.unload_runtime_and_commands(&id, cx);
        }

        self.records = next_records;
        notify_all_plugin_panels(cx);

        if let Some(win) = window
            && self.main_windows.contains(&win.window_handle())
        {
            self.activate_pending_on_window(win, cx);
        } else if let Some(handle) = self.active_window {
            cx.defer(move |cx| {
                if let Some(host) = Self::try_global(cx) {
                    let _ = handle.update(cx, |_, window, cx| {
                        host.update(cx, |this, cx| this.activate_pending_on_window(window, cx));
                    });
                }
            });
        }
        cx.notify();
    }

    fn activate_pending_on_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending_ids: Vec<String> = self
            .records
            .iter()
            .filter(|r| {
                r.enabled_in_prefs
                    && r.has_current_authorization()
                    && !self.instances.contains_key(&r.id)
                    && matches!(r.status, PluginStatus::Paused | PluginStatus::Failed(_))
            })
            .map(|r| r.id.clone())
            .collect();

        for id in pending_ids {
            self.activate_one(&id, window, cx);
        }
    }

    fn activate_one(&mut self, plugin_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.records.iter().position(|r| r.id == plugin_id) else {
            return;
        };
        let Some(validated) = self.records[idx].validated.clone() else {
            return;
        };
        let granted = self.records[idx].granted_capabilities.clone();
        let granted_perms = self.records[idx].granted_permissions.clone();
        let data_dir = self.config_dir.join("plugin-data").join(&validated.id);

        self.unload_runtime_and_commands(plugin_id, cx);

        let instance = match PluginInstance::start(
            &validated,
            &granted,
            &granted_perms,
            &data_dir,
            window,
            cx,
            self.bridge_log.clone(),
        ) {
            Ok(inst) => inst,
            Err(err) => {
                self.records[idx].status = PluginStatus::Failed(err.clone());
                self.records[idx].last_error = Some(err.clone());
                self.records[idx].shortcut_warnings.clear();
                self.records[idx].registered_commands.clear();
                self.records[idx].registered_formats.clear();
                self.records[idx].registered_formatters.clear();
                self.records[idx].registered_drivers.clear();
                self.records[idx].registered_panels.clear();
                notify_all_plugin_panels(cx);
                self.set_saved_error(plugin_id, Some(err));
                let _ = self.state_file.save_to(&self.config_dir);
                return;
            }
        };

        let bridge = instance.bridge();
        let (registered, mut warnings) = self.register_plugin_commands(&validated, cx);
        let (registered_formats, format_warnings) =
            self.register_plugin_formats(&validated, bridge.clone(), cx);
        warnings.extend(format_warnings);
        let (registered_formatters, fmt_warnings) = self.register_plugin_formatters(&validated, cx);
        warnings.extend(fmt_warnings);
        let (registered_drivers, drv_warnings) =
            self.register_plugin_drivers(&validated, bridge, cx);
        warnings.extend(drv_warnings);
        let (registered_panels, panel_warnings) = self.register_plugin_panels(&validated, cx);
        warnings.extend(panel_warnings);

        hydrate_panels_for_plugin(plugin_id, &instance, window, cx);
        self.instances.insert(plugin_id.to_owned(), instance);

        self.records[idx].status = PluginStatus::Active;
        self.records[idx].last_error = None;
        self.records[idx].shortcut_warnings = warnings;
        self.records[idx].registered_commands = registered;
        self.records[idx].registered_formats = registered_formats;
        self.records[idx].registered_formatters = registered_formatters;
        self.records[idx].registered_drivers = registered_drivers;
        self.records[idx].registered_panels = registered_panels;
        self.set_saved_error(plugin_id, None);
        let _ = self.state_file.save_to(&self.config_dir);
    }

    fn register_plugin_commands(
        &self,
        plugin: &ValidatedPlugin,
        cx: &mut App,
    ) -> (Vec<String>, Vec<String>) {
        let mut reserved = reserved_shortcuts(Some(&plugin.id), cx);
        let mut registered_ids = Vec::new();
        let mut warnings = Vec::new();

        for cmd in &plugin.commands {
            let full_id = format!("{}/{}", plugin.id, cmd.id);
            let mut active_shortcut = None;

            if let Some(raw_shortcut) = cmd
                .shortcut
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                match try_bind_plugin_shortcut(&plugin.id, &cmd.id, raw_shortcut, &mut reserved, cx)
                {
                    Ok(true) => {
                        active_shortcut = Some(SharedString::from(raw_shortcut.to_owned()));
                    }
                    Ok(false) => {
                        warnings.push(
                            t!(
                                "plugin.warning.shortcut_conflict",
                                command = cmd.id,
                                shortcut = raw_shortcut
                            )
                            .into_owned(),
                        );
                    }
                    Err(err) => {
                        warnings.push(
                            t!(
                                "plugin.warning.shortcut_invalid",
                                command = cmd.id,
                                reason = err
                            )
                            .into_owned(),
                        );
                    }
                }
            }

            let info = build_command_info(plugin, cmd, active_shortcut);
            if !cx.has_global::<CommandRegistry>() {
                continue;
            }
            let registry = cx.global_mut::<CommandRegistry>();
            match registry.register(
                SharedString::from(full_id.clone()),
                Source::Plugin(SharedString::from(plugin.id.clone())),
                info,
            ) {
                Ok(()) => registered_ids.push(full_id),
                Err(err) => {
                    warnings.push(format!("{full_id}: {err}"));
                }
            }
        }

        (registered_ids, warnings)
    }

    fn register_plugin_formats(
        &self,
        plugin: &ValidatedPlugin,
        bridge: PluginBridge,
        cx: &mut App,
    ) -> (Vec<String>, Vec<String>) {
        let mut registered_ids = Vec::new();
        let mut warnings = Vec::new();
        if !cx.has_global::<FormatRegistry>() {
            return (registered_ids, warnings);
        }

        let registry = cx.global_mut::<FormatRegistry>();
        for decl in &plugin.formats {
            let req_api = decl.api_version.unwrap_or(plugin.api_version);
            if req_api != SUPPORTED_PLUGIN_API {
                warnings.push(
                    t!(
                        "plugin.error.format_api_version",
                        format = decl.id,
                        required = req_api,
                        supported = SUPPORTED_PLUGIN_API
                    )
                    .into_owned(),
                );
                continue;
            }
            let full_id = format!("{}/{}", plugin.id, decl.id);
            let adapter = PluginTransferFormat::from_decl(&plugin.id, decl, bridge.clone());
            match registry.register(
                SharedString::from(full_id.clone()),
                Source::Plugin(SharedString::from(plugin.id.clone())),
                FormatEntry::new(adapter),
            ) {
                Ok(()) => registered_ids.push(full_id),
                Err(err) => {
                    warnings.push(
                        t!(
                            "plugin.warning.format_conflict",
                            format = full_id,
                            reason = err.to_string()
                        )
                        .into_owned(),
                    );
                }
            }
        }

        (registered_ids, warnings)
    }

    fn register_plugin_formatters(
        &self,
        plugin: &ValidatedPlugin,
        cx: &mut App,
    ) -> (Vec<String>, Vec<String>) {
        let mut registered_ids = Vec::new();
        let mut warnings = Vec::new();
        if !cx.has_global::<CellFormatterRegistry>() {
            return (registered_ids, warnings);
        }

        let source = Source::Plugin(SharedString::from(plugin.id.clone()));
        let registry = cx.global_mut::<CellFormatterRegistry>();
        for decl in &plugin.cell_formatters {
            let full_id = format!("{}/{}", plugin.id, decl.id);
            match CompiledCellFormatter::compile(&plugin.id, decl) {
                Ok(compiled) => match registry.register(source.clone(), compiled) {
                    Ok(()) => registered_ids.push(full_id),
                    Err(err) => {
                        let msg = t!(
                            "plugin.warning.formatter_skipped",
                            formatter = full_id.as_str(),
                            reason = err.to_string()
                        )
                        .into_owned();
                        tracing::warn!("{msg}");
                        warnings.push(msg);
                    }
                },
                Err(err) => {
                    let msg = t!(
                        "plugin.warning.formatter_skipped",
                        formatter = full_id.as_str(),
                        reason = err.to_string()
                    )
                    .into_owned();
                    tracing::warn!("{msg}");
                    warnings.push(msg);
                }
            }
        }

        (registered_ids, warnings)
    }

    fn register_plugin_drivers(
        &self,
        plugin: &ValidatedPlugin,
        bridge: PluginBridge,
        cx: &mut App,
    ) -> (Vec<String>, Vec<String>) {
        let mut registered_ids = Vec::new();
        let mut warnings = Vec::new();
        if plugin.drivers.is_empty() || !cx.has_global::<DriverRegistry>() {
            return (registered_ids, warnings);
        }

        let source = Source::Plugin(SharedString::from(plugin.id.clone()));
        for decl in &plugin.drivers {
            let full_id = format!("{}/{}", plugin.id, decl.id);
            let icon_uri = match decl.icon.as_deref() {
                Some(rel) => match load_driver_icon_bytes(&plugin.dir, rel) {
                    Ok(bytes) => {
                        match naviduck_ui::assets::register_plugin_asset(&plugin.id, rel, bytes) {
                            Some(uri) => Cow::Owned(uri),
                            None => Cow::Borrowed("icons/db/plugin.svg"),
                        }
                    }
                    Err(err) => {
                        let msg = t!(
                            "plugin.warning.driver_icon_skipped",
                            driver = full_id.as_str(),
                            reason = err
                        )
                        .into_owned();
                        tracing::warn!("{msg}");
                        warnings.push(msg);
                        Cow::Borrowed("icons/db/plugin.svg")
                    }
                },
                None => Cow::Borrowed("icons/db/plugin.svg"),
            };

            let driver: Arc<dyn Driver> = Arc::new(JsDriver::from_decl(
                &plugin.id,
                decl,
                icon_uri,
                bridge.clone(),
            ));
            match cx.global_mut::<DriverRegistry>().0.register(
                SharedString::from(full_id.clone()),
                source.clone(),
                driver,
            ) {
                Ok(()) => registered_ids.push(full_id),
                Err(err) => {
                    let msg = t!(
                        "plugin.warning.driver_conflict",
                        driver = full_id.as_str(),
                        reason = err.to_string()
                    )
                    .into_owned();
                    tracing::warn!("{msg}");
                    warnings.push(msg);
                }
            }
        }

        (registered_ids, warnings)
    }

    fn register_plugin_panels(
        &self,
        plugin: &ValidatedPlugin,
        cx: &mut App,
    ) -> (Vec<String>, Vec<String>) {
        let mut registered_keys = Vec::new();
        let mut warnings = Vec::new();
        if plugin.panels.is_empty() {
            return (registered_keys, warnings);
        }

        let source = Source::Plugin(SharedString::from(plugin.id.clone()));
        for decl in &plugin.panels {
            let meta = PluginPanelMeta::from_decl(&plugin.id, decl);
            let panel_key = meta.key.clone();
            register_panel_builder(&panel_key, cx);

            if cx.has_global::<PanelRegistry>() {
                match cx
                    .global_mut::<PanelRegistry>()
                    .register(source.clone(), meta.clone())
                {
                    Ok(()) => registered_keys.push(panel_key.to_string()),
                    Err(err) => {
                        let msg = t!(
                            "plugin.warning.panel_conflict",
                            panel = panel_key.as_ref(),
                            reason = err.to_string()
                        )
                        .into_owned();
                        tracing::warn!("{msg}");
                        warnings.push(msg);
                        continue;
                    }
                }
            }

            if cx.has_global::<CommandRegistry>() {
                let cmd_id = SharedString::from(format!("{}/panel.{}", plugin.id, decl.id));
                let cmd_info = build_panel_command_info(plugin, &meta);
                let _ =
                    cx.global_mut::<CommandRegistry>()
                        .register(cmd_id, source.clone(), cmd_info);
            }
        }

        (registered_keys, warnings)
    }

    fn unload_runtime_and_commands(&mut self, plugin_id: &str, cx: &mut App) {
        // Close any active or opening connections backed by this plugin's JS drivers first so
        // open viewers/editors/catalogs retire cleanly before shutting down the VM bridge.
        let driver_prefix = format!("{plugin_id}/");
        if let Some(sessions_entity) = Sessions::try_global(cx) {
            let mut conn_ids = Vec::new();
            if let Some(store) = ConnectionStore::try_global(cx) {
                for conn in store.read(cx).connections() {
                    if conn.driver.starts_with(&driver_prefix)
                        && !matches!(sessions_entity.read(cx).state(&conn.id), ConnState::Closed)
                    {
                        conn_ids.push(conn.id.clone());
                    }
                }
            }
            if !conn_ids.is_empty() {
                sessions_entity.update(cx, |sessions, cx| {
                    for id in conn_ids {
                        sessions.close(&id, cx);
                    }
                });
            }
        }

        // Drop live `ScriptView` instances BEFORE shutting down `PluginInstance` / `ShellRuntime`.
        dehydrate_panels_for_plugin(plugin_id, cx);
        if let Some(instance) = self.instances.remove(plugin_id) {
            instance.shutdown();
        }
        let source = Source::Plugin(SharedString::from(plugin_id.to_owned()));
        if cx.has_global::<CommandRegistry>() {
            cx.global_mut::<CommandRegistry>()
                .unregister_source(&source);
        }
        if cx.has_global::<FormatRegistry>() {
            cx.global_mut::<FormatRegistry>().unregister_source(&source);
        }
        if cx.has_global::<CellFormatterRegistry>() {
            cx.global_mut::<CellFormatterRegistry>()
                .unregister_source(&source);
        }
        if cx.has_global::<DriverRegistry>() {
            cx.global_mut::<DriverRegistry>()
                .0
                .unregister_source(&source);
        }
        if cx.has_global::<PanelRegistry>() {
            cx.global_mut::<PanelRegistry>().unregister_source(&source);
        }
        naviduck_ui::assets::unregister_plugin_assets(plugin_id);
        remove_plugin_key_bindings(plugin_id, cx);
        if let Some(record) = self.records.iter_mut().find(|r| r.id == plugin_id) {
            record.registered_commands.clear();
            record.registered_formats.clear();
            record.registered_formatters.clear();
            record.registered_drivers.clear();
            record.registered_panels.clear();
            record.shortcut_warnings.clear();
        }
        notify_all_plugin_panels(cx);
    }

    /// Attempts to enable `plugin_id`. Returns `Ok(true)` if activated or queued immediately,
    /// or `Ok(false)` if the caller must prompt the authorization dialog first.
    pub fn try_enable_without_prompt(
        &mut self,
        plugin_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(record) = self.records.iter().find(|r| r.id == plugin_id) else {
            return Err(format!("unknown plugin `{plugin_id}`"));
        };
        if record.validated.is_none() {
            return Err(record
                .last_error
                .clone()
                .unwrap_or_else(|| "plugin manifest is invalid".to_owned()));
        }
        if !record.has_current_authorization() {
            return Ok(false);
        }

        let state = self
            .state_file
            .plugins
            .entry(plugin_id.to_owned())
            .or_default();
        state.enabled = true;
        state.last_error = None;
        let _ = self.state_file.save_to(&self.config_dir);

        if let Some(record) = self.records.iter_mut().find(|r| r.id == plugin_id) {
            record.enabled_in_prefs = true;
            record.status = PluginStatus::Paused;
        }
        self.activate_after_state_change(plugin_id, window, cx);
        cx.notify();
        Ok(true)
    }

    /// Saves explicit per-item grants, marks the plugin enabled, and mounts/reloads its runtime so
    /// frozen `gpui-shell::Capabilities` reflect the new grant set.
    pub fn authorize_and_enable(
        &mut self,
        plugin_id: &str,
        granted_capabilities: GrantedCapabilities,
        granted_permissions: Vec<PluginPermission>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(record) = self.records.iter().find(|r| r.id == plugin_id) else {
            return Err(format!("unknown plugin `{plugin_id}`"));
        };
        let Some(validated) = record.validated.clone() else {
            return Err(record
                .last_error
                .clone()
                .unwrap_or_else(|| "plugin manifest is invalid".to_owned()));
        };

        let saved = SavedPluginState {
            enabled: true,
            manifest_hash: validated.manifest_hash.clone(),
            granted_capabilities: granted_capabilities.clone(),
            granted_permissions: granted_permissions.clone(),
            last_error: None,
        };
        self.state_file.plugins.insert(plugin_id.to_owned(), saved);
        let _ = self.state_file.save_to(&self.config_dir);

        if let Some(record) = self.records.iter_mut().find(|r| r.id == plugin_id) {
            record.enabled_in_prefs = true;
            record.saved_hash = Some(validated.manifest_hash);
            record.granted_capabilities = granted_capabilities;
            record.granted_permissions = granted_permissions;
            record.last_error = None;
            record.status = PluginStatus::Paused;
        }

        self.unload_runtime_and_commands(plugin_id, cx);
        self.activate_after_state_change(plugin_id, window, cx);
        cx.notify();
        Ok(())
    }

    /// Updates saved permissions for an already-known plugin; if currently enabled/active, drains
    /// and reloads the plugin so the newly frozen grants take effect.
    pub fn update_permissions(
        &mut self,
        plugin_id: &str,
        granted_capabilities: GrantedCapabilities,
        granted_permissions: Vec<PluginPermission>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(record) = self.records.iter().find(|r| r.id == plugin_id) else {
            return Err(format!("unknown plugin `{plugin_id}`"));
        };
        let Some(validated) = record.validated.clone() else {
            return Err(record
                .last_error
                .clone()
                .unwrap_or_else(|| "plugin manifest is invalid".to_owned()));
        };
        let keep_enabled = record.enabled_in_prefs;

        let saved = SavedPluginState {
            enabled: keep_enabled,
            manifest_hash: validated.manifest_hash.clone(),
            granted_capabilities: granted_capabilities.clone(),
            granted_permissions: granted_permissions.clone(),
            last_error: None,
        };
        self.state_file.plugins.insert(plugin_id.to_owned(), saved);
        let _ = self.state_file.save_to(&self.config_dir);

        if let Some(record) = self.records.iter_mut().find(|r| r.id == plugin_id) {
            record.saved_hash = Some(validated.manifest_hash);
            record.granted_capabilities = granted_capabilities;
            record.granted_permissions = granted_permissions;
            record.last_error = None;
            record.status = if keep_enabled {
                PluginStatus::Paused
            } else {
                PluginStatus::Disabled
            };
        }

        self.unload_runtime_and_commands(plugin_id, cx);
        if keep_enabled {
            self.activate_after_state_change(plugin_id, window, cx);
        }
        cx.notify();
        Ok(())
    }

    /// Revokes all saved grants for `plugin_id`, disables it, and clears its runtime and commands.
    pub fn revoke_permissions(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        self.unload_runtime_and_commands(plugin_id, cx);

        self.state_file.plugins.insert(
            plugin_id.to_owned(),
            SavedPluginState {
                enabled: false,
                manifest_hash: String::new(),
                granted_capabilities: GrantedCapabilities::default(),
                granted_permissions: Vec::new(),
                last_error: None,
            },
        );
        let _ = self.state_file.save_to(&self.config_dir);

        if let Some(record) = self.records.iter_mut().find(|r| r.id == plugin_id) {
            record.enabled_in_prefs = false;
            record.saved_hash = None;
            record.granted_capabilities = GrantedCapabilities::default();
            record.granted_permissions.clear();
            record.last_error = None;
            if record.validated.is_some() {
                record.status = PluginStatus::Disabled;
            }
        }
        cx.notify();
    }

    /// Disables `plugin_id` while retaining its previously approved manifest grants so re-enabling
    /// remains one click until revoked or the manifest changes.
    pub fn disable_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        self.unload_runtime_and_commands(plugin_id, cx);

        let entry = self
            .state_file
            .plugins
            .entry(plugin_id.to_owned())
            .or_default();
        entry.enabled = false;
        let _ = self.state_file.save_to(&self.config_dir);

        if let Some(record) = self.records.iter_mut().find(|r| r.id == plugin_id) {
            record.enabled_in_prefs = false;
            if record.validated.is_some() {
                record.status = PluginStatus::Disabled;
            }
        }
        cx.notify();
    }

    /// Reloads one plugin from disk, draining any running instance and re-mounting if enabled and
    /// still authorized.
    pub fn reload_plugin(
        &mut self,
        plugin_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.unload_runtime_and_commands(plugin_id, cx);
        self.refresh_discovery(window, cx);
    }

    /// Dispatches a `RunPluginCommand` action to the active QuickJS runtime.
    pub fn dispatch_command(
        &mut self,
        plugin_id: &str,
        command_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let Some(instance) = self.instances.get_mut(plugin_id) else {
            return Err(format!("plugin `{plugin_id}` is not active"));
        };
        if let Some(err) = instance.current_error(cx) {
            self.mark_runtime_failed(plugin_id, err.clone(), cx);
            return Err(err);
        }
        match instance.send_command(command_id) {
            Ok(req_id) => Ok(req_id),
            Err(err) => {
                self.mark_runtime_failed(plugin_id, err.clone(), cx);
                Err(err)
            }
        }
    }

    /// Shuts down every active plugin runtime cleanly (used on `on_app_quit`).
    pub fn shutdown_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.instances.keys().cloned().collect();
        for id in ids {
            self.unload_runtime_and_commands(&id, cx);
        }
        cx.notify();
    }

    fn prune_closed_windows(&mut self, cx: &App) {
        let open = cx.windows();
        self.main_windows.retain(|h| open.contains(h));
        if self
            .active_window
            .is_some_and(|active| !self.main_windows.contains(&active))
        {
            self.active_window = self.main_windows.last().copied();
        }
    }

    fn activate_after_state_change(
        &mut self,
        plugin_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.prune_closed_windows(cx);
        if let Some(win) = window
            && self.main_windows.contains(&win.window_handle())
        {
            self.activate_one(plugin_id, win, cx);
            return;
        }
        if let Some(handle) = self.active_window {
            let pid = plugin_id.to_owned();
            cx.defer(move |cx| {
                if let Some(host) = Self::try_global(cx) {
                    let _ = handle.update(cx, |_, window, cx| {
                        host.update(cx, |this, cx| {
                            this.activate_one(&pid, window, cx);
                            cx.notify();
                        });
                    });
                }
            });
        }
    }

    fn mark_runtime_failed(&mut self, plugin_id: &str, err: String, cx: &mut Context<Self>) {
        self.unload_runtime_and_commands(plugin_id, cx);
        if let Some(record) = self.records.iter_mut().find(|r| r.id == plugin_id) {
            record.status = PluginStatus::Failed(err.clone());
            record.last_error = Some(err.clone());
        }
        self.set_saved_error(plugin_id, Some(err));
        let _ = self.state_file.save_to(&self.config_dir);
        cx.notify();
    }

    fn set_saved_error(&mut self, plugin_id: &str, error: Option<String>) {
        let entry = self
            .state_file
            .plugins
            .entry(plugin_id.to_owned())
            .or_default();
        entry.last_error = error;
    }
}

fn build_panel_command_info(plugin: &ValidatedPlugin, meta: &PluginPanelMeta) -> CommandInfo {
    let mut localized = BTreeMap::new();
    for (k, v) in &meta.titles {
        if !v.trim().is_empty() {
            localized.insert(
                k.clone(),
                SharedString::from(
                    t!("plugin.panel.command_title", title = v.as_str()).into_owned(),
                ),
            );
        }
    }
    if let Some(zh) = meta.title_zh.as_deref().filter(|s| !s.trim().is_empty()) {
        localized.entry("zh-CN".to_owned()).or_insert_with(|| {
            SharedString::from(
                t!("plugin.panel.command_title", locale = "zh-CN", title = zh).into_owned(),
            )
        });
    }
    let fallback = t!("plugin.panel.command_title", title = meta.title.as_ref()).into_owned();
    let title = CommandTitle::LocalizedMap {
        fallback: SharedString::from(fallback),
        localized,
    };

    let panel_key = meta.key.clone();
    let mut info = CommandInfo::new(CommandGroup::View, title, move || {
        Box::new(OpenPluginPanel {
            panel_key: panel_key.clone(),
        })
    });
    info.icon = Some(SharedString::from("icons/plug.svg"));
    info.show_in_palette = true;
    info = info.dynamic_keywords(vec![
        SharedString::from(plugin.name.clone()),
        meta.title.clone(),
        meta.key.clone(),
    ]);
    let active_pid = plugin.id.clone();
    info.enabled(move |cx| {
        PluginHost::try_global(cx)
            .and_then(|h| h.read(cx).record(&active_pid).map(PluginRecord::is_active))
            .unwrap_or(false)
    })
}

fn build_command_info(
    plugin: &ValidatedPlugin,
    decl: &PluginCommandDecl,
    shortcut: Option<SharedString>,
) -> CommandInfo {
    let group = parse_command_group(decl.group.as_deref());
    let mut localized = BTreeMap::new();
    for (k, v) in &decl.titles {
        if !v.trim().is_empty() {
            localized.insert(k.clone(), SharedString::from(v.clone()));
        }
    }
    if let Some(en) = decl.title.as_deref().filter(|s| !s.trim().is_empty()) {
        localized
            .entry("en".to_owned())
            .or_insert_with(|| SharedString::from(en.to_owned()));
    }
    if let Some(zh) = decl.title_zh.as_deref().filter(|s| !s.trim().is_empty()) {
        localized
            .entry("zh-CN".to_owned())
            .or_insert_with(|| SharedString::from(zh.to_owned()));
    }
    let fallback = decl
        .title
        .clone()
        .or_else(|| decl.titles.get("en").cloned())
        .or_else(|| decl.title_zh.clone())
        .or_else(|| decl.titles.values().next().cloned())
        .unwrap_or_else(|| decl.id.clone());

    let title = CommandTitle::LocalizedMap {
        fallback: SharedString::from(fallback),
        localized,
    };

    let pid = SharedString::from(plugin.id.clone());
    let cid = SharedString::from(decl.id.clone());
    let mut info = CommandInfo::new(group, title, move || {
        Box::new(RunPluginCommand {
            plugin_id: pid.clone(),
            command_id: cid.clone(),
        })
    });

    info.icon = Some(SharedString::from(
        decl.icon
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| {
                if s.starts_with("icons/") {
                    s.to_owned()
                } else {
                    format!("icons/{s}.svg")
                }
            })
            .unwrap_or_else(|| "icons/blocks.svg".to_owned()),
    ));
    info.shortcut = shortcut;
    info.show_in_palette = decl.show_in_palette;
    info.target = parse_command_target(decl.target.as_deref());
    info.menu = decl
        .menu
        .as_deref()
        .map(|m| SharedString::from(m.to_owned()));
    info.when = decl.when.as_deref().and_then(CommandWhen::parse);

    let mut keywords: Vec<SharedString> = decl
        .keywords
        .iter()
        .filter(|k| !k.trim().is_empty())
        .map(|k| SharedString::from(k.clone()))
        .collect();
    keywords.push(SharedString::from(plugin.name.clone()));
    info = info.dynamic_keywords(keywords);

    let active_pid = plugin.id.clone();
    info.enabled(move |cx| {
        PluginHost::try_global(cx)
            .and_then(|h| h.read(cx).record(&active_pid).map(PluginRecord::is_active))
            .unwrap_or(false)
    })
}

fn parse_command_group(raw: Option<&str>) -> CommandGroup {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => CommandGroup::Tools,
        Some(val) => match val.to_ascii_lowercase().as_str() {
            "app" | "application" => CommandGroup::App,
            "file" => CommandGroup::File,
            "edit" => CommandGroup::Edit,
            "view" => CommandGroup::View,
            "connection" => CommandGroup::Connection,
            "navigator" => CommandGroup::Navigator,
            "query" => CommandGroup::Query,
            "table" => CommandGroup::Table,
            "tools" => CommandGroup::Tools,
            "window" => CommandGroup::Window,
            "help" => CommandGroup::Help,
            "tabs" => CommandGroup::Tabs,
            _ => CommandGroup::Other(SharedString::from(val.to_owned())),
        },
    }
}

fn parse_command_target(raw: Option<&str>) -> CommandTarget {
    match raw.map(str::trim) {
        Some("workspace") => CommandTarget::Workspace,
        Some("connection") => CommandTarget::Connection,
        Some("database") => CommandTarget::Database,
        Some("object" | "table" | "view" | "query" | "function" | "schema") => {
            CommandTarget::Object
        }
        Some("panel") => CommandTarget::Panel,
        Some("tab") => CommandTarget::Tab,
        _ => CommandTarget::None,
    }
}
