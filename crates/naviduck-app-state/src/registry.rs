//! Extension-point registries (03-plugin-api.md section 2). Built-in features and plugins
//! share one registry; every entry carries a `Source` and plugins are removed as a group.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use gpui_kit::{Action, App, Global, SharedString};
use rust_i18n::t;

/// Stable dot-separated identifier shared by menus, shortcuts, plugins and the command palette.
pub type CommandId = SharedString;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Builtin,
    Plugin(SharedString),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error("`{0}` is already registered")]
    Duplicate(CommandId),
    #[error("plugin entry `{key}` must start with `{plugin_id}/`")]
    InvalidNamespace {
        key: CommandId,
        plugin_id: SharedString,
    },
}

/// A registry indexed by key that keeps insertion order.
pub struct Registry<V> {
    entries: Vec<(CommandId, Source, V)>,
}

impl<V> Default for Registry<V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<V> Registry<V> {
    pub fn register(
        &mut self,
        key: impl Into<CommandId>,
        source: Source,
        value: V,
    ) -> Result<(), RegistryError> {
        let key = key.into();
        if let Source::Plugin(plugin_id) = &source {
            let expected_prefix = format!("{plugin_id}/");
            if !key.starts_with(&expected_prefix) || key.len() == expected_prefix.len() {
                return Err(RegistryError::InvalidNamespace {
                    key,
                    plugin_id: plugin_id.clone(),
                });
            }
        }
        if self.get(&key).is_some() {
            return Err(RegistryError::Duplicate(key));
        }
        self.entries.push((key, source, value));
        Ok(())
    }

    pub fn unregister_source(&mut self, source: &Source) {
        self.entries.retain(|(_, s, _)| s != source);
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .map(|(_, _, v)| v)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&CommandId, &Source, &V)> {
        self.entries.iter().map(|(k, s, v)| (k, s, v))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Stable groups used by the command palette and future command settings. Plugins can use
/// [`CommandGroup::Other`] for a group this build does not know.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CommandGroup {
    App,
    File,
    Edit,
    View,
    Connection,
    Navigator,
    Query,
    Table,
    Tools,
    Window,
    Help,
    Tabs,
    Other(SharedString),
}

impl CommandGroup {
    pub fn title(&self) -> SharedString {
        match self {
            Self::App => t!("command.group.app").to_string().into(),
            Self::File => t!("command.group.file").to_string().into(),
            Self::Edit => t!("command.group.edit").to_string().into(),
            Self::View => t!("command.group.view").to_string().into(),
            Self::Connection => t!("command.group.connection").to_string().into(),
            Self::Navigator => t!("command.group.navigator").to_string().into(),
            Self::Query => t!("command.group.query").to_string().into(),
            Self::Table => t!("command.group.table").to_string().into(),
            Self::Tools => t!("command.group.tools").to_string().into(),
            Self::Window => t!("command.group.window").to_string().into(),
            Self::Help => t!("command.group.help").to_string().into(),
            Self::Tabs => t!("command.group.tabs").to_string().into(),
            Self::Other(title) => title.clone(),
        }
    }
}

/// What a command needs beyond its Action. `None` is a global command; `Workspace` uses the
/// current navigator selection; the rest name the kind of object a target-aware caller must
/// resolve (for example the Quick Open target).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CommandTarget {
    #[default]
    None,
    Workspace,
    Connection,
    Database,
    Object,
    Panel,
    Tab,
}

impl CommandTarget {
    pub fn is_contextual(self) -> bool {
        !matches!(self, Self::None | Self::Workspace)
    }
}

/// A display title that stays current after a language switch. Built-ins keep their i18n key and
/// a translator from the registering crate; plugin commands can provide localized maps or static text.
#[derive(Clone, Debug)]
pub enum CommandTitle {
    Localized {
        key: &'static str,
        translator: fn(&str) -> SharedString,
    },
    LocalizedMap {
        fallback: SharedString,
        localized: BTreeMap<String, SharedString>,
    },
    Static(SharedString),
}

impl CommandTitle {
    pub fn localized(key: &'static str, translator: fn(&str) -> SharedString) -> Self {
        Self::Localized { key, translator }
    }

    pub fn localized_map(
        fallback: impl Into<SharedString>,
        localized: BTreeMap<String, SharedString>,
    ) -> Self {
        Self::LocalizedMap {
            fallback: fallback.into(),
            localized,
        }
    }

    pub fn static_text(title: impl Into<SharedString>) -> Self {
        Self::Static(title.into())
    }

    pub fn key(&self) -> Option<&'static str> {
        match self {
            Self::Localized { key, .. } => Some(key),
            Self::LocalizedMap { .. } | Self::Static(_) => None,
        }
    }

    pub fn resolve(&self) -> SharedString {
        match self {
            Self::Localized { key, translator } => translator(key),
            Self::LocalizedMap {
                fallback,
                localized,
            } => {
                let locale = rust_i18n::locale();
                let locale = &*locale;
                if let Some(title) = localized.get(locale) {
                    return title.clone();
                }
                let lang = locale.split(['-', '_']).next().unwrap_or(locale);
                localized
                    .iter()
                    .find(|(k, _)| k.split(['-', '_']).next() == Some(lang))
                    .map(|(_, v)| v.clone())
                    .unwrap_or_else(|| fallback.clone())
            }
            Self::Static(title) => title.clone(),
        }
    }
}

/// Extra search keywords for a command, supporting zero-alloc static slices for built-ins and
/// owned lists for runtime plugin commands.
#[derive(Clone, Debug)]
pub enum CommandKeywords {
    Static(&'static [&'static str]),
    Dynamic(Vec<SharedString>),
}

impl Default for CommandKeywords {
    fn default() -> Self {
        Self::Static(&[])
    }
}

impl CommandKeywords {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Static(items) => items.is_empty(),
            Self::Dynamic(items) => items.is_empty(),
        }
    }

    pub fn iter(&self) -> Box<dyn Iterator<Item = &str> + '_> {
        match self {
            Self::Static(items) => Box::new(items.iter().copied()),
            Self::Dynamic(items) => Box::new(items.iter().map(SharedString::as_ref)),
        }
    }
}

pub type CommandAction = Arc<dyn Fn() -> Box<dyn Action> + Send + Sync>;
pub type CommandEnabled = Arc<dyn Fn(&App) -> bool + Send + Sync>;

/// A command: one Action shared by menus, toolbars, context menus and shortcuts. This is catalog
/// metadata only; invoking it still dispatches the typed GPUI Action.
pub struct CommandInfo {
    pub group: CommandGroup,
    pub title: CommandTitle,
    /// Icon asset path, for example `icons/plug.svg`
    pub icon: Option<SharedString>,
    /// Shortcut text used by a UI that cannot inspect the key-binding table yet. The binding
    /// table remains authoritative until the shortcut catalogue is unified.
    pub shortcut: Option<SharedString>,
    /// Extra search terms, in addition to the command id and localized title.
    pub keywords: CommandKeywords,
    pub target: CommandTarget,
    /// Menu anchor slot (e.g. `"tools"`, `"grid.context"`).
    pub menu: Option<SharedString>,
    /// Declarative UI condition evaluated purely in Rust before showing/enabling menu items.
    pub when: Option<CommandWhen>,
    /// Whether a palette without a target picker should list this command.
    pub show_in_palette: bool,
    pub action: CommandAction,
    /// Whether it is currently enabled (for example a database must be selected); `None` means always
    pub enabled: Option<CommandEnabled>,
}

/// Declarative context predicates supported for plugin commands (`03-plugin-api.md` section 2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandWhen {
    Always,
    ConnectionOpen,
    GridActive,
    GridSelection,
    EditorActive,
    NavigatorSelection,
}

impl CommandWhen {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "always" => Some(Self::Always),
            "connection.open" => Some(Self::ConnectionOpen),
            "grid.active" => Some(Self::GridActive),
            "grid.selection" => Some(Self::GridSelection),
            "editor.active" => Some(Self::EditorActive),
            "navigator.selection" => Some(Self::NavigatorSelection),
            _ => None,
        }
    }

    pub fn is_satisfied(self, cx: &App) -> bool {
        if self == Self::Always {
            return true;
        }
        let Some(hooks) = cx.try_global::<HostUiHooks>() else {
            return false;
        };
        match self {
            Self::Always => true,
            Self::ConnectionOpen => (hooks.has_open_connection)(cx),
            Self::GridActive => (hooks.has_active_grid)(cx),
            Self::GridSelection => (hooks.has_grid_selection)(cx),
            Self::EditorActive => (hooks.has_active_editor)(cx),
            Self::NavigatorSelection => (hooks.has_navigator_selection)(cx),
        }
    }
}

/// Visible active grid selection returned to plugins with `grid.read` (`03-plugin-api.md` §4.3).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridSelectionSnapshot {
    pub connection_id: Option<String>,
    pub database: Option<String>,
    pub columns: Vec<naviduck_model::transfer::ExportColumn>,
    pub rows: Vec<Vec<naviduck_model::transfer::ExportValue>>,
    pub total_selected_rows: usize,
    pub truncated: bool,
}

/// Predicate callback used by [`HostUiHooks`] to inspect host UI state.
pub type HostPredicate = Arc<dyn Fn(&App) -> bool + Send + Sync>;

/// Callback used by [`HostUiHooks`] to snapshot the active grid's selection.
pub type GridSelectionReader = Arc<dyn Fn(&App) -> Option<GridSelectionSnapshot> + Send + Sync>;

/// Callback used by [`HostUiHooks`] to insert text into the active query editor.
pub type EditorTextInserter = Arc<dyn Fn(&str, &mut App) -> Result<(), String> + Send + Sync>;

/// Cross-feature UI hooks registered by the application shell (`crates/naviduck`) so
/// `naviduck-plugin` and `naviduck-app-state` evaluate `when`, `grid.read`, and `editor.write`
/// without depending on feature crates.
pub struct HostUiHooks {
    pub has_open_connection: HostPredicate,
    pub has_active_grid: HostPredicate,
    pub has_grid_selection: HostPredicate,
    pub has_active_editor: HostPredicate,
    pub has_navigator_selection: HostPredicate,
    pub read_grid_selection: GridSelectionReader,
    pub insert_editor_text: EditorTextInserter,
}

impl Default for HostUiHooks {
    fn default() -> Self {
        Self {
            has_open_connection: Arc::new(|_| false),
            has_active_grid: Arc::new(|_| false),
            has_grid_selection: Arc::new(|_| false),
            has_active_editor: Arc::new(|_| false),
            has_navigator_selection: Arc::new(|_| false),
            read_grid_selection: Arc::new(|_| None),
            insert_editor_text: Arc::new(|_, _| Err("no active query editor".to_owned())),
        }
    }
}

impl Global for HostUiHooks {}

/// Menu projection of a registered plugin command for main menus and context menus.
#[derive(Clone)]
pub struct PluginMenuItem {
    pub id: CommandId,
    pub label: SharedString,
    pub shortcut: Option<SharedString>,
    pub enabled: bool,
    action: CommandAction,
}

impl PluginMenuItem {
    pub fn build_action(&self) -> Box<dyn Action> {
        (self.action)()
    }
}

/// Lists plugin commands targeting `menu_slot`, preserving registration order and evaluating
/// declarative `when` / `enabled` predicates synchronously in Rust.
pub fn plugin_menu_items(menu_slot: &str, cx: &App) -> Vec<PluginMenuItem> {
    let Some(registry) = cx.try_global::<CommandRegistry>() else {
        return Vec::new();
    };
    registry
        .iter()
        .filter_map(|(id, source, info)| {
            if !matches!(source, Source::Plugin(_)) {
                return None;
            }
            if info.menu.as_deref() != Some(menu_slot) {
                return None;
            }
            Some(PluginMenuItem {
                id: id.clone(),
                label: info.label(),
                shortcut: info.shortcut.clone(),
                enabled: info.is_enabled(cx),
                action: info.action.clone(),
            })
        })
        .collect()
}

impl fmt::Debug for CommandInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandInfo")
            .field("group", &self.group)
            .field("title", &self.title)
            .field("icon", &self.icon)
            .field("shortcut", &self.shortcut)
            .field("keywords", &self.keywords)
            .field("target", &self.target)
            .field("menu", &self.menu)
            .field("when", &self.when)
            .field("show_in_palette", &self.show_in_palette)
            .field("has_enabled_predicate", &self.enabled.is_some())
            .finish()
    }
}

impl CommandInfo {
    pub fn new(
        group: CommandGroup,
        title: CommandTitle,
        action: impl Fn() -> Box<dyn Action> + Send + Sync + 'static,
    ) -> Self {
        Self {
            group,
            title,
            icon: None,
            shortcut: None,
            keywords: CommandKeywords::default(),
            target: CommandTarget::None,
            menu: None,
            when: None,
            show_in_palette: true,
            action: Arc::new(action),
            enabled: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn shortcut_opt(mut self, shortcut: Option<SharedString>) -> Self {
        self.shortcut = shortcut;
        self
    }

    pub fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = CommandKeywords::Static(keywords);
        self
    }

    pub fn dynamic_keywords(mut self, keywords: impl IntoIterator<Item = SharedString>) -> Self {
        self.keywords = CommandKeywords::Dynamic(keywords.into_iter().collect());
        self
    }

    pub fn target(mut self, target: CommandTarget) -> Self {
        self.target = target;
        self
    }

    pub fn menu(mut self, menu: impl Into<SharedString>) -> Self {
        self.menu = Some(menu.into());
        self
    }

    pub fn menu_opt(mut self, menu: Option<SharedString>) -> Self {
        self.menu = menu;
        self
    }

    pub fn when(mut self, when: CommandWhen) -> Self {
        self.when = Some(when);
        self
    }

    pub fn when_opt(mut self, when: Option<CommandWhen>) -> Self {
        self.when = when;
        self
    }

    pub fn enabled(mut self, enabled: impl Fn(&App) -> bool + Send + Sync + 'static) -> Self {
        self.enabled = Some(Arc::new(enabled));
        self
    }

    pub fn hidden_from_palette(mut self) -> Self {
        self.show_in_palette = false;
        self
    }

    pub fn label(&self) -> SharedString {
        self.title.resolve()
    }

    pub fn is_enabled(&self, cx: &App) -> bool {
        self.when.is_none_or(|w| w.is_satisfied(cx)) && self.enabled.as_ref().is_none_or(|f| f(cx))
    }
}

macro_rules! global_registry {
    ($name:ident, $value:ty) => {
        #[derive(Default)]
        pub struct $name(pub Registry<$value>);
        impl Global for $name {}
        impl std::ops::Deref for $name {
            type Target = Registry<$value>;
            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }
        impl std::ops::DerefMut for $name {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.0
            }
        }
    };
}

global_registry!(CommandRegistry, CommandInfo);

/// Streaming destination opened for a format during wizard export.
pub trait StreamExporter: Send {
    fn begin_object(
        &mut self,
        name: &str,
        columns: &[naviduck_model::transfer::ExportColumn],
    ) -> Result<(), naviduck_model::transfer::TransferError>;

    fn write_rows(
        &mut self,
        rows: &[Vec<naviduck_model::transfer::ExportValue>],
    ) -> Result<u64, naviduck_model::transfer::TransferError>;

    fn end_object(&mut self) -> Result<(), naviduck_model::transfer::TransferError> {
        Ok(())
    }

    fn finish(
        self: Box<Self>,
    ) -> Result<naviduck_model::transfer::TransferStats, naviduck_model::transfer::TransferError>;
}

/// Format adapter registered in [`FormatRegistry`] by built-in codecs (`naviduck-transfer`)
/// and future plugins (`F-IO-004`).
pub trait TransferFormat: Send + Sync {
    fn meta(&self) -> &naviduck_model::transfer::FormatMeta;

    /// Declarative format-specific options rendered in transfer dialogs and stored in
    /// `FormatOptions::CustomJson` (`03-plugin-api.md` §6.1).
    fn options_schema(&self) -> &[naviduck_model::transfer::FormatOptionSchema] {
        &[]
    }

    fn display_name(&self) -> SharedString {
        self.meta().name.clone().into()
    }

    /// Whether this format can export a grid given whether a relational SQL dialect exists.
    fn supports_result_set_export(&self, has_dialect: bool) -> bool {
        let caps = self.meta().capabilities;
        caps.result_set_export && (!caps.requires_dialect || has_dialect)
    }

    /// Exports `dataset` formatted with `options` using `encoding_label` (or raw UTF-8) to `writer`.
    fn export_result_set(
        &self,
        dataset: &naviduck_model::transfer::ExportDataset,
        options: &naviduck_model::transfer::FormatOptions,
        encoding_label: &str,
        sql_syntax: Option<&dyn naviduck_model::transfer::SqlSyntax>,
        writer: naviduck_model::transfer::ByteSink<'_>,
        cancel: &naviduck_model::transfer::CancelFlag,
    ) -> Result<naviduck_model::transfer::TransferStats, naviduck_model::transfer::TransferError>;

    /// Opens a streaming exporter writing directly to `target_path` (using atomic temp files when
    /// not in append mode). Built-in container formats (such as `.xlsx`) override this for
    /// `constant_memory` streaming and multi-sheet writes.
    fn begin_export_file(
        &self,
        _target_path: &std::path::Path,
        _options: &naviduck_model::transfer::FormatOptions,
        _encoding_label: &str,
        _sql_syntax: Option<std::sync::Arc<dyn naviduck_model::transfer::SqlSyntax>>,
        _cancel: &naviduck_model::transfer::CancelFlag,
    ) -> Result<Box<dyn StreamExporter>, naviduck_model::transfer::TransferError> {
        Err(naviduck_model::transfer::TransferError::UnsupportedFeature(
            format!(
                "streaming file export is not implemented for {}",
                self.meta().id
            ),
        ))
    }

    /// Inspects an input file to discover sources (sheets, tags, columns) and sample rows.
    fn inspect_import_path(
        &self,
        _path: &std::path::Path,
        _options: &naviduck_model::transfer::FormatOptions,
        _encoding_label: &str,
    ) -> Result<naviduck_model::transfer::ImportInspection, naviduck_model::transfer::TransferError>
    {
        Err(naviduck_model::transfer::TransferError::UnsupportedFeature(
            format!("import inspection is not supported for {}", self.meta().id),
        ))
    }

    /// Streams parsed rows from `source_id` inside `path` in chunks of up to `chunk_size` rows.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn stream_import_source(
        &self,
        _path: &std::path::Path,
        _source_id: &str,
        _options: &naviduck_model::transfer::FormatOptions,
        _encoding_label: &str,
        _chunk_size: usize,
        _cancel: &naviduck_model::transfer::CancelFlag,
        _on_chunk: &mut dyn FnMut(
            &[Vec<Option<String>>],
        ) -> Result<(), naviduck_model::transfer::TransferError>,
    ) -> Result<u64, naviduck_model::transfer::TransferError> {
        Err(naviduck_model::transfer::TransferError::UnsupportedFeature(
            format!("streaming import is not supported for {}", self.meta().id),
        ))
    }
}

/// Registry value stored in [`FormatRegistry`].
pub struct FormatEntry(pub std::sync::Arc<dyn TransferFormat>);

impl FormatEntry {
    pub fn new<F: TransferFormat + 'static>(format: F) -> Self {
        Self(std::sync::Arc::new(format))
    }

    pub fn format(&self) -> &std::sync::Arc<dyn TransferFormat> {
        &self.0
    }
}

global_registry!(FormatRegistry, FormatEntry);

pub use crate::registry_formatters::{
    CellFormatterCompileError, CellFormatterRegistry, CompiledCellFormatter, FormattedCell,
    evaluate_column_formatters,
};
pub use crate::registry_panels::{
    PanelRegistry, PluginPanelMeta, parse_plugin_panel_key, plugin_panel_key,
};

pub(crate) fn init(cx: &mut App) {
    cx.set_global(CommandRegistry::default());
    cx.set_global(FormatRegistry::default());
    cx.set_global(CellFormatterRegistry::default());
    cx.set_global(PanelRegistry::default());
    cx.set_global(HostUiHooks::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicates_and_removes_by_source() {
        let mut r: Registry<u8> = Registry::default();
        r.register("a", Source::Builtin, 1).unwrap();
        r.register("p/b", Source::Plugin("p".into()), 2).unwrap();
        assert_eq!(
            r.register("a", Source::Builtin, 3),
            Err(RegistryError::Duplicate("a".into()))
        );
        r.unregister_source(&Source::Plugin("p".into()));
        assert_eq!(
            r.iter().map(|(k, _, _)| k.to_string()).collect::<Vec<_>>(),
            ["a"]
        );
    }

    #[test]
    fn plugin_entries_require_plugin_prefix_and_support_localized_maps() {
        let mut r: Registry<u8> = Registry::default();
        assert_eq!(
            r.register("bad.id", Source::Plugin("com.example.demo".into()), 1),
            Err(RegistryError::InvalidNamespace {
                key: "bad.id".into(),
                plugin_id: "com.example.demo".into(),
            })
        );
        assert_eq!(
            r.register(
                "com.example.demo/",
                Source::Plugin("com.example.demo".into()),
                1
            ),
            Err(RegistryError::InvalidNamespace {
                key: "com.example.demo/".into(),
                plugin_id: "com.example.demo".into(),
            })
        );
        r.register(
            "com.example.demo/hello",
            Source::Plugin("com.example.demo".into()),
            1,
        )
        .unwrap();

        let mut titles = BTreeMap::new();
        titles.insert("en".into(), "Say Hello".into());
        titles.insert("zh-CN".into(), "打招呼".into());
        let title = CommandTitle::localized_map("Say Hello", titles);
        rust_i18n::set_locale("zh-CN");
        assert_eq!(title.resolve(), "打招呼");
        rust_i18n::set_locale("en");
        assert_eq!(title.resolve(), "Say Hello");
    }

    #[test]
    fn command_metadata_has_safe_defaults() {
        let info = CommandInfo::new(
            CommandGroup::Query,
            CommandTitle::static_text("Run"),
            || Box::new(Noop),
        );

        assert_eq!(info.label(), "Run");
        assert_eq!(info.target, CommandTarget::None);
        assert!(info.keywords.is_empty());
        assert!(info.show_in_palette);
        assert!(info.shortcut.is_none());
        assert!(info.enabled.is_none());
    }

    struct DummyFormat(naviduck_model::transfer::FormatMeta);

    impl TransferFormat for DummyFormat {
        fn meta(&self) -> &naviduck_model::transfer::FormatMeta {
            &self.0
        }

        fn export_result_set(
            &self,
            _dataset: &naviduck_model::transfer::ExportDataset,
            _options: &naviduck_model::transfer::FormatOptions,
            _encoding_label: &str,
            _sql_syntax: Option<&dyn naviduck_model::transfer::SqlSyntax>,
            _writer: naviduck_model::transfer::ByteSink<'_>,
            _cancel: &naviduck_model::transfer::CancelFlag,
        ) -> Result<naviduck_model::transfer::TransferStats, naviduck_model::transfer::TransferError>
        {
            Ok(Default::default())
        }
    }

    #[test]
    fn format_registry_filters_dialect_requirement_and_source() {
        use naviduck_model::transfer::{FormatCapabilities, FormatMeta};

        let mut reg = FormatRegistry::default();
        reg.0
            .register(
                "csv",
                Source::Builtin,
                FormatEntry::new(DummyFormat(FormatMeta {
                    id: "csv".into(),
                    api_version: 1,
                    name: "CSV".into(),
                    extensions: vec!["csv".into()],
                    capabilities: FormatCapabilities {
                        import: true,
                        export: true,
                        result_set_export: true,
                        requires_dialect: false,
                        ..Default::default()
                    },
                })),
            )
            .unwrap();
        reg.0
            .register(
                "sql",
                Source::Builtin,
                FormatEntry::new(DummyFormat(FormatMeta {
                    id: "sql".into(),
                    api_version: 1,
                    name: "SQL".into(),
                    extensions: vec!["sql".into()],
                    capabilities: FormatCapabilities {
                        import: true,
                        export: true,
                        result_set_export: true,
                        requires_dialect: true,
                        ..Default::default()
                    },
                })),
            )
            .unwrap();

        assert!(
            reg.get("csv")
                .unwrap()
                .format()
                .supports_result_set_export(false)
        );
        assert!(
            !reg.get("sql")
                .unwrap()
                .format()
                .supports_result_set_export(false)
        );
        assert!(
            reg.get("sql")
                .unwrap()
                .format()
                .supports_result_set_export(true)
        );
    }

    #[gpui_kit::test]
    fn plugin_menu_items_evaluate_when_hooks(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            let mut reg = CommandRegistry::default();
            reg.0
                .register(
                    "demo/always",
                    Source::Plugin("demo".into()),
                    CommandInfo::new(
                        CommandGroup::Tools,
                        CommandTitle::static_text("Always"),
                        || Box::new(Noop),
                    )
                    .menu("tools")
                    .when(CommandWhen::Always),
                )
                .unwrap();
            reg.0
                .register(
                    "demo/grid",
                    Source::Plugin("demo".into()),
                    CommandInfo::new(
                        CommandGroup::Tools,
                        CommandTitle::static_text("Grid"),
                        || Box::new(Noop),
                    )
                    .menu("grid.context")
                    .when(CommandWhen::GridSelection),
                )
                .unwrap();
            reg.0
                .register(
                    "builtin.tools",
                    Source::Builtin,
                    CommandInfo::new(
                        CommandGroup::Tools,
                        CommandTitle::static_text("Builtin"),
                        || Box::new(Noop),
                    )
                    .menu("tools"),
                )
                .unwrap();
            cx.set_global(reg);
            cx.set_global(HostUiHooks::default());

            let tools = plugin_menu_items("tools", cx);
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0].id.as_ref(), "demo/always");
            assert!(tools[0].enabled);

            let grid_disabled = plugin_menu_items("grid.context", cx);
            assert_eq!(grid_disabled.len(), 1);
            assert!(!grid_disabled[0].enabled);

            cx.set_global(HostUiHooks {
                has_grid_selection: Arc::new(|_| true),
                ..Default::default()
            });
            let grid_enabled = plugin_menu_items("grid.context", cx);
            assert!(grid_enabled[0].enabled);
        });
    }

    #[test]
    fn command_when_parses_known_predicates_only() {
        assert_eq!(CommandWhen::parse("always"), Some(CommandWhen::Always));
        assert_eq!(
            CommandWhen::parse("connection.open"),
            Some(CommandWhen::ConnectionOpen)
        );
        assert_eq!(
            CommandWhen::parse("grid.active"),
            Some(CommandWhen::GridActive)
        );
        assert_eq!(
            CommandWhen::parse("grid.selection"),
            Some(CommandWhen::GridSelection)
        );
        assert_eq!(
            CommandWhen::parse("editor.active"),
            Some(CommandWhen::EditorActive)
        );
        assert_eq!(
            CommandWhen::parse("navigator.selection"),
            Some(CommandWhen::NavigatorSelection)
        );
        assert_eq!(CommandWhen::parse("unknown.cond"), None);
    }

    gpui_kit::actions!(test, [Noop]);
}
