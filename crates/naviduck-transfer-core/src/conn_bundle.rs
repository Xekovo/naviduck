//! Naviduck connection export/import bundle (`.ndconn.json`) and shared merge planner
//! (`F-CONN-017`, 60-import-export.md §4.4).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use naviduck_model::connection::{
    Connection, ConnectionId, Group, GroupId, Profile, SecretField, new_connection_id, new_group_id,
};
use naviduck_model::crypto::{
    self, ARGON2_M_KIB, ARGON2_P, ARGON2_T, CryptoError, Key, Secret, derive_master_key,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::io::AtomicFileWriter;

pub const BUNDLE_FORMAT: &str = "naviduck-connections";
pub const BUNDLE_VERSION: u32 = 1;
const BUNDLE_CHECK_AAD: &str = "naviduck-bundle-check";
const BUNDLE_CHECK_PLAINTEXT: &str = "naviduck-bundle-check";

/// Encryption mode stored in the exported `.ndconn.json` bundle.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BundleCrypto {
    /// Passwords were not exported; all secret fields are cleared.
    #[default]
    None,
    /// Passwords were exported in plaintext after explicit empty-passphrase confirmation.
    Plain,
    /// Passwords are encrypted with an export passphrase (Argon2id + XChaCha20-Poly1305).
    Passphrase {
        salt: String,
        m_kib: u32,
        t: u32,
        p: u32,
        check: Secret,
    },
}

/// Plaintext secrets for one profile when `BundleCrypto::Plain` is explicitly confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlainProfileSecrets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_passphrase: Option<String>,
}

/// Versioned `.ndconn.json` connection export bundle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConnectionBundle {
    pub version: u32,
    pub format: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub crypto: BundleCrypto,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub connections: Vec<Connection>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plain_secrets: BTreeMap<String, Vec<PlainProfileSecrets>>,
}

/// How secrets should be handled during connection export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportSecretMode {
    /// Strip all passwords and set `save_password` / `save_passphrase` to `false`.
    StripPasswords,
    /// Encrypt every profile's secrets with Argon2id + XChaCha20-Poly1305 using this passphrase.
    EncryptWithPassphrase(String),
    /// Export passwords in plaintext (only allowed after explicit user confirmation).
    PlaintextConfirmed,
}

/// Result of preparing a [`ConnectionBundle`] for export.
#[derive(Clone, Debug)]
pub struct ExportBundleResult {
    pub bundle: ConnectionBundle,
    /// Local `(connection_name, profile_name, field_key)` entries whose ciphertext could not be
    /// decrypted with the local key.
    pub unreadable_secrets: Vec<(String, String, String)>,
}

/// One parsed connection ready for preview, conflict checking, and atomic import.
#[derive(Clone, Debug)]
pub struct ImportedConnection {
    /// Connection metadata & profiles with secret slots cleared (ready for local re-encryption).
    pub connection: Connection,
    /// Ancestor group names from root to immediate parent (empty = top-level).
    pub group_path: Vec<String>,
    /// Decrypted plaintext secrets per profile index: `[Password, SshPassword, SshPassphrase]`.
    pub profile_secrets: Vec<[Option<String>; 3]>,
    /// Non-fatal warnings (e.g. missing SSL key file, unsupported HTTP tunnel skipped).
    pub warnings: Vec<String>,
    /// Secret fields whose ciphertext could not be decrypted (for `.ncx` guard).
    pub unreadable_secret_fields: Vec<String>,
}

/// An entry that cannot be imported (for example an unsupported `.ncx` driver).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedImportEntry {
    pub name: String,
    pub reason: String,
}

/// Unified import preview produced by both `.ndconn.json` and `.ncx` parsers.
#[derive(Clone, Debug, Default)]
pub struct ImportPreview {
    pub source_label: String,
    pub items: Vec<ImportedConnection>,
    pub skipped: Vec<SkippedImportEntry>,
    pub warnings: Vec<String>,
}

impl ImportPreview {
    pub fn unreadable_connection_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| !item.unreadable_secret_fields.is_empty())
            .count()
    }

    pub fn has_any_plaintext_secrets(&self) -> bool {
        self.items.iter().any(|item| {
            item.profile_secrets.iter().any(|p| {
                p.iter()
                    .any(|v| v.as_deref().is_some_and(|s| !s.is_empty()))
            })
        })
    }
}

/// User decision when an imported connection matches an existing `(group, name)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictResolution {
    Replace,
    Skip,
    KeepBoth,
}

/// Result of merging imported connections into an existing set of groups and connections.
#[derive(Clone, Debug)]
pub struct ImportApplyResult {
    pub groups: Vec<Group>,
    pub connections: Vec<Connection>,
    pub imported_count: usize,
    pub replaced_count: usize,
    pub skipped_count: usize,
    /// Existing `ConnectionId`s that were replaced in place (callers check if any are open).
    pub replaced_ids: Vec<ConnectionId>,
}

#[derive(Debug, Error)]
pub enum BundleError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported bundle format: expected `{BUNDLE_FORMAT}`, found `{0}`")]
    InvalidFormat(String),
    #[error("unsupported bundle version {found} (maximum supported: {supported})")]
    UnsupportedVersion { found: u32, supported: u32 },
    #[error("invalid bundle version: {0}")]
    InvalidVersion(u32),
    #[error("group cycle detected involving `{0}`")]
    GroupCycle(String),
    #[error("export passphrase is required to decrypt this connection file")]
    PassphraseRequired,
    #[error("incorrect export passphrase")]
    WrongPassphrase,
    #[error("failed to decrypt secret for connection `{connection}` ({field})")]
    SecretDecryptFailed { connection: String, field: String },
    #[error("local encryption key is required to encrypt or decrypt saved passwords")]
    LocalKeyRequired,
    #[error("cryptography error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

fn local_aad(conn_id: &str, field: SecretField) -> String {
    format!("{conn_id}/{}", field.key())
}

fn bundle_aad(conn_id: &str, profile_ix: usize, field: SecretField) -> String {
    format!("{conn_id}/{profile_ix}/{}", field.key())
}

/// Reorders `conn.profiles` so the active profile is at index 0.
///
/// `Connection::serialize` writes the active profile at the top level and remaining profiles in
/// `profiles`, and `Connection::deserialize` reconstructs them with active at index 0.
/// Normalizing before AAD encryption guarantees profile indices match identically after round-trip.
fn normalize_active_first(conn: &mut Connection) {
    if conn.profiles.is_empty() {
        conn.profiles.push(Profile::default());
        conn.active = 0;
        return;
    }
    let active_ix = conn.active.min(conn.profiles.len() - 1);
    if active_ix != 0 {
        let active_profile = conn.profiles.remove(active_ix);
        conn.profiles.insert(0, active_profile);
    }
    conn.active = 0;
}

/// Validates that `groups` contains no cycles (`parent` chains terminate cleanly).
pub fn validate_groups(groups: &[Group]) -> Result<(), BundleError> {
    let by_id: HashMap<&str, &Group> = groups.iter().map(|g| (g.id.as_str(), g)).collect();
    for g in groups {
        let mut seen = HashSet::new();
        let mut cur = Some(g.id.as_str());
        while let Some(id) = cur {
            if !seen.insert(id) {
                return Err(BundleError::GroupCycle(g.name.clone()));
            }
            cur = by_id.get(id).and_then(|node| node.parent.as_deref());
        }
    }
    Ok(())
}

/// Builds a [`ConnectionBundle`] for the selected connections and their ancestor groups.
///
/// Walks every profile in every selected connection so inactive profiles' secrets are never lost.
pub fn export_connections(
    all_groups: &[Group],
    selected_connections: &[Connection],
    mode: ExportSecretMode,
    local_key: Option<&Key>,
) -> Result<ExportBundleResult, BundleError> {
    validate_groups(all_groups)?;

    // Collect only ancestor groups referenced by selected connections.
    let group_map: HashMap<&str, &Group> = all_groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let mut needed_group_ids: HashSet<String> = HashSet::new();
    for conn in selected_connections {
        let mut cur = conn.group.as_deref();
        while let Some(gid) = cur {
            if !needed_group_ids.insert(gid.to_string()) {
                break;
            }
            cur = group_map.get(gid).and_then(|g| g.parent.as_deref());
        }
    }
    let groups: Vec<Group> = all_groups
        .iter()
        .filter(|g| needed_group_ids.contains(&g.id))
        .cloned()
        .collect();

    let (crypto, bundle_key) = match &mode {
        ExportSecretMode::StripPasswords => (BundleCrypto::None, None),
        ExportSecretMode::PlaintextConfirmed => {
            if local_key.is_none() && any_saved_secrets(selected_connections) {
                return Err(BundleError::LocalKeyRequired);
            }
            (BundleCrypto::Plain, None)
        }
        ExportSecretMode::EncryptWithPassphrase(pass) => {
            if local_key.is_none() && any_saved_secrets(selected_connections) {
                return Err(BundleError::LocalKeyRequired);
            }
            let mut salt = [0u8; 16];
            let (master_mode, _) = crypto::new_master(pass)?;
            if let crypto::CryptoMode::Master { salt: s, .. } = master_mode
                && let Ok(decoded) = B64.decode(&s)
                && decoded.len() == 16
            {
                salt.copy_from_slice(&decoded);
            }
            let key = derive_master_key(pass, &salt, ARGON2_M_KIB, ARGON2_T, ARGON2_P)?;
            let check = key.encrypt(BUNDLE_CHECK_AAD, BUNDLE_CHECK_PLAINTEXT);
            (
                BundleCrypto::Passphrase {
                    salt: B64.encode(salt),
                    m_kib: ARGON2_M_KIB,
                    t: ARGON2_T,
                    p: ARGON2_P,
                    check,
                },
                Some(key),
            )
        }
    };

    let mut connections = Vec::with_capacity(selected_connections.len());
    let mut plain_secrets: BTreeMap<String, Vec<PlainProfileSecrets>> = BTreeMap::new();
    let mut unreadable_secrets = Vec::new();

    for orig in selected_connections {
        let mut conn = orig.clone();
        normalize_active_first(&mut conn);
        let conn_id = conn.id.clone();

        match &mode {
            ExportSecretMode::StripPasswords => {
                for profile in &mut conn.profiles {
                    for field in SecretField::ALL {
                        *field.slot_mut(profile) = None;
                        *field.saved_mut(profile) = false;
                    }
                }
            }
            ExportSecretMode::EncryptWithPassphrase(_) => {
                let bkey = bundle_key.as_ref().expect("passphrase key built");
                for (profile_ix, profile) in conn.profiles.iter_mut().enumerate() {
                    let profile_name = profile.name.clone();
                    for field in SecretField::ALL {
                        let existing = field.slot(profile).clone();
                        let Some(secret) = existing else {
                            continue;
                        };
                        let lkey = local_key.ok_or(BundleError::LocalKeyRequired)?;
                        match lkey.decrypt(&local_aad(&conn_id, field), &secret) {
                            Ok(plain) if !plain.is_empty() => {
                                let enc =
                                    bkey.encrypt(&bundle_aad(&conn_id, profile_ix, field), &plain);
                                *field.slot_mut(profile) = Some(enc);
                            }
                            Ok(_) => {
                                *field.slot_mut(profile) = None;
                            }
                            Err(_) => {
                                *field.slot_mut(profile) = None;
                                *field.saved_mut(profile) = false;
                                unreadable_secrets.push((
                                    conn.name.clone(),
                                    profile_name.clone(),
                                    field.key().to_string(),
                                ));
                            }
                        }
                    }
                }
            }
            ExportSecretMode::PlaintextConfirmed => {
                let mut conn_plain = Vec::with_capacity(conn.profiles.len());
                let mut any_plain = false;
                for profile in &mut conn.profiles {
                    let profile_name = profile.name.clone();
                    let mut p_plain = PlainProfileSecrets::default();
                    for field in SecretField::ALL {
                        let existing = field.slot_mut(profile).take();
                        let Some(secret) = existing else {
                            continue;
                        };
                        let lkey = local_key.ok_or(BundleError::LocalKeyRequired)?;
                        match lkey.decrypt(&local_aad(&conn_id, field), &secret) {
                            Ok(plain) if !plain.is_empty() => {
                                any_plain = true;
                                match field {
                                    SecretField::Password => p_plain.password = Some(plain),
                                    SecretField::SshPassword => p_plain.ssh_password = Some(plain),
                                    SecretField::SshPassphrase => {
                                        p_plain.ssh_passphrase = Some(plain)
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(_) => {
                                *field.saved_mut(profile) = false;
                                unreadable_secrets.push((
                                    conn.name.clone(),
                                    profile_name.clone(),
                                    field.key().to_string(),
                                ));
                            }
                        }
                    }
                    conn_plain.push(p_plain);
                }
                if any_plain {
                    plain_secrets.insert(conn_id, conn_plain);
                }
            }
        }
        connections.push(conn);
    }

    Ok(ExportBundleResult {
        bundle: ConnectionBundle {
            version: BUNDLE_VERSION,
            format: BUNDLE_FORMAT.to_string(),
            exported_at: jiff::Timestamp::now().to_string(),
            crypto,
            groups,
            connections,
            plain_secrets,
        },
        unreadable_secrets,
    })
}

fn any_saved_secrets(connections: &[Connection]) -> bool {
    connections.iter().any(|c| {
        c.profiles
            .iter()
            .any(|p| SecretField::ALL.iter().any(|f| f.slot(p).is_some()))
    })
}

/// Writes `bundle` atomically as pretty-printed UTF-8 JSON into `path`.
pub fn write_bundle_atomic(path: &Path, bundle: &ConnectionBundle) -> Result<(), BundleError> {
    let bytes = serde_json::to_vec_pretty(bundle)?;
    let mut writer = AtomicFileWriter::create(path)?;
    writer.write_all(&bytes)?;
    writer.commit()?;
    Ok(())
}

/// Parses and validates a `.ndconn.json` bundle without decrypting its secrets yet.
pub fn parse_bundle(bytes: &[u8]) -> Result<ConnectionBundle, BundleError> {
    let bundle: ConnectionBundle = serde_json::from_slice(bytes)?;
    if bundle.format != BUNDLE_FORMAT {
        return Err(BundleError::InvalidFormat(bundle.format));
    }
    if bundle.version == 0 {
        return Err(BundleError::InvalidVersion(bundle.version));
    }
    if bundle.version > BUNDLE_VERSION {
        return Err(BundleError::UnsupportedVersion {
            found: bundle.version,
            supported: BUNDLE_VERSION,
        });
    }
    validate_groups(&bundle.groups)?;
    Ok(bundle)
}

/// Unlocks and converts a parsed [`ConnectionBundle`] into an [`ImportPreview`].
pub fn unlock_bundle_secrets(
    bundle: &ConnectionBundle,
    passphrase: Option<&str>,
) -> Result<ImportPreview, BundleError> {
    let bundle_key = match &bundle.crypto {
        BundleCrypto::None | BundleCrypto::Plain => None,
        BundleCrypto::Passphrase {
            salt,
            m_kib,
            t,
            p,
            check,
        } => {
            let pass = passphrase.ok_or(BundleError::PassphraseRequired)?;
            let salt_bytes = B64.decode(salt).map_err(|_| CryptoError::Format)?;
            let key = derive_master_key(pass, &salt_bytes, *m_kib, *t, *p)?;
            let plain = key
                .decrypt(BUNDLE_CHECK_AAD, check)
                .map_err(|_| BundleError::WrongPassphrase)?;
            if plain != BUNDLE_CHECK_PLAINTEXT {
                return Err(BundleError::WrongPassphrase);
            }
            Some(key)
        }
    };

    let group_map: HashMap<&str, &Group> =
        bundle.groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let mut items = Vec::with_capacity(bundle.connections.len());
    let mut global_warnings = Vec::new();

    for orig in &bundle.connections {
        let mut conn = orig.clone();
        let orig_id = conn.id.clone();
        let mut warnings = Vec::new();

        // Build ancestor group path from root to immediate parent.
        let mut group_path = Vec::new();
        if let Some(gid) = conn.group.as_deref() {
            if !group_map.contains_key(gid) {
                warnings.push(format!(
                    "Referenced group `{gid}` was missing in file; placed at top level."
                ));
                global_warnings.push(format!(
                    "Connection `{}` referenced missing group `{gid}` and will be placed at top level.",
                    conn.name
                ));
            } else {
                let mut cur = Some(gid);
                while let Some(id) = cur {
                    if let Some(g) = group_map.get(id) {
                        group_path.push(g.name.clone());
                        cur = g.parent.as_deref();
                    } else {
                        break;
                    }
                }
                group_path.reverse();
            }
        }
        conn.group = None;

        let mut profile_secrets = Vec::with_capacity(conn.profiles.len());
        let plain_list = bundle.plain_secrets.get(&orig_id);

        for (profile_ix, profile) in conn.profiles.iter_mut().enumerate() {
            let mut secrets: [Option<String>; 3] = [None, None, None];
            match &bundle.crypto {
                BundleCrypto::None => {
                    for field in SecretField::ALL {
                        *field.slot_mut(profile) = None;
                        *field.saved_mut(profile) = false;
                    }
                }
                BundleCrypto::Plain => {
                    for field in SecretField::ALL {
                        *field.slot_mut(profile) = None;
                    }
                    if let Some(p) = plain_list.and_then(|list| list.get(profile_ix)) {
                        secrets[0] = p.password.clone();
                        secrets[1] = p.ssh_password.clone();
                        secrets[2] = p.ssh_passphrase.clone();
                    }
                }
                BundleCrypto::Passphrase { .. } => {
                    let bkey = bundle_key.as_ref().expect("bundle key unlocked");
                    for (slot_ix, field) in SecretField::ALL.into_iter().enumerate() {
                        if let Some(enc) = field.slot_mut(profile).take() {
                            let plain = bkey
                                .decrypt(&bundle_aad(&orig_id, profile_ix, field), &enc)
                                .map_err(|_| BundleError::SecretDecryptFailed {
                                    connection: conn.name.clone(),
                                    field: field.key().to_string(),
                                })?;
                            secrets[slot_ix] = Some(plain);
                        }
                    }
                }
            }
            profile_secrets.push(secrets);
        }

        items.push(ImportedConnection {
            connection: conn,
            group_path,
            profile_secrets,
            warnings,
            unreadable_secret_fields: Vec::new(),
        });
    }

    Ok(ImportPreview {
        source_label: format!("Naviduck Bundle v{}", bundle.version),
        items,
        skipped: Vec::new(),
        warnings: global_warnings,
    })
}

/// Checks whether importing `item` into `(existing_groups, existing_connections)` collides with an
/// existing connection of the same name in the resolved target group.
pub fn find_name_conflict(
    existing_groups: &[Group],
    existing_connections: &[Connection],
    group_path: &[String],
    conn_name: &str,
) -> Option<ConnectionId> {
    let target_group = resolve_existing_group_id(existing_groups, group_path);
    if !group_path.is_empty() && target_group.is_none() {
        return None;
    }
    existing_connections
        .iter()
        .find(|c| c.group == target_group && c.name == conn_name)
        .map(|c| c.id.clone())
}

fn resolve_existing_group_id(groups: &[Group], path: &[String]) -> Option<GroupId> {
    let mut parent: Option<GroupId> = None;
    for segment in path {
        let found = groups
            .iter()
            .find(|g| g.parent == parent && g.name == *segment)?;
        parent = Some(found.id.clone());
    }
    parent
}

fn ensure_group_path(groups: &mut Vec<Group>, path: &[String]) -> Option<GroupId> {
    let mut parent: Option<GroupId> = None;
    for segment in path {
        if let Some(existing) = groups
            .iter()
            .find(|g| g.parent == parent && g.name == *segment)
        {
            parent = Some(existing.id.clone());
        } else {
            let id = new_group_id();
            groups.push(Group {
                id: id.clone(),
                name: segment.clone(),
                parent: parent.clone(),
                extra: serde_json::Map::new(),
            });
            parent = Some(id);
        }
    }
    parent
}

fn unique_connection_name(
    connections: &[Connection],
    group: &Option<GroupId>,
    base_name: &str,
) -> String {
    let mut n = 2usize;
    loop {
        let candidate = format!("{base_name} ({n})");
        if !connections
            .iter()
            .any(|c| &c.group == group && c.name == candidate)
        {
            return candidate;
        }
        n += 1;
    }
}

fn encrypt_all_profiles(
    conn: &mut Connection,
    profile_secrets: &[[Option<String>; 3]],
    local_key: Option<&Key>,
) -> Result<(), BundleError> {
    let conn_id = conn.id.clone();
    for (ix, profile) in conn.profiles.iter_mut().enumerate() {
        let secrets = profile_secrets.get(ix);
        for (field_ix, field) in SecretField::ALL.into_iter().enumerate() {
            let plain = secrets.and_then(|arr| arr[field_ix].as_deref());
            match plain.filter(|s| !s.is_empty()) {
                Some(text) => {
                    let key = local_key.ok_or(BundleError::LocalKeyRequired)?;
                    *field.slot_mut(profile) = Some(key.encrypt(&local_aad(&conn_id, field), text));
                }
                None => {
                    *field.slot_mut(profile) = None;
                }
            }
        }
    }
    Ok(())
}

/// Applies imported connections onto `(existing_groups, existing_connections)`, remapping every
/// new connection/group ID and re-encrypting every profile's secrets with `local_key`.
///
/// `resolutions` has one entry per item in `items` (ignored when there is no conflict).
pub fn apply_import_plan(
    existing_groups: &[Group],
    existing_connections: &[Connection],
    items: &[ImportedConnection],
    resolutions: &[ConflictResolution],
    local_key: Option<&Key>,
) -> Result<ImportApplyResult, BundleError> {
    let mut groups = existing_groups.to_vec();
    let mut connections = existing_connections.to_vec();
    let mut imported_count = 0usize;
    let mut replaced_count = 0usize;
    let mut skipped_count = 0usize;
    let mut replaced_ids = Vec::new();

    for (idx, item) in items.iter().enumerate() {
        let target_group = ensure_group_path(&mut groups, &item.group_path);
        let existing_pos = connections
            .iter()
            .position(|c| c.group == target_group && c.name == item.connection.name);

        let resolution = resolutions
            .get(idx)
            .copied()
            .unwrap_or(ConflictResolution::KeepBoth);

        match existing_pos {
            Some(pos) => match resolution {
                ConflictResolution::Skip => {
                    skipped_count += 1;
                }
                ConflictResolution::Replace => {
                    let target_id = connections[pos].id.clone();
                    let mut conn = item.connection.clone();
                    conn.id = target_id.clone();
                    conn.group = target_group;
                    encrypt_all_profiles(&mut conn, &item.profile_secrets, local_key)?;
                    connections[pos] = conn;
                    replaced_count += 1;
                    replaced_ids.push(target_id);
                }
                ConflictResolution::KeepBoth => {
                    let mut conn = item.connection.clone();
                    conn.id = new_connection_id();
                    conn.name = unique_connection_name(&connections, &target_group, &conn.name);
                    conn.group = target_group;
                    encrypt_all_profiles(&mut conn, &item.profile_secrets, local_key)?;
                    connections.push(conn);
                    imported_count += 1;
                }
            },
            None => {
                let mut conn = item.connection.clone();
                conn.id = new_connection_id();
                conn.group = target_group;
                encrypt_all_profiles(&mut conn, &item.profile_secrets, local_key)?;
                connections.push(conn);
                imported_count += 1;
            }
        }
    }

    Ok(ImportApplyResult {
        groups,
        connections,
        imported_count,
        replaced_count,
        skipped_count,
        replaced_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_multi_profile_conn(key: &Key) -> Connection {
        let mut conn = Connection::new("postgres");
        conn.name = "prod-db".into();
        conn.general.host = "db.example.invalid".into();
        conn.general.port = Some(5432);
        conn.general.user = "admin".into();
        conn.general.save_password = true;
        conn.ssh.enabled = true;
        conn.ssh.host = "bastion.example.invalid".into();
        conn.ssh.save_password = true;
        conn.ssh.save_passphrase = true;
        let id = conn.id.clone();
        conn.general.password =
            Some(key.encrypt(&local_aad(&id, SecretField::Password), "pw-default"));
        conn.ssh.password =
            Some(key.encrypt(&local_aad(&id, SecretField::SshPassword), "ssh-default"));
        conn.ssh.passphrase =
            Some(key.encrypt(&local_aad(&id, SecretField::SshPassphrase), "key-default"));

        conn.add_profile("readonly".into());
        conn.general.user = "reader".into();
        conn.general.save_password = true;
        conn.ssh.save_password = true;
        conn.general.password = Some(key.encrypt(&local_aad(&id, SecretField::Password), "pw-ro"));
        conn.ssh.password = Some(key.encrypt(&local_aad(&id, SecretField::SshPassword), "ssh-ro"));
        conn.ssh.passphrase = None;

        // Leave active pointing to non-zero profile index `1` ("readonly") to test index stability!
        assert_eq!(conn.active, 1);
        assert_eq!(conn.active_profile_name(), "readonly");
        conn
    }

    #[test]
    fn passphrase_round_trip_preserves_all_profiles_active_and_remaps_ids() {
        let src_key = Key::random();
        let dst_key = Key::random();

        let g_root = Group {
            id: "g-root".into(),
            name: "Production".into(),
            parent: None,
            extra: Default::default(),
        };
        let g_child = Group {
            id: "g-child".into(),
            name: "EU".into(),
            parent: Some("g-root".into()),
            extra: Default::default(),
        };
        let g_unused = Group {
            id: "g-unused".into(),
            name: "Unused".into(),
            parent: None,
            extra: Default::default(),
        };

        let mut conn = make_multi_profile_conn(&src_key);
        conn.group = Some("g-child".into());
        let orig_id = conn.id.clone();

        let exported = export_connections(
            &[g_root, g_child, g_unused],
            &[conn],
            ExportSecretMode::EncryptWithPassphrase("export-secret-123".into()),
            Some(&src_key),
        )
        .unwrap();
        assert!(exported.unreadable_secrets.is_empty());
        assert_eq!(exported.bundle.groups.len(), 2, "unused group omitted");

        let raw = serde_json::to_vec_pretty(&exported.bundle).unwrap();
        let raw_str = std::str::from_utf8(&raw).unwrap();
        assert!(!raw_str.contains("pw-default"));
        assert!(!raw_str.contains("pw-ro"));
        assert!(!raw_str.contains("ssh-ro"));

        let parsed = parse_bundle(&raw).unwrap();
        assert!(matches!(
            unlock_bundle_secrets(&parsed, None),
            Err(BundleError::PassphraseRequired)
        ));
        assert!(matches!(
            unlock_bundle_secrets(&parsed, Some("wrong-pass")),
            Err(BundleError::WrongPassphrase)
        ));

        let preview = unlock_bundle_secrets(&parsed, Some("export-secret-123")).unwrap();
        assert_eq!(preview.items.len(), 1);
        assert_eq!(preview.items[0].group_path, vec!["Production", "EU"]);
        assert_eq!(
            preview.items[0].connection.active_profile_name(),
            "readonly"
        );

        let applied = apply_import_plan(&[], &[], &preview.items, &[], Some(&dst_key)).unwrap();
        assert_eq!(applied.imported_count, 1);
        assert_eq!(applied.groups.len(), 2);
        let imported = &applied.connections[0];
        assert_ne!(imported.id, orig_id, "new connection must get a fresh ID");
        assert_eq!(imported.active_profile_name(), "readonly");
        assert_eq!(imported.profiles.len(), 2);

        // Verify both profiles' secrets were re-encrypted with dst_key + new connection id!
        let mut check = imported.clone();
        assert_eq!(
            dst_key
                .decrypt(
                    &local_aad(&check.id, SecretField::Password),
                    check.general.password.as_ref().unwrap()
                )
                .unwrap(),
            "pw-ro"
        );
        assert_eq!(
            dst_key
                .decrypt(
                    &local_aad(&check.id, SecretField::SshPassword),
                    check.ssh.password.as_ref().unwrap()
                )
                .unwrap(),
            "ssh-ro"
        );
        assert!(check.switch_profile(""));
        assert_eq!(
            dst_key
                .decrypt(
                    &local_aad(&check.id, SecretField::Password),
                    check.general.password.as_ref().unwrap()
                )
                .unwrap(),
            "pw-default"
        );
        assert_eq!(
            dst_key
                .decrypt(
                    &local_aad(&check.id, SecretField::SshPassphrase),
                    check.ssh.passphrase.as_ref().unwrap()
                )
                .unwrap(),
            "key-default"
        );
    }

    #[test]
    fn strip_passwords_and_plaintext_confirmed_modes_behave_as_specified() {
        let key = Key::random();
        let conn = make_multi_profile_conn(&key);

        let stripped = export_connections(
            &[],
            std::slice::from_ref(&conn),
            ExportSecretMode::StripPasswords,
            None,
        )
        .unwrap();
        assert_eq!(stripped.bundle.crypto, BundleCrypto::None);
        for p in &stripped.bundle.connections[0].profiles {
            assert!(p.general.password.is_none() && !p.general.save_password);
            assert!(p.ssh.password.is_none() && !p.ssh.save_password);
            assert!(p.ssh.passphrase.is_none() && !p.ssh.save_passphrase);
        }

        let plain = export_connections(
            &[],
            &[conn],
            ExportSecretMode::PlaintextConfirmed,
            Some(&key),
        )
        .unwrap();
        assert_eq!(plain.bundle.crypto, BundleCrypto::Plain);
        let raw = serde_json::to_vec(&plain.bundle).unwrap();
        let parsed = parse_bundle(&raw).unwrap();
        let preview = unlock_bundle_secrets(&parsed, None).unwrap();
        assert_eq!(
            preview.items[0].profile_secrets[0][0].as_deref(),
            Some("pw-ro")
        );
        assert_eq!(
            preview.items[0].profile_secrets[1][0].as_deref(),
            Some("pw-default")
        );
    }

    #[test]
    fn rejects_group_cycles_corrupted_json_and_future_versions() {
        assert!(matches!(
            parse_bundle(b"{not json"),
            Err(BundleError::Json(_))
        ));

        let future =
            r#"{"version":99,"format":"naviduck-connections","groups":[],"connections":[]}"#;
        assert!(matches!(
            parse_bundle(future.as_bytes()),
            Err(BundleError::UnsupportedVersion {
                found: 99,
                supported: 1
            })
        ));

        let cyclic = r#"{
            "version": 1,
            "format": "naviduck-connections",
            "groups": [
                {"id": "g1", "name": "A", "parent": "g2"},
                {"id": "g2", "name": "B", "parent": "g1"}
            ],
            "connections": []
        }"#;
        assert!(matches!(
            parse_bundle(cyclic.as_bytes()),
            Err(BundleError::GroupCycle(_))
        ));
    }

    #[test]
    fn conflict_strategies_replace_skip_and_keep_both_work_correctly() {
        let key = Key::random();
        let mut existing = Connection::new("mysql");
        existing.name = "alpha".into();
        existing.general.host = "old.example.invalid".into();
        let existing_id = existing.id.clone();

        let mut incoming_conn = Connection::new("mysql");
        incoming_conn.name = "alpha".into();
        incoming_conn.general.host = "new.example.invalid".into();
        let item = ImportedConnection {
            connection: incoming_conn,
            group_path: Vec::new(),
            profile_secrets: vec![[Some("new-pw".into()), None, None]],
            warnings: Vec::new(),
            unreadable_secret_fields: Vec::new(),
        };

        // Skip
        let skipped = apply_import_plan(
            &[],
            std::slice::from_ref(&existing),
            std::slice::from_ref(&item),
            &[ConflictResolution::Skip],
            Some(&key),
        )
        .unwrap();
        assert_eq!(skipped.skipped_count, 1);
        assert_eq!(skipped.connections.len(), 1);
        assert_eq!(skipped.connections[0].general.host, "old.example.invalid");

        // Replace preserves target ConnectionId and re-encrypts secrets with it
        let replaced = apply_import_plan(
            &[],
            std::slice::from_ref(&existing),
            std::slice::from_ref(&item),
            &[ConflictResolution::Replace],
            Some(&key),
        )
        .unwrap();
        assert_eq!(replaced.replaced_count, 1);
        assert_eq!(replaced.replaced_ids, vec![existing_id.clone()]);
        assert_eq!(replaced.connections[0].id, existing_id);
        assert_eq!(replaced.connections[0].general.host, "new.example.invalid");
        assert_eq!(
            key.decrypt(
                &local_aad(&existing_id, SecretField::Password),
                replaced.connections[0].general.password.as_ref().unwrap()
            )
            .unwrap(),
            "new-pw"
        );

        // KeepBoth creates a new ID and unique name
        let kept = apply_import_plan(
            &[],
            &[existing],
            &[item],
            &[ConflictResolution::KeepBoth],
            Some(&key),
        )
        .unwrap();
        assert_eq!(kept.imported_count, 1);
        assert_eq!(kept.connections.len(), 2);
        assert_eq!(kept.connections[1].name, "alpha (2)");
        assert_ne!(kept.connections[1].id, existing_id);
    }
}
