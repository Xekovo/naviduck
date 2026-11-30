use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use naviduck_model::paths::write_atomic;
use naviduck_util::update::{hex_encode, normalize_sha256};
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::download::format_bytes;
use super::http::download_file_name;
use super::manifest::{InstallError, MAX_DOWNLOAD, UpdateAsset};

pub(super) const RESUME_META_VERSION: u32 = 1;
pub(super) const CHUNK_SIZE: usize = 64 * 1024;

static ACTIVE_DOWNLOADS: LazyLock<Mutex<HashSet<PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum ResumeState {
    #[default]
    Fresh,
    Partial {
        downloaded: u64,
        total: u64,
    },
    ReadyToInstall {
        total: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ResumeMeta {
    pub version: u32,
    pub tag: String,
    #[serde(default)]
    pub built_at: String,
    #[serde(default)]
    pub asset_id: Option<u64>,
    pub name: String,
    /// Original asset URL (`browser_download_url`), never a post-redirect CDN URL.
    pub url: String,
    #[serde(default)]
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

impl ResumeMeta {
    pub(super) fn from_asset(
        file_name: &str,
        asset: &UpdateAsset,
        expected_sha256: &str,
        size: u64,
        etag: Option<String>,
        last_modified: Option<String>,
    ) -> Self {
        Self {
            version: RESUME_META_VERSION,
            tag: asset.tag.clone(),
            built_at: asset.built_at.clone(),
            asset_id: asset.asset_id,
            name: file_name.to_string(),
            url: asset.url.clone(),
            size,
            sha256: expected_sha256.to_string(),
            updated_at: asset.updated_at.clone(),
            etag,
            last_modified,
        }
    }

    pub(super) fn matches_asset(
        &self,
        file_name: &str,
        asset: &UpdateAsset,
        expected_sha256: &str,
    ) -> bool {
        if self.version != RESUME_META_VERSION
            || self.name != file_name
            || self.tag != asset.tag
            || self.built_at != asset.built_at
            || self.url != asset.url
            || !self.sha256.eq_ignore_ascii_case(expected_sha256)
        {
            return false;
        }
        if asset.size > 0 && self.size > 0 && self.size != asset.size {
            return false;
        }
        match (self.asset_id, asset.asset_id) {
            (Some(a), Some(b)) if a != b => return false,
            (Some(_), None) | (None, Some(_)) => return false,
            _ => {}
        }
        if !asset.updated_at.is_empty()
            && !self.updated_at.is_empty()
            && self.updated_at != asset.updated_at
        {
            return false;
        }
        true
    }

    /// Strong ETag takes precedence per RFC 9110 §13.1.5; weak ETags must not be sent in `If-Range`.
    pub(super) fn if_range_value(&self) -> Option<&str> {
        if let Some(etag) = self.etag.as_deref()
            && !etag.is_empty()
            && !etag.starts_with("W/")
            && !etag.starts_with("w/")
        {
            return Some(etag);
        }
        self.last_modified.as_deref().filter(|s| !s.is_empty())
    }
}

pub(super) fn download_dir() -> Result<PathBuf, InstallError> {
    ensure_private_update_dir(&std::env::temp_dir().join("naviduck-update"))
}

pub(super) fn ensure_private_update_dir(dir: &Path) -> Result<PathBuf, InstallError> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(InstallError::Other(
                    "the update path is not a private directory".into(),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o077 != 0 {
                    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                        .map_err(|e| InstallError::Other(e.to_string()))?;
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.mode(0o700);
                match builder.create(dir) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                        return ensure_private_update_dir(dir);
                    }
                    Err(err) => return Err(InstallError::Other(err.to_string())),
                }
            }
            #[cfg(not(unix))]
            match std::fs::create_dir_all(dir) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    return ensure_private_update_dir(dir);
                }
                Err(err) => return Err(InstallError::Other(err.to_string())),
            }
        }
        Err(err) => return Err(InstallError::Other(err.to_string())),
    }
    Ok(dir.to_path_buf())
}

pub(super) fn ensure_regular_or_missing(
    path: &Path,
) -> Result<Option<std::fs::Metadata>, InstallError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.is_dir() {
                Err(InstallError::Other(format!(
                    "unexpected symlink or directory in update cache: {}",
                    path.display()
                )))
            } else {
                Ok(Some(meta))
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(InstallError::Other(err.to_string())),
    }
}

pub(super) fn part_path_for(final_path: &Path) -> PathBuf {
    let mut os = final_path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

pub(super) fn meta_path_for(final_path: &Path) -> PathBuf {
    let mut os = final_path.as_os_str().to_os_string();
    os.push(".part.json");
    PathBuf::from(os)
}

fn lock_path_for(final_path: &Path) -> PathBuf {
    let mut os = final_path.as_os_str().to_os_string();
    os.push(".lock");
    PathBuf::from(os)
}

pub(super) struct DownloadGuard {
    key: PathBuf,
    _lock_file: File,
}

impl DownloadGuard {
    pub(super) fn acquire(final_path: &Path) -> Result<Self, InstallError> {
        let key = std::fs::canonicalize(final_path.parent().unwrap_or_else(|| Path::new(".")))
            .unwrap_or_else(|_| {
                final_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf()
            })
            .join(final_path.file_name().unwrap_or_default());
        {
            let mut active = ACTIVE_DOWNLOADS
                .lock()
                .map_err(|_| InstallError::Other("update lock poisoned".into()))?;
            if !active.insert(key.clone()) {
                return Err(InstallError::Other(
                    t!("update.already_running").to_string(),
                ));
            }
        }
        let release_active = || {
            if let Ok(mut active) = ACTIVE_DOWNLOADS.lock() {
                active.remove(&key);
            }
        };
        let lock_path = lock_path_for(final_path);
        if let Err(err) = ensure_regular_or_missing(&lock_path) {
            release_active();
            return Err(err);
        }
        let lock_file = match OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
        {
            Ok(file) => file,
            Err(err) => {
                release_active();
                return Err(InstallError::Other(err.to_string()));
            }
        };
        if let Err(err) = lock_file.try_lock() {
            release_active();
            return match err {
                std::fs::TryLockError::WouldBlock => Err(InstallError::Other(
                    t!("update.already_running").to_string(),
                )),
                std::fs::TryLockError::Error(io_err) => {
                    Err(InstallError::Other(io_err.to_string()))
                }
            };
        }
        Ok(Self {
            key,
            _lock_file: lock_file,
        })
    }
}

impl Drop for DownloadGuard {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE_DOWNLOADS.lock() {
            active.remove(&self.key);
        }
    }
}

pub(super) fn load_resume_meta(meta_path: &Path) -> Option<ResumeMeta> {
    let bytes = std::fs::read(meta_path).ok()?;
    match serde_json::from_slice::<ResumeMeta>(&bytes) {
        Ok(meta) => Some(meta),
        Err(err) => {
            tracing::warn!(
                path = %meta_path.display(),
                %err,
                "update: ignoring corrupt resume metadata"
            );
            None
        }
    }
}

pub(super) fn save_resume_meta(meta_path: &Path, meta: &ResumeMeta) -> Result<(), InstallError> {
    let bytes = serde_json::to_vec_pretty(meta).map_err(|e| InstallError::Other(e.to_string()))?;
    write_atomic(meta_path, &bytes).map_err(|e| InstallError::Other(e.to_string()))
}

pub(super) fn remove_partial_files(part_path: &Path, meta_path: &Path) {
    let _ = std::fs::remove_file(part_path);
    let _ = std::fs::remove_file(meta_path);
}

pub(super) fn file_sha256(path: &Path) -> Result<String, InstallError> {
    let mut file = File::open(path).map_err(|e| InstallError::Other(e.to_string()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; CHUNK_SIZE];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| InstallError::Other(e.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

pub(super) fn verify_file_sha256(path: &Path, expected_sha256: &str) -> Result<bool, InstallError> {
    Ok(file_sha256(path)?.eq_ignore_ascii_case(expected_sha256))
}

pub(super) fn finalize_part(
    part_path: &Path,
    final_path: &Path,
    meta_path: &Path,
) -> Result<PathBuf, InstallError> {
    if ensure_regular_or_missing(final_path)?.is_some() {
        std::fs::remove_file(final_path).map_err(|e| InstallError::Other(e.to_string()))?;
    }
    std::fs::rename(part_path, final_path).map_err(|e| InstallError::Other(e.to_string()))?;
    let _ = std::fs::remove_file(meta_path);
    Ok(final_path.to_path_buf())
}

pub(super) fn open_part_for_resume(part_path: &Path, offset: u64) -> Result<File, InstallError> {
    let mut file = OpenOptions::new()
        .write(true)
        .open(part_path)
        .map_err(|e| InstallError::Other(e.to_string()))?;
    let current_len = file
        .metadata()
        .map_err(|e| InstallError::Other(e.to_string()))?
        .len();
    if current_len != offset {
        return Err(InstallError::Other(format!(
            "partial file length changed unexpectedly ({current_len} != {offset})"
        )));
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| InstallError::Other(e.to_string()))?;
    Ok(file)
}

pub(super) fn open_part_fresh(part_path: &Path) -> Result<File, InstallError> {
    ensure_regular_or_missing(part_path)?;
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(part_path)
        .map_err(|e| InstallError::Other(e.to_string()))
}

/// Inspects any existing partial or completed download for `asset` without mutating state.
pub(super) fn inspect_resume_state(asset: &UpdateAsset) -> ResumeState {
    let Ok(dir) = download_dir() else {
        return ResumeState::Fresh;
    };
    inspect_resume_state_in(&dir, asset)
}

pub(super) fn inspect_resume_state_in(dir: &Path, asset: &UpdateAsset) -> ResumeState {
    let expected_sha = normalize_sha256(&asset.sha256);
    let Some(file_name) = download_file_name(&asset.name) else {
        return ResumeState::Fresh;
    };
    if expected_sha.is_empty() {
        return ResumeState::Fresh;
    }
    let final_path = dir.join(file_name);
    if let Ok(Some(meta)) = ensure_regular_or_missing(&final_path)
        && (asset.size == 0 || meta.len() == asset.size)
        && verify_file_sha256(&final_path, &expected_sha).unwrap_or(false)
    {
        return ResumeState::ReadyToInstall { total: meta.len() };
    }
    let part_path = part_path_for(&final_path);
    let meta_path = meta_path_for(&final_path);
    let Ok(Some(part_meta)) = ensure_regular_or_missing(&part_path) else {
        return ResumeState::Fresh;
    };
    let Some(resume_meta) = load_resume_meta(&meta_path) else {
        return ResumeState::Fresh;
    };
    if !resume_meta.matches_asset(file_name, asset, &expected_sha) {
        return ResumeState::Fresh;
    }
    let downloaded = part_meta.len();
    let total = if resume_meta.size > 0 {
        resume_meta.size
    } else {
        asset.size
    };
    if downloaded == 0 || (total > 0 && downloaded > total) {
        return ResumeState::Fresh;
    }
    if total > 0 && downloaded == total {
        if verify_file_sha256(&part_path, &expected_sha).unwrap_or(false) {
            return ResumeState::ReadyToInstall { total };
        }
        return ResumeState::Fresh;
    }
    ResumeState::Partial { downloaded, total }
}

pub(super) enum PreparedState {
    AlreadyVerified(PathBuf),
    Resume { offset: u64, meta: Box<ResumeMeta> },
    Fresh,
}

pub(super) fn prepare_resume_state(
    final_path: &Path,
    part_path: &Path,
    meta_path: &Path,
    file_name: &str,
    asset: &UpdateAsset,
    expected_sha256: &str,
) -> Result<PreparedState, InstallError> {
    if let Some(final_meta) = ensure_regular_or_missing(final_path)? {
        let size_ok = asset.size == 0 || final_meta.len() == asset.size;
        if size_ok && verify_file_sha256(final_path, expected_sha256)? {
            tracing::info!(
                path = %final_path.display(),
                bytes = final_meta.len(),
                "update: reusing already downloaded and verified installer"
            );
            remove_partial_files(part_path, meta_path);
            return Ok(PreparedState::AlreadyVerified(final_path.to_path_buf()));
        }
        tracing::info!(
            path = %final_path.display(),
            "update: removing stale installer from previous version"
        );
        std::fs::remove_file(final_path).map_err(|e| InstallError::Other(e.to_string()))?;
    }

    let part_meta = ensure_regular_or_missing(part_path)?;
    let meta_file_meta = ensure_regular_or_missing(meta_path)?;
    let (Some(part_meta), Some(_)) = (part_meta, meta_file_meta) else {
        if part_path.exists() || meta_path.exists() {
            tracing::info!("update: incomplete partial state found, starting fresh");
            remove_partial_files(part_path, meta_path);
        }
        return Ok(PreparedState::Fresh);
    };

    let Some(resume_meta) = load_resume_meta(meta_path) else {
        remove_partial_files(part_path, meta_path);
        return Ok(PreparedState::Fresh);
    };
    if !resume_meta.matches_asset(file_name, asset, expected_sha256) {
        tracing::info!(
            old_tag = %resume_meta.tag,
            new_tag = %asset.tag,
            old_name = %resume_meta.name,
            new_name = %file_name,
            "update: partial download belongs to another release or asset, discarding"
        );
        remove_partial_files(part_path, meta_path);
        return Ok(PreparedState::Fresh);
    }

    let part_len = part_meta.len();
    if part_len == 0 || (asset.size > 0 && part_len > asset.size) || part_len > MAX_DOWNLOAD {
        tracing::warn!(
            part_len,
            expected = asset.size,
            "update: partial file size is invalid, discarding"
        );
        remove_partial_files(part_path, meta_path);
        return Ok(PreparedState::Fresh);
    }

    if asset.size > 0 && part_len == asset.size {
        if verify_file_sha256(part_path, expected_sha256)? {
            tracing::info!(
                bytes = part_len,
                "update: existing partial file already complete and verified"
            );
            let verified = finalize_part(part_path, final_path, meta_path)?;
            return Ok(PreparedState::AlreadyVerified(verified));
        }
        tracing::warn!(
            bytes = part_len,
            "update: full-sized partial file failed checksum, discarding"
        );
        remove_partial_files(part_path, meta_path);
        return Ok(PreparedState::Fresh);
    }

    tracing::info!(
        offset = part_len,
        expected = if resume_meta.size > 0 {
            resume_meta.size
        } else {
            asset.size
        },
        "update: hit resume checkpoint"
    );
    Ok(PreparedState::Resume {
        offset: part_len,
        meta: Box::new(resume_meta),
    })
}

#[cfg(unix)]
fn available_disk_space(dir: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;

    let path = CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(target_os = "windows")]
fn available_disk_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt as _;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut free = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(any(unix, target_os = "windows")))]
fn available_disk_space(_dir: &Path) -> Option<u64> {
    None
}

pub(super) fn check_disk_space(dir: &Path, needed: u64) -> Result<(), InstallError> {
    if needed == 0 {
        return Ok(());
    }
    if let Some(avail) = available_disk_space(dir)
        && avail < needed
    {
        return Err(InstallError::Other(
            t!(
                "update.disk_full",
                need = format_bytes(needed),
                available = format_bytes(avail)
            )
            .to_string(),
        ));
    }
    Ok(())
}
