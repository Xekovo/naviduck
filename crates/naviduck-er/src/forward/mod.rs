//! Forward engineering: export model to SQL/Script (`F-MDL-006`, 70-models-er.md §8.1).

pub mod export_dialog;
pub mod export_sql;

pub use export_dialog::open_export_model_sql_dialog;
pub use export_sql::{
    ExportObjectKind, ExportObjectSelection, ExportSqlOptions, ExportSqlResult, generate_model_sql,
    write_model_sql_atomic,
};
