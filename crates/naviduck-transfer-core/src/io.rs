//! Safe file I/O helpers: sibling temporary file writes with fsync + atomic rename and
//! automatic cleanup on cancellation or failure.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Writes bytes into a sibling temp file in the target's parent directory and atomically renames
/// it onto the target path only on [`AtomicFileWriter::commit`].
pub struct AtomicFileWriter {
    target: PathBuf,
    temp: PathBuf,
    writer: Option<BufWriter<File>>,
    committed: bool,
}

impl AtomicFileWriter {
    pub fn create(target: &Path) -> io::Result<Self> {
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let stem = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("export");
        let pid = std::process::id();
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".{stem}.naviduck-tmp-{pid}-{seq}"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        Ok(Self {
            target: target.to_path_buf(),
            temp,
            writer: Some(BufWriter::with_capacity(64 * 1024, file)),
            committed: false,
        })
    }

    /// Flushes buffered data, syncs to disk, and renames the temporary file over `target`.
    pub fn commit(mut self) -> io::Result<()> {
        if let Some(writer) = self.writer.take() {
            let file = writer.into_inner().map_err(|e| e.into_error())?;
            file.sync_data()?;
        }
        fs::rename(&self.temp, &self.target)?;
        self.committed = true;
        Ok(())
    }
}

impl Write for AtomicFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writer
            .as_mut()
            .expect("writer present before commit")
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer
            .as_mut()
            .expect("writer present before commit")
            .flush()
    }
}

impl Drop for AtomicFileWriter {
    fn drop(&mut self) {
        if !self.committed {
            drop(self.writer.take());
            let _ = fs::remove_file(&self.temp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aborted_write_cleans_temp_file_and_keeps_original() {
        let dir = std::env::temp_dir().join(format!(
            "naviduck-transfer-io-test-{}",
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("out.csv");
        fs::write(&target, b"original").unwrap();

        {
            let mut w = AtomicFileWriter::create(&target).unwrap();
            w.write_all(b"partial").unwrap();
            w.flush().unwrap();
            // Drop without commit simulates cancel / error
        }

        assert_eq!(fs::read(&target).unwrap(), b"original");
        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, ["out.csv"]);

        let mut ok = AtomicFileWriter::create(&target).unwrap();
        ok.write_all(b"committed").unwrap();
        ok.commit().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"committed");
        let _ = fs::remove_dir_all(&dir);
    }
}
