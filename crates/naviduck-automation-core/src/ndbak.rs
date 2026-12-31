//! Streaming `.ndbak` v1 backup archive reader and writer (`90-backup-automation.md` §3.2).
//!
//! Wire layout:
//! 1. `NDBAK_MAGIC` (8 bytes: `b"NDBAK\x01\x00\x00"`)
//! 2. `header_len: u32` LE + UTF-8 JSON [`NdbakHeader`]
//! 3. Payload envelope:
//!    - Encrypted: 24-byte random nonce prefix + chunks of `[plain_len: u32 LE? NO - chunk stream: [u32 chunk_ct_len][ciphertext]]`,
//!      where chunk `i` uses XChaCha20-Poly1305 with per-chunk nonce (`prefix[..16] || i.to_le_bytes()`)
//!      and AAD = `[i_le (8 bytes), is_final (1 byte)]`, derived via Argon2id.
//!    - Inner payload stream (gzip or raw):
//!      Length-prefixed JSON frames `[u32 LE len][frame json]`:
//!      - Frame 0: `NdbakFrame::Manifest(Vec<BackupObjectEntry>)`
//!      - Frames 1..: `NdbakFrame::Section(BackupSqlSection)`
//! 4. Trailing 32-byte SHA-256 footer over `[Magic .. PayloadEnvelopeEnd]`.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use argon2::Argon2;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use naviduck_model::backups::{
    NDBAK_MAGIC, NdbakCompression, NdbakEncryptedField, NdbakEncryptionMeta, NdbakHeader,
    read_header_from_reader,
};
use naviduck_model::object::ObjectKind;
use naviduck_transfer_core::io::AtomicFileWriter;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AutomationError;

const KDF_M_COST: u32 = 65_536;
const KDF_T_COST: u32 = 3;
const KDF_P_COST: u32 = 1;
const PLAIN_CHUNK_SIZE: usize = 64 * 1024;
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupPhase {
    Ddl,
    Data,
    AfterData,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupObjectEntry {
    pub kind: ObjectKind,
    pub name: String,
    pub row_count: u64,
    pub has_ddl: bool,
    pub has_data: bool,
    pub statements_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSqlSection {
    pub kind: ObjectKind,
    pub name: String,
    pub phase: BackupPhase,
    pub sql_statements: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
enum NdbakFrame {
    Manifest { objects: Vec<BackupObjectEntry> },
    Section(BackupSqlSection),
}

/// Streams SQL sections into a temporary spool file, then commits header + manifest +
/// sections (with optional gzip + Argon2id/XChaCha20-Poly1305) atomically with SHA-256 footer.
pub struct NdbakArchiveWriter {
    target_path: std::path::PathBuf,
    header: NdbakHeader,
    password: Option<String>,
    manifest: Vec<BackupObjectEntry>,
    spool: BufWriter<File>,
    raw_bytes: u64,
    total_rows: u64,
}

impl NdbakArchiveWriter {
    pub fn new(
        target_path: impl AsRef<Path>,
        mut header: NdbakHeader,
        compression: NdbakCompression,
        password: Option<String>,
    ) -> Result<Self, AutomationError> {
        if let Some(pwd) = password.as_deref()
            && pwd.is_empty()
        {
            return Err(AutomationError::InvalidOption(
                "backup encryption password cannot be empty".into(),
            ));
        }
        header.version = 1;
        header.compression = compression;
        header.encrypted = NdbakEncryptedField::None;
        let spool = tempfile::tempfile()?;
        Ok(Self {
            target_path: target_path.as_ref().to_path_buf(),
            header,
            password,
            manifest: Vec::new(),
            spool: BufWriter::new(spool),
            raw_bytes: 0,
            total_rows: 0,
        })
    }

    pub fn push_object_entry(&mut self, entry: BackupObjectEntry) {
        self.total_rows += entry.row_count;
        self.manifest.push(entry);
    }

    pub fn push_section(&mut self, section: &BackupSqlSection) -> Result<(), AutomationError> {
        if section.sql_statements.is_empty() {
            return Ok(());
        }
        let frame = NdbakFrame::Section(section.clone());
        let encoded = encode_frame_bytes(&frame)?;
        self.raw_bytes += encoded.len() as u64;
        self.spool.write_all(&encoded)?;
        Ok(())
    }

    pub fn finish(
        mut self,
        finished_at: String,
        comment: String,
    ) -> Result<NdbakHeader, AutomationError> {
        self.spool.flush()?;
        let mut spool_file = self
            .spool
            .into_inner()
            .map_err(|e| AutomationError::Io(e.into_error()))?;
        spool_file.seek(SeekFrom::Start(0))?;

        let manifest_bytes = encode_frame_bytes(&NdbakFrame::Manifest {
            objects: self.manifest.clone(),
        })?;
        self.raw_bytes += manifest_bytes.len() as u64;

        self.header.finished_at = finished_at;
        self.header.comment = comment;
        self.header.stats.objects = self.manifest.len();
        self.header.stats.rows = self.total_rows;
        self.header.stats.raw_bytes = self.raw_bytes;

        let cipher_key = if let Some(pwd) = &self.password {
            let mut salt = [0u8; 16];
            OsRng.fill_bytes(&mut salt);
            let meta = NdbakEncryptionMeta {
                kdf: "argon2id".into(),
                salt_b64: B64.encode(salt),
                m_cost: KDF_M_COST,
                t_cost: KDF_T_COST,
                p_cost: KDF_P_COST,
                cipher: "xchacha20poly1305".into(),
            };
            let key = derive_archive_key(pwd, &salt, KDF_M_COST, KDF_T_COST, KDF_P_COST)?;
            self.header.encrypted = NdbakEncryptedField::Encrypted(meta);
            Some(key)
        } else {
            None
        };

        let header_json = serde_json::to_vec(&self.header)
            .map_err(|e| AutomationError::InvalidArchive(e.to_string()))?;
        let header_len: u32 = header_json
            .len()
            .try_into()
            .map_err(|_| AutomationError::InvalidArchive("header exceeds u32 length".into()))?;

        let mut writer = AtomicFileWriter::create(&self.target_path)?;
        let mut hasher = Sha256::new();

        write_hashed(&mut writer, &mut hasher, NDBAK_MAGIC)?;
        write_hashed(&mut writer, &mut hasher, &header_len.to_le_bytes())?;
        write_hashed(&mut writer, &mut hasher, &header_json)?;

        {
            let mut envelope = EnvelopeWriter::new(&mut writer, &mut hasher, cipher_key.as_ref())?;
            match self.header.compression {
                NdbakCompression::Gzip => {
                    let mut gz = GzEncoder::new(&mut envelope, Compression::default());
                    gz.write_all(&manifest_bytes)?;
                    io::copy(&mut spool_file, &mut gz)?;
                    gz.finish()?;
                }
                NdbakCompression::None => {
                    envelope.write_all(&manifest_bytes)?;
                    io::copy(&mut spool_file, &mut envelope)?;
                }
            }
            envelope.finish()?;
        }

        let digest = hasher.finalize();
        writer.write_all(&digest)?;
        writer.commit()?;
        Ok(self.header)
    }
}

/// Verified streaming reader for `.ndbak` v1 archives.
pub struct NdbakArchiveReader {
    path: std::path::PathBuf,
    header: NdbakHeader,
    payload_offset: u64,
    payload_len: u64,
    key: Option<[u8; 32]>,
}

impl NdbakArchiveReader {
    /// Opens `path`, verifies header and SHA-256 footer checksum over `[header..payload_end]`,
    /// and validates password / decryption if encrypted.
    pub fn open(path: impl AsRef<Path>, password: Option<&str>) -> Result<Self, AutomationError> {
        let path_ref = path.as_ref();
        let mut file = File::open(path_ref)?;
        let total_len = file.metadata()?.len();
        if total_len < (NDBAK_MAGIC.len() + 4 + 32) as u64 {
            return Err(AutomationError::TruncatedArchive);
        }

        let mut reader = BufReader::new(&mut file);
        let (header, header_json) = read_header_from_reader(&mut reader).map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                AutomationError::TruncatedArchive
            } else {
                AutomationError::InvalidArchive(e.to_string())
            }
        })?;
        let payload_offset = NDBAK_MAGIC.len() as u64 + 4 + header_json.len() as u64;
        if total_len < payload_offset + 32 {
            return Err(AutomationError::TruncatedArchive);
        }
        let payload_len = total_len - payload_offset - 32;

        // Verify SHA-256 over [0 .. total_len - 32] before reading payload frames.
        reader.seek(SeekFrom::Start(0))?;
        let mut hasher = Sha256::new();
        let mut remaining = total_len - 32;
        let mut buf = [0u8; 64 * 1024];
        while remaining > 0 {
            let to_read = (remaining as usize).min(buf.len());
            reader.read_exact(&mut buf[..to_read])?;
            hasher.update(&buf[..to_read]);
            remaining -= to_read as u64;
        }
        let mut expected_digest = [0u8; 32];
        reader.read_exact(&mut expected_digest)?;
        let actual_digest: [u8; 32] = hasher.finalize().into();
        if actual_digest != expected_digest {
            return Err(AutomationError::ChecksumMismatch);
        }

        let key = match &header.encrypted {
            NdbakEncryptedField::None => None,
            NdbakEncryptedField::Encrypted(meta) => {
                let pwd = password.ok_or(AutomationError::PasswordRequired)?;
                if meta.kdf != "argon2id" || meta.cipher != "xchacha20poly1305" {
                    return Err(AutomationError::InvalidArchive(format!(
                        "unsupported encryption: {}/{}",
                        meta.kdf, meta.cipher
                    )));
                }
                let salt = B64
                    .decode(&meta.salt_b64)
                    .map_err(|_| AutomationError::InvalidArchive("invalid kdf salt".into()))?;
                Some(derive_archive_key(
                    pwd,
                    &salt,
                    meta.m_cost,
                    meta.t_cost,
                    meta.p_cost,
                )?)
            }
        };

        let archive = Self {
            path: path_ref.to_path_buf(),
            header,
            payload_offset,
            payload_len,
            key,
        };
        // Eagerly validate decryptability & frame 0 manifest on open.
        let _ = archive.read_manifest()?;
        Ok(archive)
    }

    pub fn header(&self) -> &NdbakHeader {
        &self.header
    }

    pub fn read_manifest(&self) -> Result<Vec<BackupObjectEntry>, AutomationError> {
        let mut stream = self.open_payload_stream()?;
        let frame = read_next_frame(&mut stream)?.ok_or(AutomationError::TruncatedArchive)?;
        match frame {
            NdbakFrame::Manifest { objects } => Ok(objects),
            NdbakFrame::Section(_) => Err(AutomationError::InvalidArchive(
                "expected manifest as frame 0".into(),
            )),
        }
    }

    pub fn for_each_section<F>(&self, mut f: F) -> Result<(), AutomationError>
    where
        F: FnMut(BackupSqlSection) -> Result<(), AutomationError>,
    {
        let mut stream = self.open_payload_stream()?;
        let Some(first) = read_next_frame(&mut stream)? else {
            return Err(AutomationError::TruncatedArchive);
        };
        if !matches!(first, NdbakFrame::Manifest { .. }) {
            return Err(AutomationError::InvalidArchive(
                "expected manifest as frame 0".into(),
            ));
        }
        while let Some(frame) = read_next_frame(&mut stream)? {
            match frame {
                NdbakFrame::Section(sec) => f(sec)?,
                NdbakFrame::Manifest { .. } => {
                    return Err(AutomationError::InvalidArchive(
                        "unexpected duplicate manifest frame".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn open_payload_stream(&self) -> Result<Box<dyn Read>, AutomationError> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.payload_offset))?;
        let bounded = file.take(self.payload_len);
        let raw_reader: Box<dyn Read> = match self.key {
            Some(key) => Box::new(ChunkedAeadReader::new(bounded, key)?),
            None => Box::new(bounded),
        };
        Ok(match self.header.compression {
            NdbakCompression::Gzip => Box::new(GzDecoder::new(raw_reader)),
            NdbakCompression::None => raw_reader,
        })
    }
}

fn encode_frame_bytes(frame: &NdbakFrame) -> Result<Vec<u8>, AutomationError> {
    let json =
        serde_json::to_vec(frame).map_err(|e| AutomationError::InvalidArchive(e.to_string()))?;
    let len: u32 = json
        .len()
        .try_into()
        .map_err(|_| AutomationError::InvalidArchive("frame exceeds u32".into()))?;
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&json);
    Ok(out)
}

fn read_next_frame<R: Read>(reader: &mut R) -> Result<Option<NdbakFrame>, AutomationError> {
    let mut len_buf = [0u8; 4];
    if !read_exact_or_eof(reader, &mut len_buf)? {
        return Ok(None);
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(AutomationError::InvalidArchive(
            "invalid frame length in archive".into(),
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            AutomationError::TruncatedArchive
        } else {
            AutomationError::Io(e)
        }
    })?;
    let frame: NdbakFrame = serde_json::from_slice(&payload)
        .map_err(|e| AutomationError::InvalidArchive(e.to_string()))?;
    Ok(Some(frame))
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<bool, AutomationError> {
    let mut off = 0usize;
    while off < buf.len() {
        let n = reader.read(&mut buf[off..]).map_err(map_read_error)?;
        if n == 0 {
            if off == 0 {
                return Ok(false);
            }
            return Err(AutomationError::TruncatedArchive);
        }
        off += n;
    }
    Ok(true)
}

fn map_read_error(err: io::Error) -> AutomationError {
    if err.kind() == io::ErrorKind::PermissionDenied {
        return AutomationError::WrongPasswordOrCorrupt;
    }
    if let Some(inner) = err.get_ref()
        && inner.to_string().contains("aead auth")
    {
        return AutomationError::WrongPasswordOrCorrupt;
    }
    if err.kind() == io::ErrorKind::UnexpectedEof {
        return AutomationError::TruncatedArchive;
    }
    AutomationError::Io(err)
}

fn write_hashed<W: Write>(
    writer: &mut W,
    hasher: &mut Sha256,
    bytes: &[u8],
) -> Result<(), AutomationError> {
    writer.write_all(bytes)?;
    hasher.update(bytes);
    Ok(())
}

fn derive_archive_key(
    password: &str,
    salt: &[u8],
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
) -> Result<[u8; 32], AutomationError> {
    let params = argon2::Params::new(m_cost, t_cost, p_cost, Some(32))
        .map_err(|e| AutomationError::InvalidArchive(format!("kdf params: {e}")))?;
    let argon = Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| AutomationError::InvalidArchive(format!("kdf failed: {e}")))?;
    Ok(key)
}

fn chunk_nonce(prefix: &[u8; 24], index: u64) -> [u8; 24] {
    let mut out = *prefix;
    out[16..24].copy_from_slice(&index.to_le_bytes());
    out
}

fn chunk_aad(index: u64, is_final: bool) -> [u8; 9] {
    let mut aad = [0u8; 9];
    aad[..8].copy_from_slice(&index.to_le_bytes());
    aad[8] = u8::from(is_final);
    aad
}

struct EnvelopeWriter<'a> {
    writer: &'a mut AtomicFileWriter,
    hasher: &'a mut Sha256,
    enc: Option<ChunkedEncryptor>,
}

struct ChunkedEncryptor {
    cipher: XChaCha20Poly1305,
    nonce_prefix: [u8; 24],
    chunk_index: u64,
    buf: Vec<u8>,
}

impl<'a> EnvelopeWriter<'a> {
    fn new(
        writer: &'a mut AtomicFileWriter,
        hasher: &'a mut Sha256,
        key: Option<&[u8; 32]>,
    ) -> Result<Self, AutomationError> {
        let enc = if let Some(k) = key {
            let mut prefix = [0u8; 24];
            OsRng.fill_bytes(&mut prefix);
            write_hashed(writer, hasher, &prefix)?;
            Some(ChunkedEncryptor {
                cipher: XChaCha20Poly1305::new(k.into()),
                nonce_prefix: prefix,
                chunk_index: 0,
                buf: Vec::with_capacity(PLAIN_CHUNK_SIZE),
            })
        } else {
            None
        };
        Ok(Self {
            writer,
            hasher,
            enc,
        })
    }

    fn finish(mut self) -> Result<(), AutomationError> {
        if let Some(mut enc) = self.enc.take() {
            let chunk = std::mem::take(&mut enc.buf);
            Self::emit_chunk(self.writer, self.hasher, &mut enc, &chunk, true)?;
        }
        Ok(())
    }

    fn emit_chunk(
        writer: &mut AtomicFileWriter,
        hasher: &mut Sha256,
        enc: &mut ChunkedEncryptor,
        plain: &[u8],
        is_final: bool,
    ) -> Result<(), AutomationError> {
        let nonce_bytes = chunk_nonce(&enc.nonce_prefix, enc.chunk_index);
        let aad = chunk_aad(enc.chunk_index, is_final);
        let ct = enc
            .cipher
            .encrypt(
                XNonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plain,
                    aad: &aad,
                },
            )
            .map_err(|_| AutomationError::InvalidArchive("AEAD encryption failed".into()))?;
        let ct_len: u32 = ct
            .len()
            .try_into()
            .map_err(|_| AutomationError::InvalidArchive("chunk too large".into()))?;
        let mut header = [0u8; 5];
        header[..4].copy_from_slice(&ct_len.to_le_bytes());
        header[4] = u8::from(is_final);
        write_hashed(writer, hasher, &header)?;
        write_hashed(writer, hasher, &ct)?;
        enc.chunk_index += 1;
        Ok(())
    }
}

impl Write for EnvelopeWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(enc) = self.enc.as_mut() else {
            self.writer.write_all(buf)?;
            self.hasher.update(buf);
            return Ok(buf.len());
        };
        let mut rest = buf;
        while !rest.is_empty() {
            let avail = PLAIN_CHUNK_SIZE - enc.buf.len();
            let take = avail.min(rest.len());
            enc.buf.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if enc.buf.len() == PLAIN_CHUNK_SIZE && !rest.is_empty() {
                let full = std::mem::replace(&mut enc.buf, Vec::with_capacity(PLAIN_CHUNK_SIZE));
                EnvelopeWriter::emit_chunk(self.writer, self.hasher, enc, &full, false)
                    .map_err(io::Error::other)?;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

struct ChunkedAeadReader<R> {
    inner: R,
    cipher: XChaCha20Poly1305,
    nonce_prefix: [u8; 24],
    chunk_index: u64,
    plain_buf: Vec<u8>,
    pos: usize,
    done: bool,
}

impl<R: Read> ChunkedAeadReader<R> {
    fn new(mut inner: R, key: [u8; 32]) -> Result<Self, AutomationError> {
        let mut nonce_prefix = [0u8; 24];
        inner.read_exact(&mut nonce_prefix).map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                AutomationError::TruncatedArchive
            } else {
                AutomationError::Io(e)
            }
        })?;
        Ok(Self {
            inner,
            cipher: XChaCha20Poly1305::new((&key).into()),
            nonce_prefix,
            chunk_index: 0,
            plain_buf: Vec::new(),
            pos: 0,
            done: false,
        })
    }

    fn next_chunk(&mut self) -> io::Result<bool> {
        if self.done {
            return Ok(false);
        }
        let mut hdr = [0u8; 5];
        if let Err(err) = self.inner.read_exact(&mut hdr) {
            return if err.kind() == io::ErrorKind::UnexpectedEof {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "missing final AEAD chunk",
                ))
            } else {
                Err(err)
            };
        }
        let ct_len = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        let is_final = hdr[4] != 0;
        if ct_len == 0 || ct_len > PLAIN_CHUNK_SIZE + 64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid encrypted chunk length",
            ));
        }
        let mut ct = vec![0u8; ct_len];
        self.inner.read_exact(&mut ct)?;
        let nonce_bytes = chunk_nonce(&self.nonce_prefix, self.chunk_index);
        let aad = chunk_aad(self.chunk_index, is_final);
        let plain = self
            .cipher
            .decrypt(
                XNonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &ct,
                    aad: &aad,
                },
            )
            .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "aead auth failed"))?;
        self.chunk_index += 1;
        self.plain_buf = plain;
        self.pos = 0;
        self.done = is_final;
        Ok(true)
    }
}

impl<R: Read> Read for ChunkedAeadReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.plain_buf.len() {
            if !self.next_chunk()? {
                return Ok(0);
            }
        }
        let avail = &self.plain_buf[self.pos..];
        let n = avail.len().min(buf.len());
        buf[..n].copy_from_slice(&avail[..n]);
        self.pos += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use naviduck_model::backups::{NdbakCompression, NdbakStats};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_ndbak(name: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join("naviduck-ndbak-tests");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!(
            "{}-{}-{name}.ndbak",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn sample_header() -> NdbakHeader {
        NdbakHeader {
            version: 1,
            backup_id: "b1".into(),
            connection_id: "c1".into(),
            connection_name: "local".into(),
            driver: "sqlite".into(),
            database: "main".into(),
            schema: None,
            server_version: "3.45".into(),
            started_at: "2026-12-31T00:00:00Z".into(),
            finished_at: String::new(),
            comment: "initial".into(),
            compression: NdbakCompression::Gzip,
            encrypted: NdbakEncryptedField::None,
            stats: NdbakStats::default(),
        }
    }

    #[test]
    fn round_trip_uncompressed_compressed_and_encrypted_archives() {
        for (label, compression, password) in [
            ("plain-raw", NdbakCompression::None, None),
            ("plain-gzip", NdbakCompression::Gzip, None),
            ("enc-gzip", NdbakCompression::Gzip, Some("s3cret-pass!")),
        ] {
            let path = temp_ndbak(label);
            let mut writer = NdbakArchiveWriter::new(
                &path,
                sample_header(),
                compression,
                password.map(str::to_string),
            )
            .unwrap();
            writer.push_object_entry(BackupObjectEntry {
                kind: ObjectKind::Table,
                name: "items".into(),
                row_count: 2,
                has_ddl: true,
                has_data: true,
                statements_count: 2,
            });
            writer
                .push_section(&BackupSqlSection {
                    kind: ObjectKind::Table,
                    name: "items".into(),
                    phase: BackupPhase::Ddl,
                    sql_statements: vec!["CREATE TABLE items (id INT PRIMARY KEY)".into()],
                })
                .unwrap();
            writer
                .push_section(&BackupSqlSection {
                    kind: ObjectKind::Table,
                    name: "items".into(),
                    phase: BackupPhase::Data,
                    sql_statements: vec!["INSERT INTO items VALUES (1), (2);".into()],
                })
                .unwrap();
            let header = writer
                .finish("2026-12-31T00:00:01Z".into(), "done".into())
                .unwrap();
            assert_eq!(header.stats.objects, 1);
            assert_eq!(header.stats.rows, 2);

            if password.is_some() {
                assert!(matches!(
                    NdbakArchiveReader::open(&path, None),
                    Err(AutomationError::PasswordRequired)
                ));
                assert!(matches!(
                    NdbakArchiveReader::open(&path, Some("wrong-password")),
                    Err(AutomationError::WrongPasswordOrCorrupt)
                ));
            }

            let reader = NdbakArchiveReader::open(&path, password).unwrap();
            assert_eq!(reader.header().comment, "done");
            let manifest = reader.read_manifest().unwrap();
            assert_eq!(manifest.len(), 1);
            assert_eq!(manifest[0].name, "items");

            let mut sections = Vec::new();
            reader
                .for_each_section(|s| {
                    sections.push(s);
                    Ok(())
                })
                .unwrap();
            assert_eq!(sections.len(), 2);

            // Tamper with one byte inside payload -> must reject checksum
            let mut bytes = std::fs::read(&path).unwrap();
            let mid = bytes.len() / 2;
            bytes[mid] ^= 0x55;
            let tampered = temp_ndbak(&format!("{label}-tampered"));
            std::fs::write(&tampered, &bytes).unwrap();
            assert!(NdbakArchiveReader::open(&tampered, password).is_err());

            // Truncate file -> must reject
            let truncated = temp_ndbak(&format!("{label}-truncated"));
            std::fs::write(&truncated, &bytes[..bytes.len() - 10]).unwrap();
            assert!(NdbakArchiveReader::open(&truncated, password).is_err());

            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(tampered);
            let _ = std::fs::remove_file(truncated);
        }
    }

    #[test]
    fn aborted_writer_never_overwrites_existing_backup() {
        let path = temp_ndbak("existing");
        std::fs::write(&path, b"keep-existing-archive").unwrap();
        {
            let mut writer =
                NdbakArchiveWriter::new(&path, sample_header(), NdbakCompression::Gzip, None)
                    .unwrap();
            writer
                .push_section(&BackupSqlSection {
                    kind: ObjectKind::Table,
                    name: "t".into(),
                    phase: BackupPhase::Ddl,
                    sql_statements: vec!["CREATE TABLE t (a INT)".into()],
                })
                .unwrap();
            // Drop without finish()
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"keep-existing-archive");
        let _ = std::fs::remove_file(path);
    }
}
