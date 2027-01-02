//! Built-in backup files (`.ndbak`, F-AUTO-001..003): stored under
//! `profiles/<connection>/<database>[/<schema>]/.backups/<name>.ndbak`.
//! Header metadata can be read offline without decrypting the payload.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::object::Scope;
use crate::paths;
use crate::queries::{self, decode_segment, encode_segment};

/// Magic prefix identifying a `.ndbak` v1 backup archive.
pub const NDBAK_MAGIC: &[u8; 8] = b"NDBAK\x01\x00\x00";

/// Maximum accepted unencrypted header JSON byte length (4 MiB guard against malformed files).
pub const MAX_HEADER_BYTES: usize = 4 * 1024 * 1024;

/// Payload compression method stored in a `.ndbak` v1 header.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NdbakCompression {
    #[default]
    Gzip,
    None,
}

/// Password-based encryption parameters stored when a `.ndbak` archive is encrypted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NdbakEncryptionMeta {
    pub kdf: String,
    pub salt_b64: String,
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub cipher: String,
}

/// Aggregate object and row statistics recorded in the `.ndbak` header.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NdbakStats {
    pub objects: usize,
    pub rows: u64,
    pub raw_bytes: u64,
}

/// Unencrypted `.ndbak` v1 header metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NdbakHeader {
    pub version: u32,
    pub backup_id: String,
    pub connection_id: String,
    pub connection_name: String,
    pub driver: String,
    pub database: String,
    pub schema: Option<String>,
    pub server_version: String,
    pub started_at: String,
    pub finished_at: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub compression: NdbakCompression,
    #[serde(default)]
    pub encrypted: NdbakEncryptedField,
    #[serde(default)]
    pub stats: NdbakStats,
}

/// Represents `"encrypted": false | { ... }` in the `.ndbak` v1 header JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NdbakEncryptedField {
    #[default]
    None,
    Encrypted(NdbakEncryptionMeta),
}

impl NdbakEncryptedField {
    pub fn is_encrypted(&self) -> bool {
        matches!(self, Self::Encrypted(_))
    }

    pub fn meta(&self) -> Option<&NdbakEncryptionMeta> {
        match self {
            Self::None => None,
            Self::Encrypted(meta) => Some(meta),
        }
    }
}

impl Serialize for NdbakEncryptedField {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_bool(false),
            Self::Encrypted(meta) => meta.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for NdbakEncryptedField {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let val = serde_json::Value::deserialize(deserializer)?;
        match val {
            serde_json::Value::Bool(false) | serde_json::Value::Null => Ok(Self::None),
            other => {
                let meta: NdbakEncryptionMeta =
                    serde_json::from_value(other).map_err(serde::de::Error::custom)?;
                Ok(Self::Encrypted(meta))
            }
        }
    }
}

/// Reads and parses the unencrypted `.ndbak` v1 header from `path`.
pub fn read_header(path: &Path) -> io::Result<NdbakHeader> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    read_header_from_reader(&mut reader).map(|(header, _)| header)
}

/// Reads the `.ndbak` v1 header and returns `(header, header_json_bytes)`.
pub fn read_header_from_reader<R: Read>(reader: &mut R) -> io::Result<(NdbakHeader, Vec<u8>)> {
    let mut magic = [0u8; 8];
    reader.read_exact(&mut magic)?;
    if &magic != NDBAK_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a valid NDBAK v1 archive",
        ));
    }
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let header_len = u32::from_le_bytes(len_buf) as usize;
    if header_len == 0 || header_len > MAX_HEADER_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid NDBAK header length",
        ));
    }
    let mut json_bytes = vec![0u8; header_len];
    reader.read_exact(&mut json_bytes)?;
    let header: NdbakHeader = serde_json::from_slice(&json_bytes)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if header.version != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported NDBAK version: {}", header.version),
        ));
    }
    Ok((header, json_bytes))
}

/// The folder holding backup archives for a database (or PostgreSQL schema).
pub fn dir(scope: &Scope) -> PathBuf {
    dir_in(&paths::config_dir(), scope)
}

pub fn dir_in(root: &Path, scope: &Scope) -> PathBuf {
    queries::dir_in(root, scope).join(".backups")
}

/// Canonical `.ndbak` file path inside `scope`'s `.backups/` folder.
pub fn path(scope: &Scope, name: &str) -> PathBuf {
    path_in(&paths::config_dir(), scope, name)
}

pub fn path_in(root: &Path, scope: &Scope, name: &str) -> PathBuf {
    dir_in(root, scope).join(format!("{}.ndbak", encode_segment(name)))
}

/// Generates a Navicat-style `YYYYMMDDHHMMSS` backup stem in local time.
pub fn default_backup_name() -> String {
    let dt = jiff::Zoned::now().datetime();
    format!(
        "{:04}{:02}{:02}{:02}{:02}{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// Resolves an output `.ndbak` path from backup settings:
/// - Empty or `use_specified == false`: `<scope>/.backups/<YYYYMMDDHHMMSS>.ndbak`
/// - Bare file name (no `/` or `\\`, not starting with `~`): `<scope>/.backups/<stem>.ndbak`
/// - Explicit path with separators or `~`: expanded user path (appending `.ndbak` when missing).
pub fn resolve_output_path(scope: &Scope, use_specified: bool, specified: &str) -> PathBuf {
    resolve_output_path_in(&paths::config_dir(), scope, use_specified, specified)
}

pub fn resolve_output_path_in(
    root: &Path,
    scope: &Scope,
    use_specified: bool,
    specified: &str,
) -> PathBuf {
    let trimmed = specified.trim();
    if !use_specified || trimmed.is_empty() {
        return path_in(root, scope, &default_backup_name());
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.starts_with('~') {
        let mut p = paths::expand_home(trimmed);
        if p.extension().is_none() {
            p.set_extension("ndbak");
        }
        return p;
    }
    let stem = trimmed.strip_suffix(".ndbak").unwrap_or(trimmed);
    path_in(root, scope, stem)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupFileInfo {
    pub name: String,
    pub modified: Option<SystemTime>,
    pub size: u64,
    pub driver: Option<String>,
    pub comment: Option<String>,
    pub encrypted: bool,
}

/// Lists `.ndbak` files saved in `scope`, sorted newest-first or case-insensitively by name.
pub fn list(scope: &Scope) -> Vec<BackupFileInfo> {
    let Ok(entries) = std::fs::read_dir(dir(scope)) else {
        return Vec::new();
    };
    let mut out: Vec<BackupFileInfo> = entries
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let stem = file.strip_suffix(".ndbak")?;
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let header = read_header(&e.path()).ok();
            Some(BackupFileInfo {
                name: decode_segment(stem),
                modified: meta.modified().ok(),
                size: meta.len(),
                driver: header.as_ref().map(|h| h.driver.clone()),
                comment: header
                    .as_ref()
                    .map(|h| h.comment.clone())
                    .filter(|c| !c.is_empty()),
                encrypted: header.is_some_and(|h| h.encrypted.is_encrypted()),
            })
        })
        .collect();
    out.sort_by_key(|b| b.name.to_lowercase());
    out
}

pub fn delete(scope: &Scope, name: &str) -> io::Result<()> {
    std::fs::remove_file(path(scope, name))
}

pub fn rename(scope: &Scope, old: &str, new: &str) -> io::Result<()> {
    let dst = path(scope, new);
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(path(scope, old), dst)
}

/// Valid backup file stem inside `scope`: non-empty, no `/` or `:`, no leading `.`, unique
/// ignoring case (except `current` when renaming in place).
pub fn name_ok(scope: &Scope, name: &str, current: Option<&str>) -> bool {
    let name = name.trim();
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
        return false;
    }
    if current.is_some_and(|c| c.eq_ignore_ascii_case(name)) {
        return true;
    }
    !list(scope)
        .iter()
        .any(|b| b.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_output_path_handles_default_bare_and_explicit_paths() {
        let scope = Scope::new("c1", "app", None);
        let p_bare = resolve_output_path(&scope, true, "daily_prod");
        assert_eq!(p_bare, path(&scope, "daily_prod"));

        let p_ext = resolve_output_path(&scope, true, "daily_prod.ndbak");
        assert_eq!(p_ext, path(&scope, "daily_prod"));

        let p_abs = resolve_output_path(&scope, true, "/tmp/custom_backup");
        assert_eq!(p_abs, PathBuf::from("/tmp/custom_backup.ndbak"));
    }
}
