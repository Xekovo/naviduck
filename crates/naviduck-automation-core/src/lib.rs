//! Non-GPUI core engines for M9:
//! - `.ndbak` v1 streaming archive reader/writer (gzip + optional Argon2id + XChaCha20-Poly1305)
//! - Built-in database backup (`F-AUTO-001`)
//! - Database restore (`F-AUTO-002`)
//! - Offline SQL extraction (`F-QRY-017`)
//! - Data Generation (`F-TOOL-006`)

pub mod backup;
pub mod batch;
pub mod datagen;
pub mod error;
pub mod extract_sql;
pub mod ndbak;
pub mod restore;
pub mod schedule;
pub mod smtp;

pub use error::AutomationError;
