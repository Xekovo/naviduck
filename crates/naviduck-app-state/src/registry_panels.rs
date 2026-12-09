//! Registry of plugin-contributed dock panels (`03-plugin-api.md` §3.2, §7).
//!
//! Panel keys use the `plugin:<plugin_id>/<panel_id>` namespace so saved `DockArea` layouts remain
//! uniquely attributable to a plugin even when the plugin is temporarily disabled or uninstalled.

use std::collections::BTreeMap;

use gpui_kit::{Global, SharedString};
use naviduck_model::plugins::{PluginPanelDecl, PluginPanelPlacement};

use crate::registry::{RegistryError, Source};

/// Builds the canonical `DockArea` panel key `plugin:<plugin_id>/<panel_id>`.
pub fn plugin_panel_key(plugin_id: &str, panel_id: &str) -> SharedString {
    format!("plugin:{plugin_id}/{panel_id}").into()
}

/// Parses a panel key of the form `plugin:<plugin_id>/<panel_id>`.
pub fn parse_plugin_panel_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("plugin:")?;
    let (plugin_id, panel_id) = rest.split_once('/')?;
    if plugin_id.is_empty() || panel_id.is_empty() || panel_id.contains('/') {
        return None;
    }
    Some((plugin_id, panel_id))
}

/// Registered metadata for a plugin dock panel.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginPanelMeta {
    pub key: SharedString,
    pub plugin_id: SharedString,
    pub panel_id: String,
    pub title: SharedString,
    pub title_zh: Option<String>,
    pub titles: BTreeMap<String, String>,
    pub entry: String,
    pub placement: PluginPanelPlacement,
    pub size: Option<f32>,
    pub closable: bool,
}

impl PluginPanelMeta {
    /// Constructs [`PluginPanelMeta`] from a validated [`PluginPanelDecl`].
    pub fn from_decl(plugin_id: &str, decl: &PluginPanelDecl) -> Self {
        let title = decl
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(&decl.id);
        Self {
            key: plugin_panel_key(plugin_id, &decl.id),
            plugin_id: SharedString::from(plugin_id.to_owned()),
            panel_id: decl.id.clone(),
            title: SharedString::from(title.to_owned()),
            title_zh: decl.title_zh.clone(),
            titles: decl.titles.clone(),
            entry: decl.entry.clone(),
            placement: decl.placement,
            size: decl.size,
            closable: decl.closable,
        }
    }

    /// Resolves the localized tab title matching the active app locale.
    pub fn localized_title(&self) -> SharedString {
        let locale = rust_i18n::locale();
        let active: &str = &locale;
        if let Some(exact) = self.titles.get(active) {
            return exact.clone().into();
        }
        if active.starts_with("zh")
            && let Some(zh) = &self.title_zh
        {
            return zh.clone().into();
        }
        if let Some((lang, _)) = active.split_once('-')
            && let Some(by_lang) = self.titles.get(lang)
        {
            return by_lang.clone().into();
        }
        self.title.clone()
    }
}

/// Global registry of plugin dock panel declarations keyed by `plugin:<plugin_id>/<panel_id>`.
#[derive(Default)]
pub struct PanelRegistry {
    entries: Vec<(SharedString, Source, PluginPanelMeta)>,
    revision: u64,
}

impl Global for PanelRegistry {}

impl PanelRegistry {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn register(&mut self, source: Source, meta: PluginPanelMeta) -> Result<(), RegistryError> {
        let key = meta.key.clone();
        if let Source::Plugin(plugin_id) = &source {
            let expected = plugin_panel_key(plugin_id.as_ref(), &meta.panel_id);
            let parsed = parse_plugin_panel_key(&key);
            if key != expected
                || parsed.is_none_or(|(pid, panel)| pid != plugin_id.as_ref() || panel.is_empty())
            {
                return Err(RegistryError::InvalidNamespace {
                    key,
                    plugin_id: plugin_id.clone(),
                });
            }
        }
        if self.get(&key).is_some() {
            return Err(RegistryError::Duplicate(key));
        }
        self.entries.push((key, source, meta));
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    pub fn unregister_source(&mut self, source: &Source) {
        let before = self.entries.len();
        self.entries.retain(|(_, s, _)| s != source);
        if self.entries.len() != before {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn get(&self, key: &str) -> Option<&PluginPanelMeta> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .map(|(_, _, v)| v)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&SharedString, &Source, &PluginPanelMeta)> {
        self.entries.iter().map(|(k, s, v)| (k, s, v))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(plugin_id: &str, panel_id: &str) -> PluginPanelMeta {
        PluginPanelMeta::from_decl(
            plugin_id,
            &PluginPanelDecl {
                id: panel_id.into(),
                title: Some("Inspector".into()),
                title_zh: Some("检查器".into()),
                titles: BTreeMap::new(),
                entry: "panels/inspector.js".into(),
                placement: PluginPanelPlacement::Right,
                size: Some(320.0),
                closable: true,
            },
        )
    }

    #[test]
    fn enforces_plugin_panel_namespace_and_unregisters() {
        let mut reg = PanelRegistry::default();
        let meta = sample_meta("com.example.p", "inspector");
        reg.register(Source::Plugin("com.example.p".into()), meta.clone())
            .unwrap();
        assert_eq!(reg.revision(), 1);
        assert_eq!(reg.get("plugin:com.example.p/inspector"), Some(&meta));

        let dup = reg.register(Source::Plugin("com.example.p".into()), meta);
        assert!(matches!(dup, Err(RegistryError::Duplicate(_))));

        let mut wrong_key = sample_meta("com.example.other", "inspector");
        wrong_key.panel_id = "inspector".into();
        let err = reg.register(Source::Plugin("com.example.p".into()), wrong_key);
        assert!(matches!(err, Err(RegistryError::InvalidNamespace { .. })));

        reg.unregister_source(&Source::Plugin("com.example.p".into()));
        assert!(reg.is_empty());
        assert_eq!(reg.revision(), 2);
    }

    #[test]
    fn parses_plugin_panel_keys() {
        assert_eq!(
            parse_plugin_panel_key("plugin:com.example.p/inspector"),
            Some(("com.example.p", "inspector"))
        );
        assert_eq!(parse_plugin_panel_key("Query"), None);
        assert_eq!(parse_plugin_panel_key("plugin:/inspector"), None);
        assert_eq!(parse_plugin_panel_key("plugin:com.example.p/a/b"), None);
    }
}
