//! Serializable data dictionary configuration shared between M7 `.nmodel` workspaces
//! and M8 `.transfer/data-dictionary/` profiles (`F-MDL-010`, `F-TOOL-004`).

use std::collections::HashSet;

use naviduck_util::diagram::{PaperOrientation, PaperSize, PaperSpec};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictionaryTemplate {
    #[default]
    Standard,
    Simple,
    Modern,
    Detailed,
}

impl DictionaryTemplate {
    pub const ALL: [Self; 4] = [Self::Standard, Self::Simple, Self::Modern, Self::Detailed];

    pub fn key(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Simple => "simple",
            Self::Modern => "modern",
            Self::Detailed => "detailed",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "simple" => Self::Simple,
            "modern" => Self::Modern,
            "detailed" => Self::Detailed,
            _ => Self::Standard,
        }
    }

    pub fn accent_hex(self) -> &'static str {
        match self {
            Self::Standard => "#1d4ed8",
            Self::Simple => "#334155",
            Self::Modern => "#0f766e",
            Self::Detailed => "#4338ca",
        }
    }

    pub fn header_bg_hex(self) -> &'static str {
        match self {
            Self::Standard => "#eff6ff",
            Self::Simple => "#f8fafc",
            Self::Modern => "#f0fdfa",
            Self::Detailed => "#eef2ff",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverBackgroundMode {
    #[default]
    Default,
    Custom,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedImageConfig {
    pub mime: String,
    pub data_base64: String,
}

impl EmbeddedImageConfig {
    pub fn data_uri(&self) -> String {
        format!("data:{};base64,{}", self.mime, self.data_base64)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictFontStyle {
    pub family: String,
    pub size_pt: f32,
    pub color_hex: String,
    pub bold: bool,
    pub italic: bool,
}

impl Default for DictFontStyle {
    fn default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            size_pt: 11.0,
            color_hex: "#1f2937".to_string(),
            bold: false,
            italic: false,
        }
    }
}

impl DictFontStyle {
    pub fn title_default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            size_pt: 28.0,
            color_hex: "#111827".to_string(),
            bold: true,
            italic: false,
        }
    }

    pub fn subtitle_default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            size_pt: 14.0,
            color_hex: "#4b5563".to_string(),
            bold: false,
            italic: false,
        }
    }

    pub fn footer_default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            size_pt: 9.5,
            color_hex: "#6b7280".to_string(),
            bold: false,
            italic: false,
        }
    }

    pub fn heading_default() -> Self {
        Self {
            family: "sans-serif".to_string(),
            size_pt: 15.0,
            color_hex: "#1e3a8a".to_string(),
            bold: true,
            italic: false,
        }
    }

    pub fn css_font_family(&self) -> &'static str {
        match self.family.as_str() {
            "serif" => "Georgia, 'Songti SC', 'SimSun', serif",
            "mono" => "Menlo, Monaco, Consolas, monospace",
            _ => "-apple-system, BlinkMacSystemFont, 'PingFang SC', 'Microsoft YaHei', sans-serif",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoverConfig {
    pub include_cover: bool,
    pub header_logo: Option<EmbeddedImageConfig>,
    pub cover_header: String,
    pub cover_title: String,
    pub cover_subtitle: String,
    pub cover_notes: String,
    pub background_mode: CoverBackgroundMode,
    pub background_image: Option<EmbeddedImageConfig>,
    pub cover_footer: String,
}

impl Default for CoverConfig {
    fn default() -> Self {
        Self {
            include_cover: true,
            header_logo: None,
            cover_header: "Data Dictionary".to_string(),
            cover_title: String::new(),
            cover_subtitle: "Database Model Documentation".to_string(),
            cover_notes: String::new(),
            background_mode: CoverBackgroundMode::Default,
            background_image: None,
            cover_footer: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeaderFooterConfig {
    pub include_breadcrumb_header: bool,
    pub title_font: DictFontStyle,
    pub subtitle_font: DictFontStyle,
    pub include_left_footer: bool,
    pub left_footer_text: String,
    pub include_page_number_right_footer: bool,
    pub footer_font: DictFontStyle,
}

impl Default for HeaderFooterConfig {
    fn default() -> Self {
        Self {
            include_breadcrumb_header: true,
            title_font: DictFontStyle::title_default(),
            subtitle_font: DictFontStyle::subtitle_default(),
            include_left_footer: true,
            left_footer_text: "Generated by Naviduck".to_string(),
            include_page_number_right_footer: true,
            footer_font: DictFontStyle::footer_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyConfig {
    pub include_introduction: bool,
    pub introduction_text: String,
    pub show_database_schema: bool,
    pub show_table_comments: bool,
    pub show_columns: bool,
    pub show_indexes: bool,
    pub show_foreign_keys: bool,
    pub show_checks: bool,
    pub show_views: bool,
    pub show_routines: bool,
    pub all_objects: bool,
    pub selected_object_ids: Vec<Uuid>,
    pub heading_font: DictFontStyle,
    pub body_font: DictFontStyle,
}

impl Default for BodyConfig {
    fn default() -> Self {
        Self {
            include_introduction: true,
            introduction_text: String::new(),
            show_database_schema: true,
            show_table_comments: true,
            show_columns: true,
            show_indexes: true,
            show_foreign_keys: true,
            show_checks: true,
            show_views: true,
            show_routines: true,
            all_objects: true,
            selected_object_ids: Vec::new(),
            heading_font: DictFontStyle::heading_default(),
            body_font: DictFontStyle::default(),
        }
    }
}

impl BodyConfig {
    pub fn includes_object(&self, id: Uuid) -> bool {
        self.all_objects || self.selected_object_ids.contains(&id)
    }

    pub fn selected_set(&self) -> HashSet<Uuid> {
        self.selected_object_ids.iter().copied().collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaperConfig {
    pub size: PaperSize,
    pub orientation: PaperOrientation,
    pub custom_width_pt: f32,
    pub custom_height_pt: f32,
    pub margin_top_mm: f32,
    pub margin_bottom_mm: f32,
    pub margin_left_mm: f32,
    pub margin_right_mm: f32,
    pub background_color_hex: Option<String>,
    pub background_image: Option<EmbeddedImageConfig>,
}

impl Default for PaperConfig {
    fn default() -> Self {
        Self {
            size: PaperSize::A4,
            orientation: PaperOrientation::Portrait,
            custom_width_pt: 595.0,
            custom_height_pt: 842.0,
            margin_top_mm: 16.0,
            margin_bottom_mm: 16.0,
            margin_left_mm: 16.0,
            margin_right_mm: 16.0,
            background_color_hex: None,
            background_image: None,
        }
    }
}

impl PaperConfig {
    pub fn css_page_size(&self) -> String {
        let spec = PaperSpec {
            size: self.size,
            orientation: self.orientation,
            custom_width: self.custom_width_pt,
            custom_height: self.custom_height_pt,
        };
        let dims = spec.dimensions_pt();
        match self.size {
            PaperSize::A4 => match self.orientation {
                PaperOrientation::Portrait => "A4 portrait".to_string(),
                PaperOrientation::Landscape => "A4 landscape".to_string(),
            },
            PaperSize::Letter => match self.orientation {
                PaperOrientation::Portrait => "letter portrait".to_string(),
                PaperOrientation::Landscape => "letter landscape".to_string(),
            },
            PaperSize::A3 => match self.orientation {
                PaperOrientation::Portrait => "A3 portrait".to_string(),
                PaperOrientation::Landscape => "A3 landscape".to_string(),
            },
            PaperSize::A5 => match self.orientation {
                PaperOrientation::Portrait => "A5 portrait".to_string(),
                PaperOrientation::Landscape => "A5 landscape".to_string(),
            },
            PaperSize::Custom => format!("{:.0}pt {:.0}pt", dims.width, dims.height),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DataDictionaryConfig {
    pub model_id: Option<Uuid>,
    pub template: DictionaryTemplate,
    pub cover: CoverConfig,
    pub include_toc: bool,
    pub header_footer: HeaderFooterConfig,
    pub body: BodyConfig,
    pub paper: PaperConfig,
}

impl Default for DataDictionaryConfig {
    fn default() -> Self {
        Self {
            model_id: None,
            template: DictionaryTemplate::Standard,
            cover: CoverConfig::default(),
            include_toc: true,
            header_footer: HeaderFooterConfig::default(),
            body: BodyConfig::default(),
            paper: PaperConfig::default(),
        }
    }
}

impl DataDictionaryConfig {
    /// Deserializes a [`DataDictionaryConfig`] from a stored JSON value, falling back to
    /// `fallback_template` when `value` has no explicit `"template"` field.
    pub fn from_json_value(value: &serde_json::Value, fallback_template: &str) -> Self {
        let mut cfg: Self = if value.is_null() || value.as_object().is_some_and(|m| m.is_empty()) {
            Self::default()
        } else {
            serde_json::from_value(value.clone()).unwrap_or_default()
        };
        if value.get("template").is_none() {
            cfg.template = DictionaryTemplate::from_key(fallback_template);
        }
        cfg
    }

    /// Parses a stored JSON value strictly, returning an error if the JSON shape is malformed.
    pub fn try_from_json_value(
        value: &serde_json::Value,
        fallback_template: &str,
    ) -> Result<Self, serde_json::Error> {
        let mut cfg: Self = if value.is_null() || value.as_object().is_some_and(|m| m.is_empty()) {
            Self::default()
        } else {
            serde_json::from_value(value.clone())?
        };
        if value.get("template").is_none() {
            cfg.template = DictionaryTemplate::from_key(fallback_template);
        }
        Ok(cfg)
    }

    /// Serializes this configuration into a JSON value for `.nmodel` or `.transfer` storage.
    pub fn apply_to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::Value::Object(Default::default()))
    }

    pub fn apply_template_presets(&mut self, template: DictionaryTemplate) {
        self.template = template;
        match template {
            DictionaryTemplate::Standard => {
                self.cover.include_cover = true;
                self.cover.background_mode = CoverBackgroundMode::Default;
                self.include_toc = true;
                self.header_footer.title_font.color_hex = "#1e3a8a".to_string();
                self.header_footer.title_font.family = "sans-serif".to_string();
                self.body.heading_font.color_hex = "#1d4ed8".to_string();
                self.body.body_font.size_pt = 11.0;
                self.body.show_indexes = true;
                self.body.show_foreign_keys = true;
                self.body.show_checks = true;
            }
            DictionaryTemplate::Simple => {
                self.cover.include_cover = false;
                self.cover.background_mode = CoverBackgroundMode::None;
                self.include_toc = true;
                self.header_footer.title_font.color_hex = "#111827".to_string();
                self.header_footer.title_font.family = "sans-serif".to_string();
                self.body.heading_font.color_hex = "#334155".to_string();
                self.body.body_font.size_pt = 10.5;
            }
            DictionaryTemplate::Modern => {
                self.cover.include_cover = true;
                self.cover.background_mode = CoverBackgroundMode::Default;
                self.include_toc = true;
                self.header_footer.title_font.color_hex = "#0f766e".to_string();
                self.header_footer.title_font.family = "sans-serif".to_string();
                self.body.heading_font.color_hex = "#0f766e".to_string();
                self.body.body_font.size_pt = 11.0;
            }
            DictionaryTemplate::Detailed => {
                self.cover.include_cover = true;
                self.cover.background_mode = CoverBackgroundMode::Default;
                self.include_toc = true;
                self.header_footer.title_font.color_hex = "#312e81".to_string();
                self.header_footer.title_font.family = "serif".to_string();
                self.body.heading_font.color_hex = "#4338ca".to_string();
                self.body.body_font.size_pt = 11.0;
                self.body.include_introduction = true;
                self.body.show_database_schema = true;
                self.body.show_table_comments = true;
                self.body.show_columns = true;
                self.body.show_indexes = true;
                self.body.show_foreign_keys = true;
                self.body.show_checks = true;
                self.body.show_views = true;
                self.body.show_routines = true;
            }
        }
    }
}
