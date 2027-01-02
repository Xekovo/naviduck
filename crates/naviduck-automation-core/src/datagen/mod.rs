//! Pure non-GPUI Data Generation engine (`F-TOOL-006`, `91-data-generation.md`).

mod corpus;
pub mod generators;
pub mod regex_gen;
pub mod runner;

pub use generators::{
    ColumnMeta, CompiledColumnGenerator, FkPoolMap, auto_match_generator, fk_pool_key,
    gen_luhn_card, is_valid_luhn, luhn_check_digit, parse_type_precision_scale, sql_integer_bounds,
    validate_column_config,
};
pub use regex_gen::{RegexAst, generate_from_ast, validate_regex_pattern};
pub use runner::{
    ColumnGenerationSpec, DataGenerationConfig, DataGenerationEvent, DataGenerationReport,
    TableGenerationSpec, compute_generation_order, load_fk_pools_for_table,
    load_table_columns_meta, preview_table_rows, preview_table_sql, run_data_generation,
};

#[cfg(test)]
mod tests;
