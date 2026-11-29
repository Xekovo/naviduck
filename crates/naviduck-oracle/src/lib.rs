//! Oracle's synchronous Thin protocol runs exclusively on blocking workers.

mod dialect;
mod driver;
mod metadata;

pub use dialect::OracleDialect;
pub use driver::OracleDriver;

rust_i18n::i18n!("locales", fallback = "en");
