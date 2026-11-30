use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use naviduck_util::update::{ContentRange, normalize_sha256, parse_content_range};
use rust_i18n::t;

use super::http::*;
use super::manifest::*;
pub(super) use super::resume::*;

const FLUSH_INTERVAL_BYTES: u64 = 1024 * 1024;
const MAX_RETRY_AFTER_SECS: u64 = 30;

#[derive(Clone, Copy, Debug)]
pub(super) struct RetryPolicy {
    pub max_consecutive_failures: usize,
    pub max_total_attempts: usize,
    pub base_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_consecutive_failures: 4,
            max_total_attempts: 16,
            base_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(16),
        }
    }
}

fn header_str(headers: &ureq::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn retry_after_delay(headers: &ureq::http::HeaderMap, default: Duration) -> Duration {
    if let Some(secs) = header_str(headers, "retry-after").and_then(|s| s.parse::<u64>().ok()) {
        return Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS));
    }
    default
}

fn backoff_duration(policy: RetryPolicy, failures: usize) -> Duration {
    let shift = failures.saturating_sub(1).min(6) as u32;
    policy
        .base_backoff
        .saturating_mul(1u32 << shift)
        .min(policy.max_backoff)
}

struct DownloadContext<'a> {
    dir: &'a Path,
    final_path: &'a Path,
    part_path: &'a Path,
    meta_path: &'a Path,
    file_name: &'a str,
    expected_sha256: &'a str,
    asset: &'a UpdateAsset,
    policy: RetryPolicy,
    cancel: &'a AtomicBool,
    pause: &'a AtomicBool,
}

impl DownloadContext<'_> {
    fn sleep_with_controls(&self, duration: Duration) -> Result<(), InstallError> {
        let step = Duration::from_millis(100);
        let mut elapsed = Duration::ZERO;
        while elapsed < duration {
            if self.cancel.load(Ordering::Relaxed) {
                remove_partial_files(self.part_path, self.meta_path);
                return Err(InstallError::Cancelled);
            }
            if self.pause.load(Ordering::Relaxed) {
                return Err(InstallError::Paused);
            }
            let slice = (duration - elapsed).min(step);
            std::thread::sleep(slice);
            elapsed += slice;
        }
        Ok(())
    }

    fn wait_before_retry(
        &self,
        consecutive_failures: usize,
        delay: Duration,
        exhausted_message: String,
    ) -> Result<(), InstallError> {
        if consecutive_failures > self.policy.max_consecutive_failures {
            return Err(InstallError::Other(exhausted_message));
        }
        self.sleep_with_controls(delay)
    }
}

enum ResponseAction {
    Stream {
        file: File,
        total: u64,
    },
    Retry {
        delay: Option<Duration>,
        reset_progress: bool,
    },
    Finished(PathBuf),
}

fn handle_http_response(
    ctx: &DownloadContext<'_>,
    response: &ureq::http::Response<ureq::Body>,
    offset: &mut u64,
    resume_meta: &mut Option<ResumeMeta>,
    consecutive_failures: &mut usize,
    on_progress: &mut impl FnMut(u64, u64),
) -> Result<ResponseAction, InstallError> {
    let status = response.status().as_u16();
    let headers = response.headers();
    let resp_etag = header_str(headers, "etag");
    let resp_last_modified = header_str(headers, "last-modified");
    let resp_content_len = header_str(headers, "content-length")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&n| n > 0);
    let resp_content_range = header_str(headers, "content-range");

    match status {
        206 if *offset > 0 => {
            let parsed = resp_content_range.as_deref().and_then(parse_content_range);
            let Some(ContentRange::Bytes { start, end, total }) = parsed else {
                tracing::warn!(
                    offset = *offset,
                    header = ?resp_content_range,
                    "update: invalid Content-Range on 206, restarting from 0"
                );
                remove_partial_files(ctx.part_path, ctx.meta_path);
                *offset = 0;
                *resume_meta = None;
                *consecutive_failures += 1;
                if *consecutive_failures > ctx.policy.max_consecutive_failures {
                    return Err(InstallError::Other("invalid 206 Content-Range".into()));
                }
                return Ok(ResponseAction::Retry {
                    delay: None,
                    reset_progress: true,
                });
            };
            if start != *offset {
                tracing::warn!(
                    expected_start = *offset,
                    got_start = start,
                    "update: 206 Content-Range start mismatch, restarting from 0"
                );
                remove_partial_files(ctx.part_path, ctx.meta_path);
                *offset = 0;
                *resume_meta = None;
                *consecutive_failures += 1;
                if *consecutive_failures > ctx.policy.max_consecutive_failures {
                    return Err(InstallError::Other("mismatched 206 Content-Range".into()));
                }
                return Ok(ResponseAction::Retry {
                    delay: None,
                    reset_progress: true,
                });
            }
            let resolved_total = total.unwrap_or_else(|| {
                if ctx.asset.size > 0 {
                    ctx.asset.size
                } else {
                    end + 1
                }
            });
            if resolved_total > MAX_DOWNLOAD {
                remove_partial_files(ctx.part_path, ctx.meta_path);
                return Err(InstallError::Other("download is larger than 512 MB".into()));
            }
            if ctx.asset.size > 0 && resolved_total != ctx.asset.size {
                tracing::warn!(
                    expected = ctx.asset.size,
                    got = resolved_total,
                    "update: 206 total size disagrees with manifest, discarding partial file"
                );
                remove_partial_files(ctx.part_path, ctx.meta_path);
                return Err(InstallError::Other(
                    "server content size does not match manifest".into(),
                ));
            }
            check_disk_space(ctx.dir, resolved_total.saturating_sub(*offset))?;
            tracing::info!(
                offset = *offset,
                total = resolved_total,
                "update: received 206 Partial Content, resuming"
            );
            let updated_meta = ResumeMeta::from_asset(
                ctx.file_name,
                ctx.asset,
                ctx.expected_sha256,
                resolved_total,
                resp_etag.or_else(|| resume_meta.as_ref().and_then(|m| m.etag.clone())),
                resp_last_modified
                    .or_else(|| resume_meta.as_ref().and_then(|m| m.last_modified.clone())),
            );
            save_resume_meta(ctx.meta_path, &updated_meta)?;
            *resume_meta = Some(updated_meta);
            Ok(ResponseAction::Stream {
                file: open_part_for_resume(ctx.part_path, *offset)?,
                total: resolved_total,
            })
        }
        200 => {
            if *offset > 0 {
                tracing::info!(
                    prev_offset = *offset,
                    "update: received 200 OK instead of 206, falling back to full download"
                );
                *offset = 0;
            }
            let resolved_total = resp_content_len.unwrap_or(ctx.asset.size);
            if resolved_total > MAX_DOWNLOAD {
                remove_partial_files(ctx.part_path, ctx.meta_path);
                return Err(InstallError::Other("download is larger than 512 MB".into()));
            }
            if ctx.asset.size > 0 && resp_content_len.is_some_and(|n| n != ctx.asset.size) {
                remove_partial_files(ctx.part_path, ctx.meta_path);
                return Err(InstallError::Other(
                    "server content length does not match manifest size".into(),
                ));
            }
            check_disk_space(ctx.dir, resolved_total)?;
            let file = open_part_fresh(ctx.part_path)?;
            let fresh_meta = ResumeMeta::from_asset(
                ctx.file_name,
                ctx.asset,
                ctx.expected_sha256,
                resolved_total,
                resp_etag,
                resp_last_modified,
            );
            save_resume_meta(ctx.meta_path, &fresh_meta)?;
            *resume_meta = Some(fresh_meta);
            Ok(ResponseAction::Stream {
                file,
                total: resolved_total,
            })
        }
        416 if *offset > 0 => {
            let unsatisfied_total = resp_content_range
                .as_deref()
                .and_then(parse_content_range)
                .and_then(|cr| match cr {
                    ContentRange::Unsatisfied { total } | ContentRange::Bytes { total, .. } => {
                        total
                    }
                });
            tracing::warn!(
                offset = *offset,
                ?unsatisfied_total,
                "update: received 416 Range Not Satisfiable"
            );
            if (ctx.asset.size > 0 && *offset == ctx.asset.size)
                || unsatisfied_total == Some(*offset)
            {
                if verify_file_sha256(ctx.part_path, ctx.expected_sha256)? {
                    tracing::info!(
                        bytes = *offset,
                        "update: 416 partial file matches checksum, finalizing"
                    );
                    let verified = finalize_part(ctx.part_path, ctx.final_path, ctx.meta_path)?;
                    on_progress(*offset, *offset);
                    return Ok(ResponseAction::Finished(verified));
                }
                tracing::warn!("update: 416 partial file failed checksum, discarding");
            }
            remove_partial_files(ctx.part_path, ctx.meta_path);
            *offset = 0;
            *resume_meta = None;
            *consecutive_failures += 1;
            if *consecutive_failures > ctx.policy.max_consecutive_failures {
                return Err(InstallError::Other(
                    "server rejected range request repeatedly (416)".into(),
                ));
            }
            Ok(ResponseAction::Retry {
                delay: None,
                reset_progress: true,
            })
        }
        401 | 403 | 410 | 408 | 429 | 500..=599 => {
            let rate_limited = is_rate_limited(status, headers);
            *consecutive_failures += 1;
            if matches!(status, 401 | 403 | 410) {
                tracing::warn!(
                    status,
                    rate_limited,
                    offset = *offset,
                    "update: authorization failed or signed redirect expired, re-resolving URL"
                );
            } else {
                tracing::warn!(
                    status,
                    offset = *offset,
                    "update: transient server error, retrying"
                );
            }
            if *consecutive_failures > ctx.policy.max_consecutive_failures {
                let msg = if rate_limited {
                    t!("update.rate_limited").to_string()
                } else {
                    format!("http status: {status}")
                };
                return Err(InstallError::Other(msg));
            }
            Ok(ResponseAction::Retry {
                delay: Some(retry_after_delay(
                    headers,
                    backoff_duration(ctx.policy, *consecutive_failures),
                )),
                reset_progress: false,
            })
        }
        other => Err(InstallError::Other(format!("http status: {other}"))),
    }
}

enum StreamOutcome {
    Eof {
        bytes_this_attempt: u64,
    },
    Interrupted {
        err: std::io::Error,
        bytes_this_attempt: u64,
    },
}

fn stream_body_to_part(
    ctx: &DownloadContext<'_>,
    mut reader: impl Read,
    file: &mut File,
    offset: &mut u64,
    resolved_total: u64,
    on_progress: &mut impl FnMut(u64, u64),
) -> Result<StreamOutcome, InstallError> {
    let mut buf = [0u8; CHUNK_SIZE];
    let mut bytes_this_attempt = 0u64;
    let mut bytes_since_flush = 0u64;
    loop {
        if ctx.cancel.load(Ordering::Relaxed) {
            remove_partial_files(ctx.part_path, ctx.meta_path);
            return Err(InstallError::Cancelled);
        }
        if ctx.pause.load(Ordering::Relaxed) {
            let _ = file.sync_data();
            return Err(InstallError::Paused);
        }
        match reader.read(&mut buf) {
            Ok(0) => {
                return Ok(StreamOutcome::Eof { bytes_this_attempt });
            }
            Ok(n) => {
                let next_offset = offset.saturating_add(n as u64);
                if next_offset > MAX_DOWNLOAD {
                    remove_partial_files(ctx.part_path, ctx.meta_path);
                    return Err(InstallError::Other("download is larger than 512 MB".into()));
                }
                file.write_all(&buf[..n])
                    .map_err(|e| InstallError::Other(e.to_string()))?;
                *offset = next_offset;
                bytes_this_attempt += n as u64;
                bytes_since_flush += n as u64;
                if bytes_since_flush >= FLUSH_INTERVAL_BYTES {
                    file.sync_data()
                        .map_err(|e| InstallError::Other(e.to_string()))?;
                    bytes_since_flush = 0;
                }
                on_progress(*offset, resolved_total);
            }
            Err(err) => {
                let _ = file.sync_data();
                return Ok(StreamOutcome::Interrupted {
                    err,
                    bytes_this_attempt,
                });
            }
        }
    }
}

/// Downloads `asset` into the update directory with HTTP Range resume and SHA-256 verification.
///
/// `on_progress(downloaded, total)` runs as bytes arrive. `total` is the
/// resolved content length when known, otherwise `asset.size`, and `0` when
/// neither is known.
#[allow(dead_code)]
pub fn download_verified(
    asset: &UpdateAsset,
    cancel: &AtomicBool,
    on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, InstallError> {
    let pause = AtomicBool::new(false);
    download_resumable(asset, cancel, &pause, on_progress)
}

pub(super) fn download_resumable(
    asset: &UpdateAsset,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, InstallError> {
    let dir = download_dir()?;
    download_resumable_in(
        &dir,
        asset,
        cancel,
        pause,
        RetryPolicy::default(),
        on_progress,
    )
}

pub(super) fn download_resumable_in(
    dir: &Path,
    asset: &UpdateAsset,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    policy: RetryPolicy,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, InstallError> {
    let expected_sha256 = normalize_sha256(&asset.sha256);
    if expected_sha256.is_empty() {
        return Err(InstallError::Checksum);
    }
    let Some(file_name) = download_file_name(&asset.name) else {
        return Err(InstallError::Other("download name is empty".into()));
    };
    let dir = ensure_private_update_dir(dir)?;
    let final_path = dir.join(file_name);
    let part_path = part_path_for(&final_path);
    let meta_path = meta_path_for(&final_path);
    let ctx = DownloadContext {
        dir: &dir,
        final_path: &final_path,
        part_path: &part_path,
        meta_path: &meta_path,
        file_name,
        expected_sha256: &expected_sha256,
        asset,
        policy,
        cancel,
        pause,
    };

    let _guard = DownloadGuard::acquire(&final_path)?;

    let (mut offset, mut resume_meta) = match prepare_resume_state(
        &final_path,
        &part_path,
        &meta_path,
        file_name,
        asset,
        &expected_sha256,
    )? {
        PreparedState::AlreadyVerified(path) => {
            let len = std::fs::metadata(&path)
                .map(|m| m.len())
                .unwrap_or(asset.size);
            on_progress(len, len);
            return Ok(path);
        }
        PreparedState::Resume { offset, meta } => (offset, Some(*meta)),
        PreparedState::Fresh => (0, None),
    };

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(45)))
        .build()
        .into();

    let mut consecutive_failures = 0usize;
    let mut total_attempts = 0usize;
    let mut emitted_initial_progress = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            remove_partial_files(&part_path, &meta_path);
            return Err(InstallError::Cancelled);
        }
        if pause.load(Ordering::Relaxed) {
            return Err(InstallError::Paused);
        }
        total_attempts += 1;
        if total_attempts > policy.max_total_attempts {
            return Err(InstallError::Other(
                "exceeded maximum update download attempts".into(),
            ));
        }

        let known_total = resume_meta
            .as_ref()
            .map(|m| m.size)
            .filter(|&s| s > 0)
            .unwrap_or(asset.size);
        if known_total > 0 {
            check_disk_space(&dir, known_total.saturating_sub(offset))?;
        }

        // Always start from the original `asset.url` so any expired CDN redirect URL is refreshed.
        let mut req = agent.get(&asset.url).header("User-Agent", USER_AGENT);
        if offset > 0 {
            tracing::info!(offset, url = %asset.url, "update: requesting byte range");
            req = req.header("Range", &format!("bytes={offset}-"));
            if let Some(if_range) = resume_meta.as_ref().and_then(ResumeMeta::if_range_value) {
                req = req.header("If-Range", if_range);
            }
        }

        let mut response = match req.call() {
            Ok(resp) => resp,
            Err(err) => {
                consecutive_failures += 1;
                tracing::warn!(
                    attempt = total_attempts,
                    consecutive_failures,
                    offset,
                    %err,
                    "update: request failed"
                );
                ctx.wait_before_retry(
                    consecutive_failures,
                    backoff_duration(policy, consecutive_failures),
                    err.to_string(),
                )?;
                continue;
            }
        };

        let (mut file, resolved_total) = match handle_http_response(
            &ctx,
            &response,
            &mut offset,
            &mut resume_meta,
            &mut consecutive_failures,
            &mut on_progress,
        )? {
            ResponseAction::Stream { file, total } => (file, total),
            ResponseAction::Finished(path) => return Ok(path),
            ResponseAction::Retry {
                delay,
                reset_progress,
            } => {
                if reset_progress {
                    emitted_initial_progress = false;
                }
                if let Some(delay) = delay {
                    ctx.sleep_with_controls(delay)?;
                }
                continue;
            }
        };

        if !emitted_initial_progress || offset == 0 {
            emitted_initial_progress = true;
            on_progress(offset, resolved_total);
        }

        let outcome = stream_body_to_part(
            &ctx,
            response.body_mut().as_reader(),
            &mut file,
            &mut offset,
            resolved_total,
            &mut on_progress,
        )?;

        match outcome {
            StreamOutcome::Interrupted {
                err,
                bytes_this_attempt,
            } => {
                drop(file);
                if bytes_this_attempt > 0 {
                    consecutive_failures = 0;
                } else {
                    consecutive_failures += 1;
                }
                tracing::warn!(
                    offset,
                    bytes_this_attempt,
                    consecutive_failures,
                    %err,
                    "update: stream interrupted, will resume"
                );
                ctx.wait_before_retry(
                    consecutive_failures,
                    backoff_duration(policy, consecutive_failures.max(1)),
                    err.to_string(),
                )?;
                continue;
            }
            StreamOutcome::Eof { bytes_this_attempt } => {
                if cancel.load(Ordering::Relaxed) {
                    drop(file);
                    remove_partial_files(&part_path, &meta_path);
                    return Err(InstallError::Cancelled);
                }
                if pause.load(Ordering::Relaxed) {
                    let _ = file.sync_data();
                    return Err(InstallError::Paused);
                }
                file.sync_all()
                    .map_err(|e| InstallError::Other(e.to_string()))?;
                drop(file);

                if resolved_total > 0 && offset < resolved_total {
                    if bytes_this_attempt > 0 {
                        consecutive_failures = 0;
                    } else {
                        consecutive_failures += 1;
                    }
                    tracing::warn!(
                        offset,
                        resolved_total,
                        consecutive_failures,
                        "update: stream ended before expected total, retrying resume"
                    );
                    ctx.wait_before_retry(
                        consecutive_failures,
                        backoff_duration(policy, consecutive_failures.max(1)),
                        format!("download ended early at {offset} of {resolved_total} bytes"),
                    )?;
                    continue;
                }
            }
        }

        let got = file_sha256(&part_path)?;
        if !got.eq_ignore_ascii_case(&expected_sha256) {
            tracing::warn!(
                expected = %expected_sha256,
                got = %got,
                "update: checksum verification failed, removing partial files"
            );
            remove_partial_files(&part_path, &meta_path);
            return Err(InstallError::Checksum);
        }

        tracing::info!(
            bytes = offset,
            path = %final_path.display(),
            "update: checksum verified, finalizing download"
        );
        return finalize_part(&part_path, &final_path, &meta_path);
    }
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
