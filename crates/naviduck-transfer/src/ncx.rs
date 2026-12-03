//! Navicat `.ncx` XML connection importer (`F-CONN-018`, 60-import-export.md §4.5).
//!
//! Pure logic module with zero GPUI or `naviduck-app-state` dependencies.
//! Supports historical public Ver 1.1 (Blowfish) and Ver 1.2 (AES-128-CBC) decryption plus
//! optional custom passphrase input. Unrecognized versions or failed ciphertexts are strictly
//! recorded in `unreadable_secret_fields` and NEVER silently discarded.

use std::collections::HashMap;

use aes::Aes128;
use blowfish::Blowfish;
use cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use naviduck_model::connection::{
    Advanced, Connection, General, Profile, Ssh, SshAuth, Ssl, SslMode, driver_defaults,
};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use sha1::{Digest, Sha1};
use thiserror::Error;

use crate::conn_bundle::{ImportPreview, ImportedConnection, SkippedImportEntry};

const MAX_NCX_BYTES: usize = 32 * 1024 * 1024;
const NAVICAT_V11_KEY_SEED: &[u8] = b"3DC5CA39";
const NAVICAT_V12_KEY: &[u8; 16] = b"libcckeylibcckey";
const NAVICAT_V12_IV: &[u8; 16] = b"libcciv libcciv ";

#[derive(Debug, Error)]
pub enum NcxError {
    #[error("file exceeds maximum allowed .ncx size (32 MiB)")]
    FileTooLarge,
    #[error("invalid XML in .ncx file: {0}")]
    Xml(String),
    #[error("file is not a Navicat .ncx connection file (missing <Connections> root)")]
    NotNcxFile,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Decrypts a Navicat 11 (Ver 1.1) Blowfish hex password string.
pub fn decrypt_ncx_v11(hex_str: &str) -> Option<String> {
    let key = Sha1::digest(NAVICAT_V11_KEY_SEED);
    decrypt_blowfish_with_key(hex_str, &key)
}

/// Encrypts a plaintext password using Navicat 11 (Ver 1.1) Blowfish (used in synthetic test fixtures).
pub fn encrypt_ncx_v11(plain: &str) -> String {
    let key = Sha1::digest(NAVICAT_V11_KEY_SEED);
    encrypt_blowfish_with_key(plain.as_bytes(), &key)
}

fn decrypt_blowfish_with_key(hex_str: &str, key: &[u8]) -> Option<String> {
    let trimmed = hex_str.trim();
    if trimmed.is_empty() {
        return Some(String::new());
    }
    let data = hex::decode(trimmed).ok()?;
    let cipher: Blowfish = Blowfish::new_from_slice(key).ok()?;
    let mut cv = [0xFFu8; 8];
    cipher.encrypt_block((&mut cv).into());

    let mut out = Vec::with_capacity(data.len());
    let full_blocks = data.len() / 8;
    for b in 0..full_blocks {
        let chunk = &data[b * 8..(b + 1) * 8];
        let mut blk = [0u8; 8];
        blk.copy_from_slice(chunk);
        cipher.decrypt_block((&mut blk).into());
        for i in 0..8 {
            out.push(blk[i] ^ cv[i]);
            cv[i] ^= chunk[i];
        }
    }
    let rem = &data[full_blocks * 8..];
    if !rem.is_empty() {
        cipher.encrypt_block((&mut cv).into());
        for (i, &byte) in rem.iter().enumerate() {
            out.push(byte ^ cv[i]);
        }
    }
    let text = String::from_utf8(out).ok()?;
    if has_unexpected_control_chars(&text) {
        return None;
    }
    Some(text)
}

fn encrypt_blowfish_with_key(plain: &[u8], key: &[u8]) -> String {
    let cipher: Blowfish = Blowfish::new_from_slice(key).expect("valid blowfish key length");
    let mut cv = [0xFFu8; 8];
    cipher.encrypt_block((&mut cv).into());

    let mut out = Vec::with_capacity(plain.len());
    let full_blocks = plain.len() / 8;
    for b in 0..full_blocks {
        let mut blk = [0u8; 8];
        for i in 0..8 {
            blk[i] = plain[b * 8 + i] ^ cv[i];
        }
        cipher.encrypt_block((&mut blk).into());
        out.extend_from_slice(&blk);
        for i in 0..8 {
            cv[i] ^= blk[i];
        }
    }
    let rem = &plain[full_blocks * 8..];
    if !rem.is_empty() {
        cipher.encrypt_block((&mut cv).into());
        for (i, &byte) in rem.iter().enumerate() {
            out.push(byte ^ cv[i]);
        }
    }
    hex::encode_upper(out)
}

/// Decrypts a Navicat 12+ (Ver 1.2) AES-128-CBC (PKCS#7) hex password string.
pub fn decrypt_ncx_v12(hex_str: &str) -> Option<String> {
    decrypt_aes128_cbc(hex_str, NAVICAT_V12_KEY, NAVICAT_V12_IV)
}

/// Encrypts a plaintext password using Navicat 12+ (Ver 1.2) AES-128-CBC (used in synthetic test fixtures).
pub fn encrypt_ncx_v12(plain: &str) -> String {
    encrypt_aes128_cbc(plain.as_bytes(), NAVICAT_V12_KEY, NAVICAT_V12_IV)
}

fn decrypt_aes128_cbc(hex_str: &str, key: &[u8; 16], iv: &[u8; 16]) -> Option<String> {
    let trimmed = hex_str.trim();
    if trimmed.is_empty() {
        return Some(String::new());
    }
    let data = hex::decode(trimmed).ok()?;
    if data.is_empty() || !data.len().is_multiple_of(16) {
        return None;
    }
    let cipher = Aes128::new(key.into());
    let mut prev = *iv;
    let mut plain = Vec::with_capacity(data.len());
    for chunk in data.as_chunks::<16>().0 {
        let mut blk = *chunk;
        cipher.decrypt_block((&mut blk).into());
        for i in 0..16 {
            plain.push(blk[i] ^ prev[i]);
        }
        prev = *chunk;
    }
    // Validate and strip PKCS#7 padding strictly.
    let pad = *plain.last()? as usize;
    if pad == 0 || pad > 16 || pad > plain.len() {
        return None;
    }
    if !plain[plain.len() - pad..]
        .iter()
        .all(|&b| b as usize == pad)
    {
        return None;
    }
    plain.truncate(plain.len() - pad);
    let text = String::from_utf8(plain).ok()?;
    if has_unexpected_control_chars(&text) {
        return None;
    }
    Some(text)
}

fn encrypt_aes128_cbc(plain: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> String {
    let cipher = Aes128::new(key.into());
    let pad = 16 - (plain.len() % 16);
    let mut padded = Vec::with_capacity(plain.len() + pad);
    padded.extend_from_slice(plain);
    padded.resize(plain.len() + pad, pad as u8);

    let mut prev = *iv;
    let mut out = Vec::with_capacity(padded.len());
    for chunk in padded.as_chunks::<16>().0 {
        let mut blk = [0u8; 16];
        for i in 0..16 {
            blk[i] = chunk[i] ^ prev[i];
        }
        cipher.encrypt_block((&mut blk).into());
        out.extend_from_slice(&blk);
        prev = blk;
    }
    hex::encode_upper(out)
}

fn has_unexpected_control_chars(text: &str) -> bool {
    text.bytes()
        .any(|b| (b < 0x20 && b != b'\t' && b != b'\n' && b != b'\r') || b == 0x7F)
}

fn decrypt_ncx_secret(
    raw_hex: &str,
    version: &str,
    custom_passphrase: Option<&str>,
) -> Option<String> {
    let trimmed = raw_hex.trim();
    if trimmed.is_empty() {
        return Some(String::new());
    }
    let standard = match version.trim() {
        "1.1" => decrypt_ncx_v11(trimmed),
        "1.2" => decrypt_ncx_v12(trimmed),
        _ => None,
    };
    if standard.is_some() {
        return standard;
    }
    if let Some(pass) = custom_passphrase.filter(|p| !p.is_empty()) {
        let digest = Sha1::digest(pass.as_bytes());
        let mut aes_key = [0u8; 16];
        aes_key.copy_from_slice(&digest[..16]);
        if let Some(s) = decrypt_aes128_cbc(trimmed, &aes_key, NAVICAT_V12_IV) {
            return Some(s);
        }
        if let Some(s) = decrypt_blowfish_with_key(trimmed, &digest) {
            return Some(s);
        }
    }
    None
}

/// Parses a Navicat `.ncx` XML document into a unified [`ImportPreview`].
pub fn parse_ncx(bytes: &[u8], custom_passphrase: Option<&str>) -> Result<ImportPreview, NcxError> {
    if bytes.len() > MAX_NCX_BYTES {
        return Err(NcxError::FileTooLarge);
    }

    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();

    let mut saw_root = false;
    let mut version = String::new();
    let mut group_stack: Vec<String> = Vec::new();
    let mut current_conn_idx: Option<usize> = None;

    let mut items: Vec<ImportedConnection> = Vec::new();
    let mut skipped: Vec<SkippedImportEntry> = Vec::new();
    let mut global_warnings: Vec<String> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = local_name(e);
                match tag.as_str() {
                    "Connections" => {
                        saw_root = true;
                        let attrs = collect_attrs(e)?;
                        if let Some(ver) = attrs.get("Ver") {
                            version = ver.clone();
                        }
                    }
                    "Group" if saw_root => {
                        let attrs = collect_attrs(e)?;
                        let name = attrs
                            .get("Name")
                            .or_else(|| attrs.get("GroupName"))
                            .cloned()
                            .unwrap_or_else(|| "Group".into());
                        group_stack.push(name);
                    }
                    "Connection" if saw_root => {
                        let attrs = collect_attrs(e)?;
                        match build_connection_from_attrs(
                            &attrs,
                            &group_stack,
                            &version,
                            custom_passphrase,
                        ) {
                            Ok(imported) => {
                                items.push(imported);
                                current_conn_idx = Some(items.len() - 1);
                            }
                            Err(skip) => {
                                skipped.push(skip);
                                current_conn_idx = None;
                            }
                        }
                    }
                    "Profile" if saw_root => {
                        if let Some(idx) = current_conn_idx {
                            let attrs = collect_attrs(e)?;
                            append_profile_from_attrs(
                                &mut items[idx],
                                &attrs,
                                &version,
                                custom_passphrase,
                            );
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let tag = local_name(e);
                match tag.as_str() {
                    "Connections" => {
                        saw_root = true;
                        let attrs = collect_attrs(e)?;
                        if let Some(ver) = attrs.get("Ver") {
                            version = ver.clone();
                        }
                    }
                    "Connection" if saw_root => {
                        let attrs = collect_attrs(e)?;
                        match build_connection_from_attrs(
                            &attrs,
                            &group_stack,
                            &version,
                            custom_passphrase,
                        ) {
                            Ok(imported) => items.push(imported),
                            Err(skip) => skipped.push(skip),
                        }
                    }
                    "Profile" if saw_root => {
                        if let Some(idx) = current_conn_idx {
                            let attrs = collect_attrs(e)?;
                            append_profile_from_attrs(
                                &mut items[idx],
                                &attrs,
                                &version,
                                custom_passphrase,
                            );
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                match tag.as_str() {
                    "Group" => {
                        group_stack.pop();
                    }
                    "Connection" => {
                        current_conn_idx = None;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(NcxError::Xml(err.to_string())),
            _ => {}
        }
        buf.clear();
    }

    if !saw_root {
        return Err(NcxError::NotNcxFile);
    }

    if !version.is_empty() && version != "1.1" && version != "1.2" {
        global_warnings.push(format!(
            "Unrecognized .ncx version `{version}`; encrypted passwords cannot be automatically decrypted."
        ));
    }

    let source_label = if version.is_empty() {
        "Navicat .ncx".to_string()
    } else {
        format!("Navicat .ncx (Ver {version})")
    };

    Ok(ImportPreview {
        source_label,
        items,
        skipped,
        warnings: global_warnings,
    })
}

fn local_name(e: &BytesStart<'_>) -> String {
    String::from_utf8_lossy(e.local_name().as_ref()).into_owned()
}

fn collect_attrs(e: &BytesStart<'_>) -> Result<HashMap<String, String>, NcxError> {
    let mut map = HashMap::new();
    for attr in e.attributes() {
        let attr = attr.map_err(|err| NcxError::Xml(err.to_string()))?;
        let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
        let val = attr
            .normalized_value(quick_xml::XmlVersion::default())
            .map_err(|err| NcxError::Xml(err.to_string()))?
            .into_owned();
        map.insert(key, val);
    }
    Ok(map)
}

fn map_driver(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MYSQL" => Some("mysql"),
        "MARIADB" => Some("mariadb"),
        "PGSQL" | "POSTGRESQL" | "POSTGRES" => Some("postgres"),
        "SQLITE" | "SQLITE3" => Some("sqlite"),
        "MSSQL" | "SQLSERVER" => Some("mssql"),
        "ORA" | "ORACLE" => Some("oracle"),
        "DM" | "DAMENG" => Some("dameng"),
        "MONGODB" | "MONGO" => Some("mongodb"),
        "REDIS" => Some("redis"),
        _ => None,
    }
}

fn parse_bool(val: Option<&String>) -> bool {
    val.is_some_and(|v| {
        let s = v.trim();
        s.eq_ignore_ascii_case("true") || s == "1" || s.eq_ignore_ascii_case("yes")
    })
}

fn non_empty(attrs: &HashMap<String, String>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn map_ssl_mode(raw: &str) -> SslMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "allow" => SslMode::Allow,
        "prefer" => SslMode::Prefer,
        "require" | "required" => SslMode::Require,
        "verify-ca" | "verify_ca" | "verifyca" => SslMode::VerifyCa,
        "verify-full" | "verify_full" | "verifyfull" => SslMode::VerifyFull,
        _ => SslMode::Prefer,
    }
}

fn map_color(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "red" | "orange" | "yellow" | "green" | "blue" | "purple" | "gray" => Some(lower),
        "grey" => Some("gray".into()),
        _ => None,
    }
}

fn build_connection_from_attrs(
    attrs: &HashMap<String, String>,
    group_stack: &[String],
    version: &str,
    custom_passphrase: Option<&str>,
) -> Result<ImportedConnection, SkippedImportEntry> {
    let raw_type = attrs
        .get("ConnType")
        .or_else(|| attrs.get("Type"))
        .map(String::as_str)
        .unwrap_or("");
    let raw_name = non_empty(attrs, "ConnectionName")
        .or_else(|| non_empty(attrs, "Name"))
        .unwrap_or_default();

    let Some(driver) = map_driver(raw_type) else {
        let label = if raw_name.is_empty() {
            "<unnamed>".to_string()
        } else {
            raw_name
        };
        return Err(SkippedImportEntry {
            name: label,
            reason: format!("unsupported connection type `{raw_type}`"),
        });
    };

    let mut conn = Connection::new(driver);
    let mut warnings = Vec::new();
    let mut unreadable_secret_fields = Vec::new();

    let (profile, secrets) = parse_profile_attrs(
        driver,
        "",
        attrs,
        version,
        custom_passphrase,
        &mut warnings,
        &mut unreadable_secret_fields,
    );
    conn.profiles = vec![profile];
    conn.active = 0;

    conn.name = if !raw_name.is_empty() {
        raw_name
    } else {
        conn.suggested_name()
    };

    if let Some(color_raw) = non_empty(attrs, "Color") {
        match map_color(&color_raw) {
            Some(c) => conn.color = Some(c),
            None => warnings.push(format!(
                "Unrecognized connection color `{color_raw}` ignored."
            )),
        }
    }
    if let Some(remark) = non_empty(attrs, "Remark") {
        conn.remark = remark;
    }

    // Unsupported enterprise auth / HTTP tunnel warnings (spec §4.5).
    if parse_bool(attrs.get("HTTPTunnel")) {
        warnings.push("HTTP tunnel is not supported in M6 and was skipped.".into());
    }
    if let Some(auth) = non_empty(attrs, "AuthenticationMethod")
        .or_else(|| non_empty(attrs, "AuthMethod"))
        .filter(|a| {
            let up = a.to_ascii_uppercase();
            up.contains("KERBEROS")
                || up.contains("PAM")
                || up.contains("AZURE")
                || up.contains("WINDOWS")
                || up.contains("GSSAPI")
        })
    {
        warnings.push(format!(
            "Unsupported authentication method `{auth}` was skipped; standard credentials will be used."
        ));
    }

    // Resolve group path from nested <Group> stack plus optional GroupName attribute.
    let mut group_path = group_stack.to_vec();
    if group_path.is_empty()
        && let Some(g) = non_empty(attrs, "GroupName").or_else(|| non_empty(attrs, "Group"))
    {
        for seg in g.split(['/', '\\']) {
            let seg = seg.trim();
            if !seg.is_empty() {
                group_path.push(seg.to_string());
            }
        }
    }

    Ok(ImportedConnection {
        connection: conn,
        group_path,
        profile_secrets: vec![secrets],
        warnings,
        unreadable_secret_fields,
    })
}

fn append_profile_from_attrs(
    target: &mut ImportedConnection,
    attrs: &HashMap<String, String>,
    version: &str,
    custom_passphrase: Option<&str>,
) {
    let profile_name = non_empty(attrs, "Name")
        .or_else(|| non_empty(attrs, "ProfileName"))
        .unwrap_or_else(|| format!("profile-{}", target.connection.profiles.len()));
    let (profile, secrets) = parse_profile_attrs(
        &target.connection.driver,
        &profile_name,
        attrs,
        version,
        custom_passphrase,
        &mut target.warnings,
        &mut target.unreadable_secret_fields,
    );
    target.connection.profiles.push(profile);
    target.profile_secrets.push(secrets);
}

fn parse_profile_attrs(
    driver: &str,
    profile_name: &str,
    attrs: &HashMap<String, String>,
    version: &str,
    custom_passphrase: Option<&str>,
    warnings: &mut Vec<String>,
    unreadable_secret_fields: &mut Vec<String>,
) -> (Profile, [Option<String>; 3]) {
    let defaults = driver_defaults(driver);
    let mut general = General {
        host: non_empty(attrs, "Host").unwrap_or_else(|| defaults.host.to_string()),
        port: defaults.port,
        user: non_empty(attrs, "UserName").unwrap_or_else(|| defaults.user.to_string()),
        database: non_empty(attrs, "Database")
            .or_else(|| non_empty(attrs, "InitialDatabase"))
            .or_else(|| defaults.database.map(str::to_string)),
        file: non_empty(attrs, "DatabaseFileName").or_else(|| non_empty(attrs, "FileName")),
        save_password: parse_bool(attrs.get("SavePassword")),
        ..General::default()
    };

    if let Some(port_raw) = non_empty(attrs, "Port") {
        match port_raw.parse::<u16>() {
            Ok(p) => general.port = Some(p),
            Err(_) => warnings.push(format!("Invalid port `{port_raw}`; using default port.")),
        }
    }

    let mut secrets: [Option<String>; 3] = [None, None, None];

    // Database password
    if let Some(raw_pw) = non_empty(attrs, "Password") {
        match decrypt_ncx_secret(&raw_pw, version, custom_passphrase) {
            Some(plain) if !plain.is_empty() => {
                secrets[0] = Some(plain);
                general.save_password = true;
            }
            Some(_) => {}
            None => {
                unreadable_secret_fields.push(label_field(profile_name, "general.password"));
            }
        }
    }

    // Advanced settings
    let mut advanced = Advanced::default();
    if let Some(enc) = non_empty(attrs, "Encoding") {
        advanced.encoding = enc;
    }
    advanced.auto_connect = parse_bool(attrs.get("AutoConnect"));
    if parse_bool(attrs.get("KeepAlive")) {
        let secs = non_empty(attrs, "KeepAliveInterval")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(240);
        advanced.keepalive_secs = Some(secs);
    }
    advanced.compression = parse_bool(attrs.get("Compression"));
    advanced.socket = non_empty(attrs, "Socket");
    if let Some(t) = non_empty(attrs, "ConnTimeout").and_then(|s| s.parse::<u32>().ok()) {
        advanced.connect_timeout_secs = Some(t);
    }
    if let Some(t) = non_empty(attrs, "ReadTimeout").and_then(|s| s.parse::<u32>().ok()) {
        advanced.read_timeout_secs = Some(t);
    }
    if let Some(t) = non_empty(attrs, "WriteTimeout").and_then(|s| s.parse::<u32>().ok()) {
        advanced.write_timeout_secs = Some(t);
    }
    if let Some(init) = non_empty(attrs, "InitQueries") {
        advanced.initial_queries = init;
    }

    // SSL settings
    let mut ssl = Ssl {
        enabled: parse_bool(attrs.get("SSL")),
        mode: non_empty(attrs, "SSL_Mode")
            .map(|m| map_ssl_mode(&m))
            .unwrap_or_default(),
        client_key: non_empty(attrs, "SSL_ClientKey"),
        client_cert: non_empty(attrs, "SSL_ClientCert"),
        ca_cert: non_empty(attrs, "SSL_CACert"),
        cipher: non_empty(attrs, "SSL_Cipher"),
        crl: non_empty(attrs, "SSL_CRL"),
        verify_server_cert: parse_bool(attrs.get("SSL_VerifyCert")),
        ..Ssl::default()
    };
    ssl.use_auth = ssl.client_key.is_some() || ssl.client_cert.is_some();
    for (label, path) in [
        ("SSL_ClientKey", ssl.client_key.as_deref()),
        ("SSL_ClientCert", ssl.client_cert.as_deref()),
        ("SSL_CACert", ssl.ca_cert.as_deref()),
    ] {
        if let Some(p) = path
            && !std::path::Path::new(p).exists()
        {
            warnings.push(format!("{label} path does not exist locally: {p}"));
        }
    }

    // SSH settings
    let mut ssh = Ssh {
        enabled: parse_bool(attrs.get("SSH")),
        host: non_empty(attrs, "SSH_Host").unwrap_or_default(),
        port: non_empty(attrs, "SSH_Port")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(22),
        user: non_empty(attrs, "SSH_UserName").unwrap_or_default(),
        save_password: parse_bool(attrs.get("SSH_SavePassword")),
        private_key: non_empty(attrs, "SSH_PrivateKey"),
        save_passphrase: parse_bool(attrs.get("SSH_SavePassphrase")),
        ..Ssh::default()
    };
    if let Some(auth_raw) = non_empty(attrs, "SSH_AuthenMethod") {
        match auth_raw.trim().to_ascii_lowercase().as_str() {
            "password" | "0" => ssh.auth = SshAuth::Password,
            "publickey" | "public_key" | "1" => ssh.auth = SshAuth::PublicKey,
            "both" | "2" => ssh.auth = SshAuth::Both,
            other => {
                warnings.push(format!(
                    "Unsupported SSH authentication method `{other}`; defaulted to password."
                ));
            }
        }
    }
    if let Some(pk) = ssh.private_key.as_deref()
        && !std::path::Path::new(pk).exists()
    {
        warnings.push(format!("SSH_PrivateKey path does not exist locally: {pk}"));
    }
    if let Some(raw_ssh_pw) = non_empty(attrs, "SSH_Password") {
        match decrypt_ncx_secret(&raw_ssh_pw, version, custom_passphrase) {
            Some(plain) if !plain.is_empty() => {
                secrets[1] = Some(plain);
                ssh.save_password = true;
            }
            Some(_) => {}
            None => {
                unreadable_secret_fields.push(label_field(profile_name, "ssh.password"));
            }
        }
    }
    if let Some(raw_ssh_pp) = non_empty(attrs, "SSH_Passphrase") {
        match decrypt_ncx_secret(&raw_ssh_pp, version, custom_passphrase) {
            Some(plain) if !plain.is_empty() => {
                secrets[2] = Some(plain);
                ssh.save_passphrase = true;
            }
            Some(_) => {}
            None => {
                unreadable_secret_fields.push(label_field(profile_name, "ssh.passphrase"));
            }
        }
    }

    let profile = Profile {
        name: profile_name.to_string(),
        general,
        advanced,
        ssl,
        ssh,
    };
    (profile, secrets)
}

fn label_field(profile_name: &str, field: &str) -> String {
    if profile_name.is_empty() {
        field.to_string()
    } else {
        format!("{profile_name}:{field}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v11_blowfish_and_v12_aes_round_trip_known_vectors() {
        // Known Navicat 11 & 12 test vectors with synthetic passwords
        let v11_ct = encrypt_ncx_v11("test_pass_11");
        assert_eq!(decrypt_ncx_v11(&v11_ct).as_deref(), Some("test_pass_11"));
        let v11_short = encrypt_ncx_v11("abc");
        assert_eq!(decrypt_ncx_v11(&v11_short).as_deref(), Some("abc"));

        let v12_ct = encrypt_ncx_v12("s3cret_v12!");
        assert_eq!(decrypt_ncx_v12(&v12_ct).as_deref(), Some("s3cret_v12!"));
        assert_eq!(
            decrypt_ncx_v12("DEADBEEF"),
            None,
            "short AES ciphertext rejected"
        );
    }

    #[test]
    fn parses_v12_ncx_with_groups_ssh_ssl_unknown_driver_and_bad_ciphertext() {
        let db_pw = encrypt_ncx_v12("pg_pass_123");
        let ssh_pw = encrypt_ncx_v12("ssh_pass_456");
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.2" ExportDate="2026-12-01">
  <Group Name="Staging">
    <Connection ConnectionName="staging_pg" ConnType="PGSQL" Host="db.example.invalid" Port="5432"
        Database="appdb" UserName="test_user" Password="{db_pw}" SavePassword="true"
        SSL="true" SSL_Mode="require" SSL_CACert="/nonexistent/ca.pem"
        SSH="true" SSH_Host="bastion.example.invalid" SSH_Port="2222" SSH_UserName="ops"
        SSH_AuthenMethod="Password" SSH_Password="{ssh_pw}" SSH_SavePassword="true"
        Color="blue" Remark="Synthetic staging PG" HTTPTunnel="true"
        SettingsLocation="/Users/fake/Navicat/ignored" />
    <Connection ConnectionName="bad_cipher_mysql" ConnType="MYSQL" Host="127.0.0.1" Port="3306"
        UserName="root" Password="NOT_VALID_HEX_OR_AES" SavePassword="true" />
  </Group>
  <Connection ConnectionName="legacy_odbc" ConnType="ODBC" Host="127.0.0.1" />
  <Connection ConnectionName="local_sqlite" ConnType="SQLITE" DatabaseFileName="/tmp/test.db" />
</Connections>"#
        );

        let preview = parse_ncx(xml.as_bytes(), None).unwrap();
        assert_eq!(preview.items.len(), 3);
        assert_eq!(preview.skipped.len(), 1);
        assert_eq!(preview.skipped[0].name, "legacy_odbc");
        assert!(preview.skipped[0].reason.contains("ODBC"));

        let pg = &preview.items[0];
        assert_eq!(pg.connection.driver, "postgres");
        assert_eq!(pg.group_path, vec!["Staging"]);
        assert_eq!(pg.profile_secrets[0][0].as_deref(), Some("pg_pass_123"));
        assert_eq!(pg.profile_secrets[0][1].as_deref(), Some("ssh_pass_456"));
        assert!(pg.connection.ssl.enabled);
        assert_eq!(pg.connection.ssl.mode, SslMode::Require);
        assert!(pg.connection.ssh.enabled);
        assert_eq!(pg.connection.ssh.port, 2222);
        assert_eq!(pg.connection.color.as_deref(), Some("blue"));
        assert!(pg.warnings.iter().any(|w| w.contains("HTTP tunnel")));
        assert!(pg.warnings.iter().any(|w| w.contains("SSL_CACert")));
        assert!(pg.unreadable_secret_fields.is_empty());

        let bad = &preview.items[1];
        assert_eq!(bad.connection.name, "bad_cipher_mysql");
        assert_eq!(bad.unreadable_secret_fields, vec!["general.password"]);
        assert_eq!(preview.unreadable_connection_count(), 1);

        let lite = &preview.items[2];
        assert_eq!(lite.connection.driver, "sqlite");
        assert_eq!(
            lite.connection.general.file.as_deref(),
            Some("/tmp/test.db")
        );
    }

    #[test]
    fn rejects_corrupted_xml_and_non_ncx_root() {
        assert!(matches!(
            parse_ncx(b"<Connections><broken", None),
            Err(NcxError::Xml(_))
        ));
        assert!(matches!(
            parse_ncx(b"<OtherRoot />", None),
            Err(NcxError::NotNcxFile)
        ));
    }

    #[test]
    fn unrecognized_ncx_version_never_silently_drops_password() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="2.0">
  <Connection ConnectionName="future_mysql" ConnType="MYSQL" Host="127.0.0.1" Port="3306"
      UserName="test_user" Password="AABBCCDD11223344AABBCCDD11223344" SavePassword="true" />
</Connections>"#;
        let preview = parse_ncx(xml.as_bytes(), None).unwrap();
        assert_eq!(preview.items.len(), 1);
        assert_eq!(
            preview.items[0].unreadable_secret_fields,
            vec!["general.password"]
        );
        assert!(preview.warnings.iter().any(|w| w.contains("2.0")));
    }
}
