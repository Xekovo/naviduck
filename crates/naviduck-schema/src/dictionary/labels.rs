//! Caller-supplied localized labels for the shared HTML data dictionary renderer.
//! Keeping strings here frees `naviduck-schema` from any `rust-i18n` dependency.

#[derive(Clone, Debug, Default)]
pub struct DictionaryLabels {
    pub kind_table: String,
    pub kind_view: String,
    pub kind_materialized_view: String,
    pub kind_function: String,
    pub kind_procedure: String,
    pub kind_entity: String,
    pub kind_relationships: String,
    pub sec_attributes: String,
    pub fields: String,
    pub col_field_name: String,
    pub col_field_type: String,
    pub col_not_null: String,
    pub col_default: String,
    pub col_comment: String,
    pub col_indexed: String,
    pub indexes: String,
    pub foreign_keys: String,
    pub col_from: String,
    pub col_to: String,
    pub col_cardinality: String,
    pub checks: String,
    pub col_references: String,
    pub col_definition: String,
    pub model_summary: String,
    pub tab_toc: String,
    pub definition_heading: String,
    pub generated_by: String,
}
