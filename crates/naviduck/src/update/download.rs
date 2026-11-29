//! Resumable HTTP downloads, verified before anything reaches the installer.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use naviduck_util::update::hex_encode;
use sha2::{Digest, Sha256};

use super::cache::{Cache, VerifiedDownload, io_error, open_regular, regular_file_len};
use super::manifest::*;

/// The explicit root lets tests rebuild a downloader without process-global settings.
pub(super) fn download_verified_in(
    root: &Path,
    asset: &UpdateAsset,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<VerifiedDownload, InstallError> {
    let cache = Cache::open(root, asset)?;
    check_cancel(cancel)?;
    if let Some(len) = regular_file_len(cache.ready())? {
        if valid_length(len, asset.size) {
            let mut file = File::open(cache.ready()).map_err(io_error)?;
            let hasher = hash_prefix(&mut file, cancel)?;
            if matches_hash(hasher, asset) {
                on_progress(len, len);
                return Ok(cache.verified());
            }
        }
        std::fs::remove_file(cache.ready()).map_err(io_error)?;
    }
    let mut file = open_regular(cache.partial())?;
    let result = download_partial(asset, &mut file, cancel, &mut on_progress);
    // Sync even on a transport error or pause. No buffered writer sits between
    // the progress ticks and the OS, so a killed process leaves a usable prefix.
    let synced = file.sync_all().map_err(io_error);
    drop(file);
    if matches!(result, Err(InstallError::Checksum)) {
        std::fs::remove_file(cache.partial()).map_err(io_error)?;
    }
    result?;
    synced?;
    std::fs::rename(cache.partial(), cache.ready()).map_err(io_error)?;
    Ok(cache.verified())
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), InstallError> {
    if cancel.load(Ordering::Relaxed) {
        Err(InstallError::Cancelled)
    } else {
        Ok(())
    }
}

fn valid_length(len: u64, advertised: u64) -> bool {
    len <= MAX_DOWNLOAD && (advertised == 0 || len == advertised)
}

fn matches_hash(hasher: Sha256, asset: &UpdateAsset) -> bool {
    hex_encode(&hasher.finalize()).eq_ignore_ascii_case(asset.sha256.trim())
}

fn hash_prefix(file: &mut File, cancel: &AtomicBool) -> Result<Sha256, InstallError> {
    file.seek(SeekFrom::Start(0)).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buf = [0; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = file.read(&mut buf).map_err(io_error)?;
        if n == 0 {
            return Ok(hasher);
        }
        hasher.update(&buf[..n]);
    }
}

fn download_partial(
    asset: &UpdateAsset,
    file: &mut File,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(u64, u64),
) -> Result<(), InstallError> {
    let mut offset = file.metadata().map_err(io_error)?.len();
    if offset > MAX_DOWNLOAD || (asset.size > 0 && offset > asset.size) {
        file.set_len(0).map_err(io_error)?;
        offset = 0;
    }
    let mut hasher = hash_prefix(file, cancel)?;
    if offset > 0 {
        on_progress(offset, asset.size);
        if valid_length(offset, asset.size) && matches_hash(hasher.clone(), asset) {
            on_progress(offset, offset);
            return Ok(());
        }
        if asset.size > 0 && offset == asset.size {
            return Err(InstallError::Checksum);
        }
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(300)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut request_offset = offset;
    let mut response = loop {
        check_cancel(cancel)?;
        let mut request = agent
            .get(&asset.url)
            .header("User-Agent", USER_AGENT)
            .header("Accept-Encoding", "identity");
        if request_offset > 0 {
            request = request.header("Range", format!("bytes={request_offset}-"));
        }
        let response = request.call();
        check_cancel(cancel)?;
        let response = response.map_err(io_error)?;
        if response.status().as_u16() == 416 && request_offset > 0 {
            // A ready prefix was already hashed above. This one is incomplete;
            // retry once without Range, truncating only after a valid response.
            request_offset = 0;
            continue;
        }
        break response;
    };
    check_cancel(cancel)?;
    let plan = response_plan(
        response.status().as_u16(),
        response.headers(),
        request_offset,
        asset.size,
    )?;
    if plan.start == 0 {
        file.set_len(0).map_err(io_error)?;
        file.seek(SeekFrom::Start(0)).map_err(io_error)?;
        hasher = Sha256::new();
    }
    on_progress(plan.start, plan.total);
    let mut reader = response.body_mut().as_reader();
    let mut done = plan.start;
    let mut synced_at = done;
    let mut buf = [0; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let read = reader.read(&mut buf);
        check_cancel(cancel)?;
        let n = read.map_err(io_error)?;
        if n == 0 {
            break;
        }
        check_cancel(cancel)?;
        let next = done + n as u64;
        if next > MAX_DOWNLOAD || plan.end.is_some_and(|end| next > end) {
            return Err(io_error("download exceeds its declared length or 512 MB"));
        }
        file.write_all(&buf[..n]).map_err(io_error)?;
        hasher.update(&buf[..n]);
        done = next;
        if done - synced_at >= 4 * 1024 * 1024 {
            file.sync_data().map_err(io_error)?;
            synced_at = done;
        }
        on_progress(done, plan.total);
    }
    check_cancel(cancel)?;
    if plan.end.is_some_and(|end| done != end) || (plan.total > 0 && done != plan.total) {
        return Err(io_error(
            "download interrupted before the complete package arrived",
        ));
    }
    if !matches_hash(hasher, asset) {
        return Err(InstallError::Checksum);
    }
    Ok(())
}

struct ResponsePlan {
    start: u64,
    total: u64,
    /// Exclusive end of the response's byte range, if known.
    end: Option<u64>,
}

fn response_plan(
    status: u16,
    headers: &ureq::http::HeaderMap,
    offset: u64,
    advertised: u64,
) -> Result<ResponsePlan, InstallError> {
    let header = |name: &str| -> Result<Option<&str>, InstallError> {
        headers
            .get(name)
            .map(|value| value.to_str().map_err(io_error))
            .transpose()
    };
    if header("content-encoding")?.is_some_and(|value| !value.eq_ignore_ascii_case("identity")) {
        return Err(io_error(
            "the update response uses an unexpected content encoding",
        ));
    }
    let length = header("content-length")?
        .map(|value| value.parse::<u64>().map_err(io_error))
        .transpose()?;
    let plan = match status {
        200 => {
            if length.is_some_and(|len| advertised > 0 && len != advertised) {
                return Err(io_error("download size differs from the release manifest"));
            }
            let total = length.unwrap_or(advertised);
            ResponsePlan {
                start: 0,
                total,
                end: (total > 0).then_some(total),
            }
        }
        206 => {
            let range = header("content-range")?
                .and_then(|value| value.strip_prefix("bytes "))
                .and_then(|value| value.split_once('/'))
                .and_then(|(span, total)| {
                    let (start, end) = span.split_once('-')?;
                    Some((
                        start.parse::<u64>().ok()?,
                        end.parse::<u64>().ok()?,
                        total.parse::<u64>().ok()?,
                    ))
                })
                .ok_or_else(|| io_error("invalid Content-Range in update response"))?;
            let (start, last, total) = range;
            if start != offset
                || start > last
                || last >= total
                || length.is_some_and(|len| len != last - start + 1)
                || (advertised > 0 && total != advertised)
            {
                return Err(io_error(
                    "update response does not match the saved byte range",
                ));
            }
            ResponsePlan {
                start,
                total,
                end: Some(last + 1),
            }
        }
        _ => return Err(io_error(format!("update server returned HTTP {status}"))),
    };
    if plan.total > MAX_DOWNLOAD {
        return Err(io_error("download is larger than 512 MB"));
    }
    Ok(plan)
}

/// `0` when the total is unknown. Otherwise a percentage in `0..=100`.
pub(super) fn download_percent(done: u64, total: u64) -> u64 {
    done.saturating_mul(100)
        .checked_div(total)
        .unwrap_or(0)
        .min(100)
}

/// Repaint when the percentage changes. An unknown total has no percentage, so
/// any new byte count repaints the indeterminate bar's caption.
pub(super) fn progress_changed(shown: Option<(u64, u64)>, done: u64, total: u64) -> bool {
    let Some((prev_done, prev_total)) = shown else {
        return true;
    };
    if total == 0 {
        done != prev_done
    } else {
        download_percent(done, total) != download_percent(prev_done, prev_total)
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let n = bytes as f64;
    let (value, unit) = if n < KIB {
        return format!("{bytes} B");
    } else if n < KIB * KIB {
        (n / KIB, "KB")
    } else if n < KIB * KIB * KIB {
        (n / (KIB * KIB), "MB")
    } else {
        (n / (KIB * KIB * KIB), "GB")
    };
    format!("{value:.1} {unit}")
}

/// When a check reached GitHub. A transport error leaves this `None`, so the
/// next launch can try again instead of waiting two days.
pub(super) fn checked_at(found: &Result<Availability, String>, now: i64) -> Option<i64> {
    found.is_ok().then_some(now)
}

pub(super) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
