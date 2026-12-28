//! SQL dialects and one dialect-aware scanner shared by every SQL consumer.
//!
//! Statement splitting, `[$name]` parameter scanning, the format menu, the table viewer's
//! filter parser and the table designer all read the same [`span`] list, so one script cannot be
//! read two different ways. No UI and no drivers here.

pub mod completion;
pub mod definition;
pub mod dialect;
pub mod keywords;
pub mod security;
pub mod span;
pub mod splitter;

pub use dialect::{
    ColumnType, ConstraintKind, ContextSelection, Dialect, DialectFeatures, ExplainStyle,
    TableOptionStyle, TypeArgs, rename_create_table, strip_definer,
};
pub use span::Lex;
