//! Model data dictionary configuration, self-contained HTML generation, and editor UI
//! (`F-MDL-010`, 70-models-er.md §12).

pub mod adapter;
pub mod config;
pub mod editor;
pub mod render;

pub use config::{
    BodyConfig, CoverBackgroundMode, CoverConfig, DataDictionaryConfig, DictFontStyle,
    DictionaryTemplate, EmbeddedImageConfig, HeaderFooterConfig, PaperConfig, config_from_doc,
    write_config_to_doc,
};
pub use editor::DictionaryEditorView;
pub use render::{
    DictionaryGenerateOptions, DictionaryGenerateResult, default_dictionary_filename,
    generate_dictionary_file, render_dictionary_html, resolve_output_path,
};
