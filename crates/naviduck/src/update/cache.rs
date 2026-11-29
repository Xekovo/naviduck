//! Content-addressed download storage. The OS releases the lock even after a kill.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use super::http::download_file_name;
use super::manifest::{InstallError, MAX_DOWNLOAD, UpdateAsset};

pub(super) fn io_error(error: impl std::fmt::Display) -> InstallError {
    InstallError::Other(error.to_string())
}

pub(super) fn download_dir() -> PathBuf {
    naviduck_model::paths::config_dir().join("updates")
}

pub(super) struct Cache {
    partial: PathBuf,
    ready: PathBuf,
    lock: File,
}

/// Holds the cache lock through installation, so another process cannot remove
/// or replace a package while the installer is opening it.
#[derive(Debug)]
pub(super) struct VerifiedDownload {
    path: PathBuf,
    _lock: File,
}

impl VerifiedDownload {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

fn paths(root: &Path, asset: &UpdateAsset) -> Result<(PathBuf, PathBuf), InstallError> {
    let hash = asset.sha256.trim();
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(InstallError::Checksum);
    }
    let name = download_file_name(&asset.name)
        .ok_or_else(|| io_error("download name is empty or invalid"))?;
    if asset.size > MAX_DOWNLOAD {
        return Err(io_error("download is larger than 512 MB"));
    }
    let dir = root.join(hash.to_ascii_lowercase());
    Ok((dir.join("download.part"), dir.join("ready").join(name)))
}

/// A hint for the dialog, not proof of integrity. Installation always rehashes.
pub(super) fn saved_bytes(root: &Path, asset: &UpdateAsset) -> Option<u64> {
    let (partial, ready) = paths(root, asset).ok()?;
    [ready, partial].iter().find_map(|path| {
        let meta = std::fs::symlink_metadata(path).ok()?;
        (meta.is_file()
            && !meta.file_type().is_symlink()
            && meta.len() > 0
            && meta.len() <= MAX_DOWNLOAD
            && (asset.size == 0 || meta.len() <= asset.size))
            .then_some(meta.len())
    })
}

impl Cache {
    pub(super) fn open(root: &Path, asset: &UpdateAsset) -> Result<Self, InstallError> {
        let (partial, ready) = paths(root, asset)?;
        private_dir(root)?;
        let dir = partial.parent().expect("cache has a parent");
        private_dir(dir)?;
        let lock = open_regular(&dir.join("download.lock"))?;
        lock.try_lock()
            .map_err(|error| io_error(format!("another update is using this package: {error}")))?;
        private_dir(ready.parent().expect("package has a parent"))?;
        Ok(Self {
            partial,
            ready,
            lock,
        })
    }

    pub(super) fn partial(&self) -> &Path {
        &self.partial
    }

    pub(super) fn ready(&self) -> &Path {
        &self.ready
    }

    pub(super) fn verified(self) -> VerifiedDownload {
        VerifiedDownload {
            path: self.ready,
            _lock: self.lock,
        }
    }
}

fn private_dir(path: &Path) -> Result<(), InstallError> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path).map_err(io_error)?;
    let meta = std::fs::symlink_metadata(path).map_err(io_error)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(io_error("the update path is not a private directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if meta.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                .map_err(io_error)?;
        }
    }
    Ok(())
}

pub(super) fn regular_file_len(path: &Path) -> Result<Option<u64>, InstallError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => Ok(Some(meta.len())),
        Ok(_) => Err(io_error("the update file is not a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

pub(super) fn open_regular(path: &Path) -> Result<File, InstallError> {
    let existing = regular_file_len(path)?.is_some();
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    if !existing {
        options.create_new(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path).map_err(io_error)
}
