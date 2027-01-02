use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

use naviduck_model::paths;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    /// `None` means follow the system.
    pub fn is_dark(self) -> Option<bool> {
        match self {
            Self::System => None,
            Self::Light => Some(false),
            Self::Dark => Some(true),
        }
    }
}

/// Which theme pair to load. Light and dark still come from [`Appearance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeFamily {
    Naviduck,
    #[default]
    Default,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    ZhCn,
    En,
}

impl Language {
    /// The rust-i18n locale.
    pub fn locale(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::En => "en",
            Self::System => {
                let sys = std::env::var("LANG").unwrap_or_default();
                if system_prefers_chinese(&sys) {
                    "zh-CN"
                } else {
                    "en"
                }
            }
        }
    }
}

/// How data rows are tinted (F-PREF-005). `Alternate` matches the grid's built-in stripe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowShade {
    #[default]
    None,
    Alternate,
    EveryThird,
}

impl RowShade {
    /// Whether data row `row` (0 is the first) gets the alternate background.
    pub fn paints(self, row: usize) -> bool {
        match self {
            Self::None => false,
            Self::Alternate => row % 2 == 1,
            Self::EveryThird => row % 3 == 2,
        }
    }
}

/// Where a query editor shows its results (View > Results, 31-query-results.md §4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultsPosition {
    #[default]
    Below,
    Beside,
    NewPage,
}

/// The results tab shown after a run (View > Show After Execution).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowAfterRun {
    #[default]
    Result,
    Messages,
    Summary,
}

/// Header fields shown in the history log viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryHeader {
    pub date: bool,
    pub time: bool,
    pub server: bool,
    pub session: bool,
    pub kind: bool,
    pub elapsed: bool,
}

impl Default for HistoryHeader {
    fn default() -> Self {
        Self {
            date: true,
            time: true,
            server: true,
            session: true,
            kind: true,
            elapsed: true,
        }
    }
}

/// Syntax colors chosen on the Editor page, as `#rrggbb` per token key (`text`, `keyword`,
/// `comment`, `string`, `number`, `background`). A missing key keeps the theme color.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyntaxColors {
    pub light: std::collections::BTreeMap<String, String>,
    pub dark: std::collections::BTreeMap<String, String>,
}

fn system_prefers_chinese(lang: &str) -> bool {
    if lang.starts_with("zh") {
        return true;
    }
    // GUI apps usually start without LANG; `sys-locale` reads the platform's
    // preferred languages on macOS and Windows and LANG/LC_ALL elsewhere.
    sys_locale::get_locale().is_some_and(|locale| locale.starts_with("zh"))
}

fn default_show_system_objects() -> bool {
    true
}

fn default_true() -> bool {
    true
}

/// External editor and CLI executable paths configured in Preferences > Environment (`F-PREF-009`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvironmentSettings {
    /// Custom external editor app or binary used by "Open with External Editor".
    pub external_editor: Option<String>,
    pub mysqldump_path: Option<String>,
    pub pg_dump_path: Option<String>,
    pub sqlite3_dylib_path: Option<String>,
    pub sqlplus_path: Option<String>,
    pub mongosh_path: Option<String>,
    pub mongodump_path: Option<String>,
    pub mongorestore_path: Option<String>,
    pub mongoimport_path: Option<String>,
    pub mongoexport_path: Option<String>,
    #[serde(default = "default_true")]
    pub use_bundled_oci: bool,
    pub oracle_home: Option<String>,
    pub tns_admin: Option<String>,
}

impl Default for EnvironmentSettings {
    fn default() -> Self {
        Self {
            external_editor: None,
            mysqldump_path: None,
            pg_dump_path: None,
            sqlite3_dylib_path: None,
            sqlplus_path: None,
            mongosh_path: None,
            mongodump_path: None,
            mongorestore_path: None,
            mongoimport_path: None,
            mongoexport_path: None,
            use_bundled_oci: true,
            oracle_home: None,
            tns_admin: None,
        }
    }
}

/// Result of launching a file via [`open_in_external_editor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalLaunch {
    UseSystemDefault,
    LaunchedCustom,
}

/// Resolves the command and arguments for launching `file` in a user-configured external editor.
pub fn resolve_external_editor_command(
    editor_path: &str,
    file: &std::path::Path,
) -> Result<(std::path::PathBuf, Vec<String>), String> {
    let trimmed = editor_path.trim();
    if trimmed.is_empty() {
        return Err("External editor path is empty.".to_string());
    }
    let expanded = paths::expand_home(trimmed);
    if !expanded.exists() {
        return Err(format!(
            "External editor does not exist: {}",
            expanded.display()
        ));
    }
    if cfg!(target_os = "macos")
        && (expanded
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
            || expanded.is_dir())
    {
        return Ok((
            std::path::PathBuf::from("open"),
            vec![
                "-a".to_string(),
                expanded.to_string_lossy().into_owned(),
                file.to_string_lossy().into_owned(),
            ],
        ));
    }
    Ok((expanded, vec![file.to_string_lossy().into_owned()]))
}

/// Launches `file` with the configured external editor when set, or tells the caller to use the
/// platform default opener.
pub fn open_in_external_editor(file: &std::path::Path, cx: &App) -> Result<ExternalLaunch, String> {
    let Some(editor) = Settings::global(cx)
        .environment
        .external_editor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(ExternalLaunch::UseSystemDefault);
    };
    let (program, args) = resolve_external_editor_command(editor, file)?;
    std::process::Command::new(&program)
        .args(&args)
        .spawn()
        .map_err(|err| format!("Failed to launch {}: {err}", program.display()))?;
    Ok(ExternalLaunch::LaunchedCustom)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiEnterAction {
    #[default]
    SendMessage,
    NewLine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskAiLanguage {
    #[default]
    FollowApp,
    ZhCn,
    ZhTw,
    En,
    Ja,
    Ko,
}

impl AskAiLanguage {
    pub const ALL: &'static [Self] = &[
        Self::FollowApp,
        Self::ZhCn,
        Self::ZhTw,
        Self::En,
        Self::Ja,
        Self::Ko,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Self::FollowApp => "follow_app",
            Self::ZhCn => "zh_cn",
            Self::ZhTw => "zh_tw",
            Self::En => "en",
            Self::Ja => "ja",
            Self::Ko => "ko",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|l| l.slug() == slug)
    }

    /// Instruction injected into Ask AI / Fix AI system prompts for the response language.
    pub fn response_language_name(self, app_locale: &str) -> &'static str {
        match self {
            Self::FollowApp => {
                if app_locale.starts_with("zh") {
                    "Simplified Chinese"
                } else {
                    "English"
                }
            }
            Self::ZhCn => "Simplified Chinese",
            Self::ZhTw => "Traditional Chinese",
            Self::En => "English",
            Self::Ja => "Japanese",
            Self::Ko => "Korean",
        }
    }
}

fn default_context_window_limit() -> u32 {
    16_000
}

fn default_auto_compact_ratio() -> u8 {
    80
}

/// AI Assistant preferences saved in `settings.json` (`F-AI-001`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiPreferences {
    #[serde(default = "default_true")]
    pub show_ai_features: bool,
    #[serde(default = "default_true")]
    pub enable_ai_assistant: bool,
    pub enter_action: AiEnterAction,
    pub enable_compare: bool,
    pub ask_ai_language: AskAiLanguage,
    #[serde(default = "default_context_window_limit")]
    pub context_window_limit: u32,
    pub auto_compact_enabled: bool,
    #[serde(default = "default_auto_compact_ratio")]
    pub auto_compact_ratio: u8,
    pub active_assistant_id: Option<String>,
}

impl Default for AiPreferences {
    fn default() -> Self {
        Self {
            show_ai_features: true,
            enable_ai_assistant: true,
            enter_action: AiEnterAction::SendMessage,
            enable_compare: false,
            ask_ai_language: AskAiLanguage::FollowApp,
            context_window_limit: default_context_window_limit(),
            auto_compact_enabled: false,
            auto_compact_ratio: default_auto_compact_ratio(),
            active_assistant_id: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub appearance: Appearance,
    /// Naviduck (Navicat) or gpui-kit's Default (shadcn). Missing means Default.
    pub theme: ThemeFamily,
    pub language: Language,
    /// Open the connections marked "auto connect" at startup
    pub auto_connect_on_startup: bool,
    /// General: list object categories under each database or schema in the navigator
    pub show_schema_objects: bool,
    /// General: show fields, indexes, foreign keys and triggers under tables in the navigator
    pub show_table_children: bool,
    /// General: list system databases, schemas and `sqlite_` objects. Missing means shown.
    #[serde(default = "default_show_system_objects")]
    pub show_system_objects: bool,
    /// Tabs: open editors in a new window instead of a new tab
    pub open_in_new_window: bool,
    /// Tabs: editors reopened at startup (the startup screen), as dock panel states
    pub startup_tabs: Vec<serde_json::Value>,
    /// Records: limit the records loaded per page
    pub limit_records: bool,
    pub records_per_page: u64,
    /// Records: begin a transaction automatically when a table viewer opens
    pub auto_begin_transaction: bool,
    /// Reload the page after a successful commit so generated values show up.
    pub sync_record: bool,
    /// A single click starts editing; otherwise a double-click or Return does.
    pub click_to_edit: bool,
    /// When false, the grid uses `grid_font_pt` instead of the interface font size.
    /// ponytail: size only — there is no system font panel, so the family stays the default.
    pub use_default_grid_font: bool,
    pub grid_font_pt: f32,
    pub row_shade: RowShade,
    /// Objects tab detail view: hidden property columns per object kind ("Choose Columns")
    pub object_hidden_columns: std::collections::BTreeMap<String, Vec<String>>,

    // Query editor and results (30-query-editor.md, 31-query-results.md)
    /// Run: keep going after a failed statement
    pub continue_on_error: bool,
    /// Run: leave previous result and explain tabs in place (31 §2)
    pub keep_results: bool,
    pub results_position: ResultsPosition,
    pub show_after_run: ShowAfterRun,
    /// MySQL / MariaDB: profile the run and diff the session status
    pub show_profile: bool,
    /// Editor height (or width beside the results) in pixels after the user dragged the divider,
    /// for every query editor; `None` splits evenly
    pub editor_split: Option<f32>,
    /// Beautify SQL options: short parentheses length and uppercase keywords
    pub beautify_max_inline: usize,
    pub beautify_uppercase: bool,

    // Editor page (F-PREF-004)
    /// Above this many megabytes the editor turns plain text, without completion
    pub highlight_limit_mb: u32,
    pub show_line_numbers: bool,
    pub code_folding: bool,
    pub bracket_highlight: bool,
    pub syntax_highlight: bool,
    pub insert_spaces: bool,
    pub tab_width: u8,
    pub word_wrap: bool,
    /// When false, the editor uses `editor_font_pt`. ponytail: size only, like the grid font.
    pub use_default_editor_font: bool,
    pub editor_font_pt: f32,
    pub syntax_colors: SyntaxColors,

    // Code completion page (F-PREF-006)
    pub code_completion: bool,
    pub auto_update_outline: bool,
    pub outline_system_objects: bool,
    pub auto_select_first: bool,

    /// Auto recovery page (F-PREF-008): seconds between autosaves; `None` is "Never"
    pub autosave_secs: Option<u32>,
    /// Auto recovery page (F-PREF-008): seconds between model workspace autosaves; `None` is "Never"
    pub model_autosave_secs: Option<u32>,

    pub history_header: HistoryHeader,

    // Advanced page (F-PREF-010)
    /// Log folder; `None` is the default (`paths::log_dir`)
    pub log_dir: Option<String>,
    /// The app log records debug messages
    pub diagnostic_log: bool,

    /// Startup update check. A manual check ignores this.
    pub auto_update_check: bool,
    /// `None` follows the build: on for a nightly build, off for a stable one.
    pub update_prerelease: Option<bool>,
    /// Unix seconds of the last successful update check. A failure leaves this unset.
    pub update_checked_unix: Option<i64>,

    // Environment page (F-PREF-009)
    pub environment: EnvironmentSettings,

    // AI Assistant page (F-AI-001)
    pub ai: AiPreferences,

    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            appearance: Appearance::System,
            theme: ThemeFamily::Default,
            language: Language::System,
            auto_connect_on_startup: true,
            show_schema_objects: true,
            show_table_children: true,
            show_system_objects: true,
            open_in_new_window: false,
            startup_tabs: Vec::new(),
            limit_records: true,
            records_per_page: 1000,
            auto_begin_transaction: false,
            sync_record: true,
            click_to_edit: false,
            use_default_grid_font: true,
            grid_font_pt: 13.,
            row_shade: RowShade::None,
            object_hidden_columns: Default::default(),
            continue_on_error: false,
            keep_results: false,
            results_position: ResultsPosition::Below,
            show_after_run: ShowAfterRun::Result,
            show_profile: false,
            editor_split: None,
            beautify_max_inline: 50,
            beautify_uppercase: true,
            highlight_limit_mb: 10,
            show_line_numbers: true,
            code_folding: true,
            bracket_highlight: true,
            syntax_highlight: true,
            insert_spaces: false,
            tab_width: 4,
            word_wrap: false,
            use_default_editor_font: true,
            editor_font_pt: 12.,
            syntax_colors: SyntaxColors::default(),
            code_completion: true,
            auto_update_outline: true,
            outline_system_objects: false,
            auto_select_first: true,
            autosave_secs: Some(30),
            model_autosave_secs: Some(30),
            history_header: HistoryHeader::default(),
            log_dir: None,
            diagnostic_log: false,
            auto_update_check: true,
            update_prerelease: None,
            update_checked_unix: None,
            environment: EnvironmentSettings::default(),
            ai: AiPreferences::default(),
            extra: Default::default(),
        }
    }
}

impl Global for Settings {}

impl Settings {
    fn path() -> std::path::PathBuf {
        paths::config_dir().join("settings.json")
    }

    /// Grid font sizes the Records page accepts, in points.
    pub const GRID_FONT_PT: std::ops::RangeInclusive<f32> = 8.0..=72.0;

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    fn load_from(path: &std::path::Path) -> Self {
        naviduck_model::json_store::JsonStore::new(path).load()
    }

    pub fn save(&self) {
        naviduck_model::json_store::JsonStore::new(Self::path()).save_lossy(self);
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// The folder for the app log and QueryExec.log.
    pub fn log_dir(&self) -> std::path::PathBuf {
        self.log_dir
            .as_deref()
            .filter(|d| !d.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(paths::log_dir)
    }

    /// At most one automatic check in this many seconds.
    pub const UPDATE_CHECK_INTERVAL_SECS: i64 = 2 * 24 * 60 * 60;

    /// Whether a check at `now_unix` should run. Manual checks do not call this.
    pub fn update_check_due(&self, now_unix: i64) -> bool {
        if !self.auto_update_check {
            return false;
        }
        match self.update_checked_unix {
            None => true,
            Some(then) => now_unix.saturating_sub(then) >= Self::UPDATE_CHECK_INTERVAL_SECS,
        }
    }

    /// Pre-release and nightly channel. `None` means "follow the build".
    pub fn include_prerelease(&self, nightly_build: bool) -> bool {
        self.update_prerelease.unwrap_or(nightly_build)
    }

    /// Changes the settings and saves them right away.
    pub fn update(cx: &mut App, f: impl FnOnce(&mut Self)) {
        let settings = cx.global_mut::<Self>();
        f(settings);
        settings.save();
    }
}

pub(crate) fn init_with(cx: &mut App, settings: Settings) {
    cx.set_global(settings);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_file_is_backed_up_before_defaults_replace_it() {
        let dir = std::env::temp_dir().join(format!("naviduck-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"row_shade":"not-a-variant"}"#).unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        let backup = std::fs::read_to_string(dir.join("settings.json.bak")).unwrap();
        assert!(backup.contains("not-a-variant"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_unknown_fields_and_defaults_missing_ones() {
        let s: Settings = serde_json::from_str(r#"{"appearance":"dark","future":1}"#).unwrap();
        assert_eq!(s.appearance, Appearance::Dark);
        assert_eq!(s.theme, ThemeFamily::Default);
        assert_eq!(s.language, Language::System);
        assert!(s.auto_connect_on_startup);
        assert!(s.show_schema_objects);
        assert!(s.show_table_children);
        assert!(s.sync_record);
        assert!(!s.click_to_edit);
        assert!(s.use_default_grid_font);
        assert_eq!(s.grid_font_pt, 13.);
        assert_eq!(s.row_shade, RowShade::None);
        assert!(s.show_system_objects);
        let back = serde_json::to_string(&s).unwrap();
        assert!(back.contains("\"future\":1"));
    }

    #[test]
    fn theme_defaults_to_default_and_reads_naviduck() {
        let missing: Settings = serde_json::from_str(r#"{"appearance":"dark"}"#).unwrap();
        assert_eq!(missing.theme, ThemeFamily::Default);
        assert!(missing.show_system_objects);
        let chosen: Settings = serde_json::from_str(r#"{"theme":"naviduck"}"#).unwrap();
        assert_eq!(chosen.theme, ThemeFamily::Naviduck);
        let hidden: Settings = serde_json::from_str(r#"{"show_system_objects":false}"#).unwrap();
        assert!(!hidden.show_system_objects);
    }

    #[test]
    fn row_shade_paints_the_matching_rows() {
        assert!(!RowShade::None.paints(1));
        assert!(RowShade::Alternate.paints(1));
        assert!(!RowShade::Alternate.paints(0));
        assert!(RowShade::EveryThird.paints(2));
        assert!(!RowShade::EveryThird.paints(1));
    }

    #[test]
    fn update_check_waits_two_days_unless_turned_off() {
        let mut s = Settings::default();
        assert!(s.auto_update_check);
        assert!(s.update_prerelease.is_none());
        assert!(s.update_check_due(1_000));
        assert!(!s.include_prerelease(false));
        assert!(s.include_prerelease(true));
        s.update_checked_unix = Some(1_000);
        assert!(!s.update_check_due(1_000 + Settings::UPDATE_CHECK_INTERVAL_SECS - 1));
        assert!(s.update_check_due(1_000 + Settings::UPDATE_CHECK_INTERVAL_SECS));
        s.auto_update_check = false;
        assert!(!s.update_check_due(1_000 + Settings::UPDATE_CHECK_INTERVAL_SECS));
        s.update_prerelease = Some(true);
        assert!(s.include_prerelease(false));
    }

    #[test]
    fn explicit_language_locale() {
        assert_eq!(Language::ZhCn.locale(), "zh-CN");
        assert_eq!(Language::En.locale(), "en");
        assert!(system_prefers_chinese("zh_CN.UTF-8"));
    }

    #[test]
    fn environment_settings_default_and_resolve_external_editor() {
        let s: Settings = serde_json::from_str(r#"{"appearance":"dark"}"#).unwrap();
        assert!(s.environment.use_bundled_oci);
        assert_eq!(s.environment.external_editor, None);

        let dir = std::env::temp_dir().join(format!("naviduck-env-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let editor_bin = dir.join("fake-editor");
        std::fs::write(&editor_bin, "#!/bin/sh\n").unwrap();
        let target_sql = dir.join("query.sql");

        let (prog, args) =
            resolve_external_editor_command(&editor_bin.display().to_string(), &target_sql)
                .unwrap();
        assert_eq!(prog, editor_bin);
        assert_eq!(args, vec![target_sql.to_string_lossy().into_owned()]);

        let missing = dir.join("missing-editor");
        assert!(
            resolve_external_editor_command(&missing.display().to_string(), &target_sql).is_err()
        );

        #[cfg(target_os = "macos")]
        {
            let app_bundle = dir.join("TextEdit.app");
            std::fs::create_dir_all(&app_bundle).unwrap();
            let (prog, args) =
                resolve_external_editor_command(&app_bundle.display().to_string(), &target_sql)
                    .unwrap();
            assert_eq!(prog, std::path::PathBuf::from("open"));
            assert_eq!(
                args,
                vec![
                    "-a".to_string(),
                    app_bundle.to_string_lossy().into_owned(),
                    target_sql.to_string_lossy().into_owned(),
                ]
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
