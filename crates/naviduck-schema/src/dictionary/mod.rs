//! Shared data dictionary configuration, neutral render model, and self-contained HTML renderer
//! (`F-MDL-010`, `F-TOOL-004`, 81-data-dictionary.md §2).
//!
//! Pure Rust with zero GPUI or `rust-i18n` dependencies: callers supply localized [`DictionaryLabels`]
//! and convert either M7 ER workspaces or M8 live database metadata into [`DictionaryRenderModel`].

pub mod config;
pub mod labels;
pub mod model;
pub mod render;

pub use config::{
    BodyConfig, CoverBackgroundMode, CoverConfig, DataDictionaryConfig, DictFontStyle,
    DictionaryTemplate, EmbeddedImageConfig, HeaderFooterConfig, PaperConfig,
};
pub use labels::DictionaryLabels;
pub use model::{
    BulletItem, DictionaryBlock, DictionaryRenderModel, DictionarySection, stable_fnv1a64,
};
pub use render::{
    default_dictionary_filename, escape_html, render_html, resolve_output_path,
    table_section_from_design, write_html_atomic,
};
