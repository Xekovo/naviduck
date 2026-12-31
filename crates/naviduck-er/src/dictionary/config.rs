//! Re-exports of shared data dictionary configuration types from `naviduck-schema`
//! plus `.nmodel` `DataDictionaryDoc` serialization adapters.

pub use naviduck_schema::dictionary::config::{
    BodyConfig, CoverBackgroundMode, CoverConfig, DataDictionaryConfig, DictFontStyle,
    DictionaryTemplate, EmbeddedImageConfig, HeaderFooterConfig, PaperConfig,
};

use crate::document::DataDictionaryDoc;

pub fn config_from_doc(doc: &DataDictionaryDoc) -> DataDictionaryConfig {
    DataDictionaryConfig::from_json_value(&doc.config, &doc.template)
}

pub fn write_config_to_doc(cfg: &DataDictionaryConfig, doc: &mut DataDictionaryDoc) {
    doc.template = cfg.template.key().to_string();
    doc.config = cfg.apply_to_json_value();
}
