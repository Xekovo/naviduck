//! Dockable JS plugin panels (`F-PLUG-007`, `03-plugin-api.md` §3.2, §7, §8).
//!
//! `PluginPanel` wraps `gpui_shell::ScriptView` directly without nesting `ShellRoot` so it
//! shares the host window's `gpui_component::Root`, `Theme`, tooltips, modals, and `DockArea`
//! lifecycle.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    BasePanel, BasePanelView, DockAreaState, Panel, PanelEvent, PanelId, PanelInfo, PanelState,
    TabGroup, panel_handle, register_panel,
};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, WeakEntity, Window, div,
};
use gpui_shell::ScriptView;
use naviduck_app_state::actions::OpenPluginsPreferences;
use naviduck_app_state::registry::{PanelRegistry, parse_plugin_panel_key, plugin_panel_key};
use naviduck_ui::assets::lucide;
use naviduck_ui::tabs::{self, Close, CloseTabs};
use naviduck_ui::{palette, skin, tokens};
use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::host::{PluginHost, PluginStatus};
use crate::runtime::PluginInstance;

static INTERNED_PANEL_NAMES: LazyLock<Mutex<HashSet<&'static str>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Interns a dynamic `plugin:<plugin_id>/<panel_id>` string once per unique key for `gpui-base`'s
/// `'static` panel registration contract.
pub fn intern_panel_name(panel_key: &str) -> &'static str {
    let mut set = INTERNED_PANEL_NAMES
        .lock()
        .expect("panel name interner lock poisoned");
    if let Some(&existing) = set.get(panel_key) {
        return existing;
    }
    let leaked: &'static str = Box::leak(panel_key.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

#[derive(Default, Deserialize, Serialize)]
struct DumpedPanelMeta {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    closable: Option<bool>,
}

#[derive(Clone)]
struct LivePanelRef {
    panel_key: SharedString,
    plugin_id: SharedString,
    window: Option<AnyWindowHandle>,
    entity: WeakEntity<PluginPanel>,
}

#[derive(Default)]
struct LivePluginPanels {
    entries: Vec<LivePanelRef>,
}

impl Global for LivePluginPanels {}

impl LivePluginPanels {
    fn register(
        entity: WeakEntity<PluginPanel>,
        panel_key: SharedString,
        plugin_id: SharedString,
        window: AnyWindowHandle,
        cx: &mut App,
    ) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        let entries = &mut cx.global_mut::<Self>().entries;
        entries.retain(|e| e.entity.upgrade().is_some());
        entries.push(LivePanelRef {
            panel_key,
            plugin_id,
            window: Some(window),
            entity,
        });
    }

    fn unregister(entity: &WeakEntity<PluginPanel>, cx: &mut App) {
        if !cx.has_global::<Self>() {
            return;
        }
        cx.global_mut::<Self>()
            .entries
            .retain(|e| &e.entity != entity && e.entity.upgrade().is_some());
    }

    fn set_window(entity: &WeakEntity<PluginPanel>, window: AnyWindowHandle, cx: &mut App) {
        if !cx.has_global::<Self>() {
            return;
        }
        let entries = &mut cx.global_mut::<Self>().entries;
        entries.retain(|e| e.entity.upgrade().is_some());
        if let Some(entry) = entries.iter_mut().find(|e| &e.entity == entity) {
            entry.window = Some(window);
        }
    }

    fn panels_for_plugin(plugin_id: &str, cx: &mut App) -> Vec<LivePanelRef> {
        if !cx.has_global::<Self>() {
            return Vec::new();
        }
        let entries = &mut cx.global_mut::<Self>().entries;
        entries.retain(|e| e.entity.upgrade().is_some());
        entries
            .iter()
            .filter(|e| e.plugin_id.as_ref() == plugin_id)
            .cloned()
            .collect()
    }

    fn all_live(cx: &mut App) -> Vec<WeakEntity<PluginPanel>> {
        if !cx.has_global::<Self>() {
            return Vec::new();
        }
        let entries = &mut cx.global_mut::<Self>().entries;
        entries.retain(|e| e.entity.upgrade().is_some());
        entries.iter().map(|e| e.entity.clone()).collect()
    }

    /// Finds any already-mounted panel matching `panel_key`, returning `(entity, host_window)`.
    pub(crate) fn find_existing(
        panel_key: &str,
        cx: &mut App,
    ) -> Option<(Entity<PluginPanel>, Option<AnyWindowHandle>)> {
        if !cx.has_global::<Self>() {
            return None;
        }
        let entries = &mut cx.global_mut::<Self>().entries;
        entries.retain(|e| e.entity.upgrade().is_some());
        entries.iter().find_map(|e| {
            (e.panel_key.as_ref() == panel_key)
                .then(|| e.entity.upgrade().map(|entity| (entity, e.window)))
                .flatten()
        })
    }
}

enum PanelContent {
    Live(Entity<ScriptView>),
    Placeholder { mount_error: Option<String> },
}

/// Dockable UI panel hosting one plugin `ScriptView` or a recovery placeholder.
pub struct PluginPanel {
    panel_key: SharedString,
    plugin_id: SharedString,
    panel_id: String,
    panel_name_static: &'static str,
    fallback_title: SharedString,
    closable: bool,
    focus_handle: FocusHandle,
    content: PanelContent,
}

impl PluginPanel {
    /// Constructs a [`PluginPanel`] for `panel_key`, mounting JS immediately when active or
    /// displaying a recovery placeholder otherwise.
    pub fn new(
        panel_key: impl Into<SharedString>,
        fallback_title: Option<String>,
        fallback_closable: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let panel_key = panel_key.into();
        let (plugin_id, panel_id) = parse_plugin_panel_key(&panel_key).unwrap_or(("", ""));
        let panel_name_static = intern_panel_name(&panel_key);

        let registry_meta = cx
            .try_global::<PanelRegistry>()
            .and_then(|reg| reg.get(&panel_key).cloned());
        let resolved_title: SharedString = registry_meta
            .as_ref()
            .map(|m| m.localized_title())
            .or_else(|| {
                fallback_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(|t| SharedString::from(t.to_owned()))
            })
            .unwrap_or_else(|| {
                SharedString::from(if panel_id.is_empty() {
                    panel_key.to_string()
                } else {
                    panel_id.to_owned()
                })
            });
        let closable = registry_meta
            .as_ref()
            .map_or(fallback_closable.unwrap_or(true), |m| m.closable);

        let mut panel = Self {
            panel_key: panel_key.clone(),
            plugin_id: SharedString::from(plugin_id.to_owned()),
            panel_id: panel_id.to_owned(),
            panel_name_static,
            fallback_title: resolved_title,
            closable,
            focus_handle: cx.focus_handle(),
            content: PanelContent::Placeholder { mount_error: None },
        };

        LivePluginPanels::register(
            cx.weak_entity(),
            panel_key,
            panel.plugin_id.clone(),
            window.window_handle(),
            cx,
        );
        panel.hydrate_if_active(window, cx);
        panel
    }

    pub fn panel_key(&self) -> &SharedString {
        &self.panel_key
    }

    pub fn is_live(&self) -> bool {
        matches!(self.content, PanelContent::Live(_))
    }

    pub fn mount_error(&self) -> Option<&str> {
        match &self.content {
            PanelContent::Placeholder { mount_error } => mount_error.as_deref(),
            PanelContent::Live(_) => None,
        }
    }

    /// Attempts to mount the panel's `ScriptView` if its owning plugin has a live runtime.
    pub(crate) fn hydrate_if_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.content, PanelContent::Live(_)) {
            return;
        }
        let Some(meta) = cx
            .try_global::<PanelRegistry>()
            .and_then(|reg| reg.get(&self.panel_key).cloned())
        else {
            return;
        };
        let Some(host) = PluginHost::try_global(cx) else {
            return;
        };

        self.fallback_title = meta.localized_title();
        self.closable = meta.closable;

        let mount_res = host.update(cx, |host, host_cx| {
            host.mount_panel_view(&self.plugin_id, &meta.entry, window, host_cx)
        });
        self.finish_hydrate(mount_res, cx);
    }

    /// Hydrates this panel directly using an active [`PluginInstance`] without borrowing [`PluginHost`].
    pub(crate) fn hydrate_with_instance(
        &mut self,
        instance: &PluginInstance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.content, PanelContent::Live(_)) {
            return;
        }
        let Some(meta) = cx
            .try_global::<PanelRegistry>()
            .and_then(|reg| reg.get(&self.panel_key).cloned())
        else {
            return;
        };

        self.fallback_title = meta.localized_title();
        self.closable = meta.closable;

        let mount_res = instance.mount_panel(&meta.entry, window, cx).map(Some);
        self.finish_hydrate(mount_res, cx);
    }

    fn finish_hydrate(
        &mut self,
        mount_res: Result<Option<Entity<ScriptView>>, String>,
        cx: &mut Context<Self>,
    ) {
        match mount_res {
            Ok(Some(view)) => {
                self.content = PanelContent::Live(view);
                cx.notify();
            }
            Ok(None) => {
                // Plugin is currently disabled/paused/needs authorization; keep placeholder.
            }
            Err(err) => {
                self.content = PanelContent::Placeholder {
                    mount_error: Some(err),
                };
                cx.notify();
            }
        }
    }

    /// Drops the mounted `ScriptView` BEFORE its owning `ShellRuntime` tears down.
    pub(crate) fn dehydrate(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.content, PanelContent::Placeholder { .. }) {
            self.content = PanelContent::Placeholder { mount_error: None };
            cx.notify();
        }
    }

    fn current_title(&self, cx: &App) -> SharedString {
        cx.try_global::<PanelRegistry>()
            .and_then(|reg| reg.get(&self.panel_key))
            .map(|meta| meta.localized_title())
            .unwrap_or_else(|| self.fallback_title.clone())
    }

    fn placeholder_description(&self, mount_error: Option<&str>, cx: &App) -> (SharedString, bool) {
        if let Some(err) = mount_error {
            return (
                t!("plugin.panel.placeholder_failed", reason = err).into(),
                true,
            );
        }
        let Some(host) = PluginHost::try_global(cx) else {
            return (
                t!(
                    "plugin.panel.placeholder_uninstalled",
                    id = self.plugin_id.as_ref(),
                    panel = self.panel_id.as_str()
                )
                .into(),
                false,
            );
        };
        let host_ref = host.read(cx);
        let Some(record) = host_ref.record(&self.plugin_id) else {
            return (
                t!(
                    "plugin.panel.placeholder_uninstalled",
                    id = self.plugin_id.as_ref(),
                    panel = self.panel_id.as_str()
                )
                .into(),
                false,
            );
        };
        match &record.status {
            PluginStatus::Active => {
                if cx
                    .try_global::<PanelRegistry>()
                    .is_some_and(|reg| reg.get(&self.panel_key).is_some())
                {
                    (t!("plugin.panel.placeholder_paused").into(), false)
                } else {
                    (
                        t!(
                            "plugin.panel.placeholder_uninstalled",
                            id = self.plugin_id.as_ref(),
                            panel = self.panel_id.as_str()
                        )
                        .into(),
                        false,
                    )
                }
            }
            PluginStatus::Disabled => (t!("plugin.panel.placeholder_disabled").into(), false),
            PluginStatus::NeedsAuthorization => {
                (t!("plugin.panel.placeholder_needs_auth").into(), false)
            }
            PluginStatus::Paused => (t!("plugin.panel.placeholder_paused").into(), false),
            PluginStatus::Invalid(reason) => (
                t!("plugin.panel.placeholder_invalid", reason = reason).into(),
                true,
            ),
            PluginStatus::Incompatible(reason) => (
                t!("plugin.panel.placeholder_incompatible", reason = reason).into(),
                true,
            ),
            PluginStatus::Failed(reason) => (
                t!("plugin.panel.placeholder_failed", reason = reason).into(),
                true,
            ),
        }
    }
}

impl EventEmitter<PanelEvent> for PluginPanel {}

impl Focusable for PluginPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for PluginPanel {
    fn panel_name(&self) -> &'static str {
        self.panel_name_static
    }

    fn closable(&self, cx: &App) -> bool {
        if matches!(self.content, PanelContent::Placeholder { .. }) {
            return true;
        }
        cx.try_global::<PanelRegistry>()
            .and_then(|reg| reg.get(&self.panel_key))
            .map_or(self.closable, |meta| meta.closable)
    }

    fn on_added_to(
        &mut self,
        group: WeakEntity<TabGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tabs::added(PanelId::from(cx.entity_id()), group, cx);
        LivePluginPanels::set_window(&cx.weak_entity(), window.window_handle(), cx);
        self.hydrate_if_active(window, cx);
    }

    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        tabs::set_active(PanelId::from(cx.entity_id()), active, cx);
    }

    fn on_removed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // When `tabs::removed` returns `true`, the panel is popping out into its own window;
        // preserve `ScriptView` across the move instead of shutting it down.
        if !tabs::removed(PanelId::from(cx.entity_id()), cx) {
            self.content = PanelContent::Placeholder { mount_error: None };
            LivePluginPanels::unregister(&cx.weak_entity(), cx);
        }
    }

    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new(self.panel_name());
        state.info = PanelInfo::Panel(serde_json::json!(DumpedPanelMeta {
            title: Some(self.current_title(cx).to_string()),
            closable: Some(self.closable),
        }));
        state
    }
}

impl Panel for PluginPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self.current_title(cx);
        let id = PanelId::from(cx.entity_id());
        tabs::title(id, Some(Icon::new(lucide("plug"))), label, None, false)
    }
}

impl Render for PluginPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.content {
            PanelContent::Live(view) => div()
                .track_focus(&self.focus_handle)
                .size_full()
                .min_w_0()
                .child(view.clone())
                .into_any_element(),
            PanelContent::Placeholder { mount_error } => {
                let p = palette(cx);
                let title = self.current_title(cx);
                let (description, is_error) =
                    self.placeholder_description(mount_error.as_deref(), cx);
                let panel_id = PanelId::from(cx.entity_id());
                let icon_name = if is_error { "triangle-alert" } else { "plug" };
                let icon_color = if is_error {
                    p.icon_orange
                } else {
                    p.label_secondary
                };
                let prefs_id: SharedString =
                    format!("plugin-placeholder-prefs-{}", self.panel_key).into();
                let close_id: SharedString =
                    format!("plugin-placeholder-close-{}", self.panel_key).into();
                let title_id: SharedString =
                    format!("plugin-placeholder-title-{}", self.panel_key).into();

                v_flex()
                    .track_focus(&self.focus_handle)
                    .size_full()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .gap_3()
                    .child(
                        Icon::new(lucide(icon_name))
                            .size(tokens::toolbar::ITEM_ICON.rems())
                            .text_color(icon_color),
                    )
                    .child(
                        skin::truncated(title_id, title)
                            .text_size(tokens::font::SIZE_BODY.rems())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.label),
                    )
                    .child(
                        div()
                            .max_w(tokens::pane::OBJECT_WIDTH.rems())
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .text_center()
                            .child(description),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .pt_1()
                            .child(
                                Button::new(prefs_id)
                                    .small()
                                    .outline()
                                    .label(t!("plugin.panel.open_plugins").to_string())
                                    .on_click(|_, window, cx| {
                                        window
                                            .dispatch_action(Box::new(OpenPluginsPreferences), cx);
                                    }),
                            )
                            .child(
                                Button::new(close_id)
                                    .small()
                                    .ghost()
                                    .label(t!("plugin.panel.close_tab").to_string())
                                    .on_click(move |_, window, cx| {
                                        if tabs::group_of(panel_id, cx).is_some() {
                                            window.dispatch_action(
                                                Box::new(CloseTabs {
                                                    panel: Some(panel_id),
                                                    which: Close::This,
                                                }),
                                                cx,
                                            );
                                        } else {
                                            window.remove_window();
                                        }
                                    }),
                            ),
                    )
                    .into_any_element()
            }
        }
    }
}

/// Registers a dock builder closure in `gpui-base`'s panel registry for `panel_key`.
pub fn register_panel_builder(panel_key: &str, cx: &mut App) {
    if parse_plugin_panel_key(panel_key).is_none() {
        return;
    }
    let panel_name = intern_panel_name(panel_key);
    let key_owned: SharedString = panel_key.to_owned().into();
    register_panel(cx, panel_name, move |ctx, window, cx| {
        let dumped = match ctx.info() {
            PanelInfo::Panel(val) => serde_json::from_value::<DumpedPanelMeta>(val.clone()).ok(),
            _ => None,
        };
        let fallback_title = dumped.as_ref().and_then(|d| d.title.clone());
        let fallback_closable = dumped.as_ref().and_then(|d| d.closable);
        let panel_key = key_owned.clone();
        let entity =
            cx.new(|cx| PluginPanel::new(panel_key, fallback_title, fallback_closable, window, cx));
        panel_handle(entity)
    });
}

/// Pre-registers `PluginPanel` builders for all `plugin:<id>/<panel>` entries present in a saved
/// `DockAreaState` so `DockArea::load` restores placeholders even when a plugin is disabled,
/// uninstalled, failed, or not yet activated on startup.
pub fn register_saved_panel_placeholders(state: &DockAreaState, cx: &mut App) {
    fn walk_panel_state(panel: &PanelState, cx: &mut App) {
        if parse_plugin_panel_key(&panel.panel_name).is_some() {
            register_panel_builder(&panel.panel_name, cx);
        }
        for child in &panel.children {
            walk_panel_state(child, cx);
        }
    }

    walk_panel_state(&state.center, cx);
    if let Some(dock) = &state.left_dock {
        walk_panel_state(dock.panel(), cx);
    }
    if let Some(dock) = &state.right_dock {
        walk_panel_state(dock.panel(), cx);
    }
    if let Some(dock) = &state.bottom_dock {
        walk_panel_state(dock.panel(), cx);
    }
}

/// Registers builders for all panels declared by a discovered plugin (`plugin.panels`).
pub(crate) fn register_discovered_plugin_panels(
    plugin_id: &str,
    panel_ids: &[String],
    cx: &mut App,
) {
    for panel_id in panel_ids {
        let key = plugin_panel_key(plugin_id, panel_id);
        register_panel_builder(&key, cx);
    }
}

/// Hydrates any mounted `PluginPanel` tabs for `plugin_id` from placeholder into live `ScriptView`.
pub(crate) fn hydrate_panels_for_plugin(
    plugin_id: &str,
    instance: &PluginInstance,
    fallback_window: &mut Window,
    cx: &mut App,
) {
    let refs = LivePluginPanels::panels_for_plugin(plugin_id, cx);
    let fallback_handle = fallback_window.window_handle();
    for entry in refs {
        let Some(entity) = entry.entity.upgrade() else {
            continue;
        };
        let target_window = entry.window.unwrap_or(fallback_handle);
        if target_window == fallback_handle {
            entity.update(cx, |panel, cx| {
                panel.hydrate_with_instance(instance, fallback_window, cx);
            });
        } else {
            let _ = target_window.update(cx, |_, win, cx| {
                entity.update(cx, |panel, cx| {
                    panel.hydrate_with_instance(instance, win, cx);
                });
            });
        }
    }
}

/// Dehydrates all live `PluginPanel` tabs for `plugin_id` before shutting down its `ShellRuntime`.
pub(crate) fn dehydrate_panels_for_plugin(plugin_id: &str, cx: &mut App) {
    let refs = LivePluginPanels::panels_for_plugin(plugin_id, cx);
    for entry in refs {
        if let Some(entity) = entry.entity.upgrade() {
            entity.update(cx, |panel, cx| {
                panel.dehydrate(cx);
            });
        }
    }
}

/// Notifies existing plugin panels (typically after discovery/status/locale changes) so placeholder
/// labels and tab titles stay current.
pub(crate) fn notify_all_plugin_panels(cx: &mut App) {
    for weak in LivePluginPanels::all_live(cx) {
        if let Some(entity) = weak.upgrade() {
            entity.update(cx, |_, cx| cx.notify());
        }
    }
}

/// Looks up any already-open `PluginPanel` for `panel_key`, returning `(entity, window)`.
pub fn find_open_plugin_panel(
    panel_key: &str,
    cx: &mut App,
) -> Option<(Entity<PluginPanel>, Option<AnyWindowHandle>)> {
    LivePluginPanels::find_existing(panel_key, cx)
}

/// Creates a new `PluginPanel` view handle for `panel_key` ready to insert into `DockArea`.
pub fn build_plugin_panel_handle(
    panel_key: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<dyn BasePanelView>> {
    parse_plugin_panel_key(panel_key)?;
    register_panel_builder(panel_key, cx);
    let key: SharedString = panel_key.to_owned().into();
    let entity = cx.new(|cx| PluginPanel::new(key, None, None, window, cx));
    Some(panel_handle(entity))
}
