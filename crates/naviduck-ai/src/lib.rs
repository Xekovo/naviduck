//! AI Assistant configuration, streaming HTTP/SSE client, chat pane, and Ask/Fix AI (`110-ai-assistant.md`).

// The Action derive macro emits `gpui::` paths
extern crate gpui_kit as gpui;

rust_i18n::i18n!("locales", fallback = "en");
const _: &str = include_str!("../locales/ai.yml");

pub mod client;
pub mod model_chooser;
pub mod prefs;

use gpui_kit::App;

pub use prefs::AiPreferencesPage;

pub fn init(cx: &mut App) {
    let _ = _rust_i18n_backend();
    let _ = cx;
}

#[cfg(test)]
mod tests {
    #[test]
    fn locale_loads_en_and_zh() {
        rust_i18n::set_locale("zh-CN");
        assert_eq!(rust_i18n::t!("ai.prefs.section_assistant"), "AI 助手");
        rust_i18n::set_locale("en");
        assert_eq!(rust_i18n::t!("ai.prefs.section_assistant"), "AI Assistant");
    }
}
