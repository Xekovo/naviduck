use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use naviduck_util::update::hex_encode;
use naviduck_util::update_manifest::Asset as ManifestAsset;
use sha2::{Digest as _, Sha256};

use super::download::*;
use super::http::*;
use super::install::*;
use super::manifest::*;

fn asset(os: &str, arch: &str, kind: &str, name: &str) -> ManifestAsset {
    ManifestAsset {
        os: os.into(),
        arch: arch.into(),
        kind: kind.into(),
        name: name.into(),
        url: format!("https://example.test/{name}"),
        sha256: "abc".into(),
        size: 0,
        id: None,
        updated_at: String::new(),
        digest: String::new(),
    }
}

fn update_asset(url: String, name: String, body: &[u8]) -> UpdateAsset {
    UpdateAsset {
        url,
        sha256: hex_encode(&Sha256::digest(body)),
        name,
        size: body.len() as u64,
        tag: "v1.0.0".into(),
        built_at: String::new(),
        asset_id: Some(1001),
        updated_at: "2026-10-20T00:00:00Z".into(),
    }
}

fn fast_policy() -> RetryPolicy {
    RetryPolicy {
        max_consecutive_failures: 4,
        max_total_attempts: 16,
        base_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(20),
    }
}

struct TempUpdateDir(PathBuf);

impl TempUpdateDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "naviduck-update-test-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempUpdateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct RecordedRequest {
    path: String,
    range: Option<String>,
    if_range: Option<String>,
}

fn read_http_request(sock: &mut std::net::TcpStream) -> RecordedRequest {
    let mut raw = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        match sock.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.lines();
    let path = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
    let mut range = None;
    let mut if_range = None;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("range") {
                range = Some(val.trim().to_string());
            } else if name.eq_ignore_ascii_case("if-range") {
                if_range = Some(val.trim().to_string());
            }
        }
    }
    RecordedRequest {
        path,
        range,
        if_range,
    }
}

fn spawn_mock_server(
    handler: impl Fn(RecordedRequest, &mut std::net::TcpStream, usize) + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<RecordedRequest>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let requests_bg = Arc::clone(&requests);
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        let mut seq = 0usize;
        while let Ok((mut sock, _)) = listener.accept() {
            let req = read_http_request(&mut sock);
            requests_bg.lock().unwrap().push(RecordedRequest {
                path: req.path.clone(),
                range: req.range.clone(),
                if_range: req.if_range.clone(),
            });
            let idx = seq;
            seq += 1;
            handler(req, &mut sock, idx);
        }
    });
    (format!("http://{addr}"), requests)
}

#[test]
fn picks_the_preferred_kind_for_the_machine() {
    let assets = vec![
        asset("linux", "x86_64", "deb", "a.deb"),
        asset("linux", "x86_64", "appimage", "a.AppImage.tar.gz"),
        asset("linux", "aarch64", "appimage", "b.AppImage.tar.gz"),
    ];
    assert_eq!(
        pick_asset_for(&assets, "linux", "x86_64").unwrap().name,
        "a.AppImage.tar.gz"
    );
    assert!(pick_asset_for(&assets, "macos", "aarch64").is_none());
    assert_eq!(
        pick_asset_for(&assets, "linux", "x86_64").unwrap().url,
        "https://example.test/a.AppImage.tar.gz"
    );
}

#[test]
fn pick_asset_for_accepts_sha256_digest_prefix() {
    let mut a = asset("macos", "aarch64", "dmg", "Naviduck-aarch64.dmg");
    a.sha256.clear();
    a.digest = "sha256:AABBCCDD".into();
    let picked = pick_asset_for(&[a], "macos", "aarch64").unwrap();
    assert_eq!(picked.sha256, "aabbccdd");
}

#[test]
fn rate_limit_detection_matches_429_and_exhausted_403() {
    let mut headers = ureq::http::HeaderMap::new();
    assert!(is_rate_limited(429, &headers));
    assert!(!is_rate_limited(403, &headers));
    headers.insert("x-ratelimit-remaining", "0".parse().unwrap());
    assert!(is_rate_limited(403, &headers));
}

#[test]
fn release_files_come_from_the_repo_releases() {
    assert_eq!(
        manifest_url(),
        "https://github.com/ekovovo/naviduck/releases/download/nightly/latest.json"
    );
    assert_eq!(
        manifest_url_stable(),
        "https://github.com/ekovovo/naviduck/releases/latest/download/latest.json"
    );
}

#[test]
fn one_list_serves_both_channels() {
    const BUILT: &str = "2026-10-16T00:00:00Z";
    assert!(matches!(
        pick_release(&[], false, BUILT),
        Listed::Unpublished
    ));
    let list: Vec<UpdateRelease> = serde_json::from_str(
            r#"[
                {"tag":"v8.0.0","version":"8.0.0","draft":true,"published_at":null,"body":null},
                {"tag":"nightly","version":"nightly","prerelease":true,"published_at":"2099-01-02T00:00:00Z","built_at":"2099-01-02T00:00:00Z","body":"nightly notes"},
                {"tag":"v9.0.0","version":"9.0.0","published_at":"2099-01-01T00:00:00Z","body":"nine"},
                {"tag":"v9.1.0-rc.1","version":"9.1.0-rc.1","prerelease":true,"published_at":"2098-01-01T00:00:00Z","body":"rc"},
                {"tag":"v0.0.0","version":"0.0.0","published_at":"2020-01-01T00:00:00Z","body":"old"}
            ]"#,
        )
        .unwrap();
    assert!(list[0].body.is_empty());
    assert!(list[0].published_at.is_empty());
    assert!(list[0].built_at.is_empty());
    assert!(matches!(
        pick_release(&list[..1], false, BUILT),
        Listed::Unpublished
    ));
    match pick_release(&list, false, BUILT) {
        Listed::Chosen(release) => assert_eq!(release.tag, "v9.0.0"),
        other => panic!("stable channel should offer v9.0.0, got {other:?}"),
    }
    match pick_release(&list, true, BUILT) {
        Listed::Chosen(release) => assert_eq!(release.tag, "nightly"),
        other => panic!("pre-release channel should offer nightly, got {other:?}"),
    }
    let same_nightly: Vec<UpdateRelease> = serde_json::from_str(&format!(
            r#"[{{"tag":"nightly","version":"nightly","prerelease":true,"published_at":"2099-01-02T00:00:00Z","built_at":"{BUILT}"}}]"#
        ))
        .unwrap();
    assert!(
        matches!(pick_release(&same_nightly, true, BUILT), Listed::Current),
        "the nightly that built this binary is not a new version"
    );
    let older: Vec<UpdateRelease> =
        serde_json::from_str(r#"[{"tag":"v0.0.0","version":"0.0.0"}]"#).unwrap();
    assert!(matches!(
        pick_release(&older, false, BUILT),
        Listed::Current
    ));
    let rc: Vec<UpdateRelease> = serde_json::from_str(
            r#"[{"tag":"v9.1.0-rc.1","version":"9.1.0-rc.1","prerelease":true,"published_at":"2099-01-01T00:00:00Z"}]"#,
        )
        .unwrap();
    assert!(matches!(
        pick_release(&rc, false, BUILT),
        Listed::Unpublished
    ));
    match pick_release(&rc, true, BUILT) {
        Listed::Chosen(release) => assert_eq!(release.tag, "v9.1.0-rc.1"),
        other => panic!("pre-release channel should offer the rc, got {other:?}"),
    }
    assert!(matches!(
        missing_latest(Some(404), "http status: 404"),
        Ok(Availability::Unpublished)
    ));
    assert!(missing_latest(None, "connection failed").is_err());
}

#[test]
fn an_old_latest_json_is_one_release() {
    let manifest: Manifest = serde_json::from_str(
            r#"{"version":"9.0.0","tag":"v9.0.0","notes":"https://github.com/ekovovo/naviduck/releases/tag/v9.0.0","assets":[]}"#,
        )
        .unwrap();
    let releases = listed_releases(manifest);
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].tag, "v9.0.0");
    assert!(matches!(
        pick_release(&releases, false, "1970-01-01T00:00:00Z"),
        Listed::Chosen(_)
    ));
}

#[test]
fn a_running_app_bundle_is_the_nearest_app_ancestor() {
    let path = Path::new("/Applications/Naviduck.app/Contents/MacOS/naviduck");
    assert_eq!(
        bundle_from_exe(path).unwrap(),
        PathBuf::from("/Applications/Naviduck.app")
    );
    assert!(bundle_from_exe(Path::new("/usr/local/bin/naviduck")).is_none());
}

#[test]
fn a_failed_check_is_not_recorded() {
    assert_eq!(checked_at(&Ok(Availability::Current), 10), Some(10));
    assert_eq!(checked_at(&Err("offline".into()), 10), None);
}

#[test]
fn nightly_label_names_the_channel_and_the_build_time() {
    let label = version_label("0.0.1", "nightly", "2026-10-17T18:05:00Z");
    assert_eq!(label, "nightly (2026-10-17 18:05 UTC)");
    assert!(!label.contains("0.0.1"));
    assert_eq!(
        version_label("0.2.0", "stable", "2026-10-17T18:05:00Z"),
        "0.2.0"
    );
}

#[test]
fn progress_repaints_when_the_percent_changes() {
    assert!(progress_changed(None, 0, 100));
    assert!(!progress_changed(Some((0, 100)), 0, 100));
    assert!(!progress_changed(Some((1, 1000)), 9, 1000));
    assert!(progress_changed(Some((9, 1000)), 10, 1000));
    assert!(progress_changed(Some((0, 0)), 1, 0));
    assert!(!progress_changed(Some((1, 0)), 1, 0));
}

#[test]
fn download_name_stays_inside_the_update_directory() {
    assert_eq!(download_file_name("../../etc/passwd"), Some("passwd"));
    assert_eq!(download_file_name("naviduck.dmg"), Some("naviduck.dmg"));
    assert_eq!(download_file_name(".."), None);
    assert_eq!(download_file_name(""), None);
    assert_eq!(download_file_name("C:payload.msi"), None);
    assert_eq!(download_file_name("nul\t.msi"), None);
}

fn serve(body: &'static [u8]) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let _ = read_http_request(&mut sock);
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = sock.write_all(header.as_bytes());
        let _ = sock.write_all(body);
    });
    format!("http://{addr}/pkg.dmg")
}

#[test]
fn cancelling_a_download_removes_the_partial_file() {
    let body: &'static [u8] = b"naviduck-update-cancel";
    let url = serve(body);
    let name = format!("naviduck-cancel-{}.dmg", std::process::id());
    let asset = update_asset(url, name.clone(), body);
    let cancel = AtomicBool::new(false);
    let err = download_verified(&asset, &cancel, |done, _| {
        if done == 0 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(err, Err(InstallError::Cancelled));
    let path = std::env::temp_dir().join("naviduck-update").join(&name);
    assert!(!path.exists(), "{}", path.display());
    assert!(!part_path_for(&path).exists());
    assert!(!meta_path_for(&path).exists());
}

#[test]
fn download_verified_checks_the_checksum_and_the_file_name() {
    let empty = UpdateAsset {
        url: "http://127.0.0.1/missing".into(),
        sha256: "  ".into(),
        name: "naviduck.dmg".into(),
        size: 0,
        tag: "v1.0.0".into(),
        built_at: String::new(),
        asset_id: None,
        updated_at: String::new(),
    };
    assert_eq!(
        download_verified(&empty, &AtomicBool::new(false), |_, _| {}),
        Err(InstallError::Checksum)
    );

    let body: &'static [u8] = b"naviduck-update";
    let good = hex_encode(&Sha256::digest(body));
    let url = serve(body);
    let wrong = UpdateAsset {
        url: url.clone(),
        sha256: "deadbeef".into(),
        name: format!("../../naviduck-bad-{}.dmg", std::process::id()),
        size: 0,
        tag: "v1.0.0".into(),
        built_at: String::new(),
        asset_id: None,
        updated_at: String::new(),
    };
    assert_eq!(
        download_verified(&wrong, &AtomicBool::new(false), |_, _| {}),
        Err(InstallError::Checksum)
    );
    let bad_name = download_file_name(&wrong.name).unwrap();
    let bad_final = std::env::temp_dir().join("naviduck-update").join(bad_name);
    assert!(!bad_final.exists());
    assert!(!part_path_for(&bad_final).exists());
    assert!(!meta_path_for(&bad_final).exists());

    let url = serve(body);
    let name = format!("../../naviduck-ok-{}.dmg", std::process::id());
    let right = UpdateAsset {
        url,
        sha256: good,
        name: name.clone(),
        size: 0,
        tag: "v1.0.0".into(),
        built_at: String::new(),
        asset_id: None,
        updated_at: String::new(),
    };
    let mut ticks = Vec::new();
    let path = download_verified(&right, &AtomicBool::new(false), |done, total| {
        ticks.push((done, total));
    })
    .unwrap();
    assert!(
        ticks.windows(2).all(|pair| pair[0].0 <= pair[1].0),
        "{ticks:?}"
    );
    assert_eq!(ticks.first().copied(), Some((0, body.len() as u64)));
    assert_eq!(
        ticks.last().copied(),
        Some((body.len() as u64, body.len() as u64))
    );
    let file_name = download_file_name(&name).unwrap();
    assert_eq!(
        path,
        std::env::temp_dir().join("naviduck-update").join(file_name)
    );
    assert!(!path.components().any(|c| c.as_os_str() == ".."));
    assert_eq!(std::fs::read(&path).unwrap(), body);
    cleanup_download(&path);
}

#[test]
fn pause_and_resume_across_302_redirect_preserves_range_and_if_range() {
    let dir = TempUpdateDir::new("redirect-resume");
    let body: Arc<Vec<u8>> = Arc::new((0..4096u32).map(|i| (i % 251) as u8).collect());
    let split = 1500usize;
    let body_srv = Arc::clone(&body);
    let (base, requests) = spawn_mock_server(move |req, sock, _| {
        if req.path == "/release/download/pkg.dmg" {
            let loc = if req.range.is_some() {
                "/cdn/signed-v2"
            } else {
                "/cdn/signed-v1"
            };
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(resp.as_bytes());
        } else if req.path == "/cdn/signed-v1" {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"etag-1\"\r\nLast-Modified: Wed, 21 Oct 2026 07:28:00 GMT\r\nConnection: close\r\n\r\n",
                body_srv.len()
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&body_srv[..split]);
            let _ = sock.flush();
            // Simulate pause/abort after sending the first slice.
            std::thread::sleep(Duration::from_millis(40));
        } else if req.path == "/cdn/signed-v2" {
            let start = req
                .range
                .as_deref()
                .and_then(|r| r.strip_prefix("bytes="))
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nETag: \"etag-1\"\r\nConnection: close\r\n\r\n",
                start,
                body_srv.len() - 1,
                body_srv.len(),
                body_srv.len() - start
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&body_srv[start..]);
        }
    });

    let orig_url = format!("{base}/release/download/pkg.dmg");
    let asset = update_asset(orig_url.clone(), "pkg.dmg".into(), &body);

    // 1. Pause mid-download after receiving the first chunk.
    let cancel = AtomicBool::new(false);
    let pause = AtomicBool::new(false);
    let err = download_resumable_in(
        dir.path(),
        &asset,
        &cancel,
        &pause,
        fast_policy(),
        |done, _| {
            if done >= split as u64 {
                pause.store(true, Ordering::Relaxed);
            }
        },
    )
    .unwrap_err();
    assert_eq!(err, InstallError::Paused);

    let final_path = dir.path().join("pkg.dmg");
    let part_path = part_path_for(&final_path);
    let meta_path = meta_path_for(&final_path);
    assert_eq!(std::fs::read(&part_path).unwrap(), &body[..split]);
    let saved_meta: ResumeMeta =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    // Original URL is stored, never the redirected CDN path.
    assert_eq!(saved_meta.url, orig_url);
    assert_eq!(saved_meta.etag.as_deref(), Some("\"etag-1\""));
    assert_eq!(
        inspect_resume_state_in(dir.path(), &asset),
        ResumeState::Partial {
            downloaded: split as u64,
            total: body.len() as u64,
        }
    );

    // 2. Resume download; verifies 302 redirect keeps Range and If-Range headers.
    let mut resume_ticks = Vec::new();
    let resumed_path = download_resumable_in(
        dir.path(),
        &asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |done, total| resume_ticks.push((done, total)),
    )
    .unwrap();
    assert_eq!(resumed_path, final_path);
    assert_eq!(std::fs::read(&final_path).unwrap(), *body);
    assert!(!part_path.exists());
    assert!(!meta_path.exists());
    assert_eq!(
        resume_ticks.first().copied(),
        Some((split as u64, body.len() as u64))
    );
    assert_eq!(
        resume_ticks.last().copied(),
        Some((body.len() as u64, body.len() as u64))
    );

    let recorded = requests.lock().unwrap();
    let cdn2 = recorded
        .iter()
        .find(|r| r.path == "/cdn/signed-v2")
        .expect("redirected request to /cdn/signed-v2");
    assert_eq!(cdn2.range.as_deref(), Some("bytes=1500-"));
    assert_eq!(cdn2.if_range.as_deref(), Some("\"etag-1\""));
}

#[test]
fn expired_signed_redirect_403_re_resolves_and_resumes() {
    let dir = TempUpdateDir::new("expired-403");
    let body: Arc<Vec<u8>> = Arc::new(b"0123456789abcdefghij".to_vec());
    let body_srv = Arc::clone(&body);
    let redirect_count = Arc::new(AtomicUsize::new(0));
    let redirect_count_srv = Arc::clone(&redirect_count);

    let (base, _) = spawn_mock_server(move |req, sock, _| match req.path.as_str() {
        "/download" => {
            let n = redirect_count_srv.fetch_add(1, Ordering::Relaxed);
            let loc = if n == 0 { "/cdn-expired" } else { "/cdn-fresh" };
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(resp.as_bytes());
        }
        "/cdn-expired" => {
            let _ = sock.write_all(
                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
        "/cdn-fresh" => {
            let start = req
                .range
                .as_deref()
                .and_then(|r| r.strip_prefix("bytes="))
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                start,
                body_srv.len() - 1,
                body_srv.len(),
                body_srv.len() - start
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&body_srv[start..]);
        }
        _ => {}
    });

    let orig_url = format!("{base}/download");
    let asset = update_asset(orig_url.clone(), "pkg.dmg".into(), &body);
    let final_path = dir.path().join("pkg.dmg");
    std::fs::write(part_path_for(&final_path), &body[..8]).unwrap();
    let meta = ResumeMeta {
        version: 1,
        tag: asset.tag.clone(),
        built_at: asset.built_at.clone(),
        asset_id: asset.asset_id,
        name: asset.name.clone(),
        url: orig_url,
        size: asset.size,
        sha256: asset.sha256.clone(),
        updated_at: asset.updated_at.clone(),
        etag: Some("\"old\"".into()),
        last_modified: None,
    };
    std::fs::write(
        meta_path_for(&final_path),
        serde_json::to_vec(&meta).unwrap(),
    )
    .unwrap();

    let path = download_resumable_in(
        dir.path(),
        &asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), *body);
    assert_eq!(redirect_count.load(Ordering::Relaxed), 2);
}

#[test]
fn mid_stream_disconnect_retries_and_resumes() {
    let dir = TempUpdateDir::new("disconnect");
    let body: Arc<Vec<u8>> = Arc::new(b"abcdefghijklmnopqrstuvwxyz0123456789".to_vec());
    let body_srv = Arc::clone(&body);
    let (base, requests) = spawn_mock_server(move |req, sock, seq| {
        if seq == 0 {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                body_srv.len()
            );
            let _ = sock.write_all(hdr.as_bytes());
            // Send only 10 bytes and drop socket early.
            let _ = sock.write_all(&body_srv[..10]);
        } else {
            let start = req
                .range
                .as_deref()
                .and_then(|r| r.strip_prefix("bytes="))
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                start,
                body_srv.len() - 1,
                body_srv.len(),
                body_srv.len() - start
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&body_srv[start..]);
        }
    });

    let asset = update_asset(format!("{base}/pkg.dmg"), "pkg.dmg".into(), &body);
    let path = download_resumable_in(
        dir.path(),
        &asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), *body);
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].range.as_deref(), Some("bytes=10-"));
}

#[test]
fn server_200_downgrade_truncates_and_downloads_from_zero() {
    let dir = TempUpdateDir::new("downgrade-200");
    let body: Arc<Vec<u8>> = Arc::new(b"brand-new-full-payload".to_vec());
    let body_srv = Arc::clone(&body);
    let (base, requests) = spawn_mock_server(move |_req, sock, _| {
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v2\"\r\nConnection: close\r\n\r\n",
            body_srv.len()
        );
        let _ = sock.write_all(hdr.as_bytes());
        let _ = sock.write_all(&body_srv);
    });

    let url = format!("{base}/pkg.dmg");
    let asset = update_asset(url.clone(), "pkg.dmg".into(), &body);
    let final_path = dir.path().join("pkg.dmg");
    // Seed a partial file whose size < total, matching metadata, but server ignores Range and sends 200 OK.
    std::fs::write(part_path_for(&final_path), b"stale-prefix").unwrap();
    let meta = ResumeMeta {
        version: 1,
        tag: asset.tag.clone(),
        built_at: asset.built_at.clone(),
        asset_id: asset.asset_id,
        name: asset.name.clone(),
        url,
        size: asset.size,
        sha256: asset.sha256.clone(),
        updated_at: asset.updated_at.clone(),
        etag: Some("\"v1\"".into()),
        last_modified: None,
    };
    std::fs::write(
        meta_path_for(&final_path),
        serde_json::to_vec(&meta).unwrap(),
    )
    .unwrap();

    let path = download_resumable_in(
        dir.path(),
        &asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), *body);
    assert_eq!(
        requests.lock().unwrap()[0].range.as_deref(),
        Some("bytes=12-")
    );
}

#[test]
fn handles_416_for_both_valid_complete_part_and_corrupt_part() {
    // Case A: valid complete .part when asset.size was omitted (0) -> 416 triggers SHA-256 verification and succeeds.
    let dir_ok = TempUpdateDir::new("416-ok");
    let body: Arc<Vec<u8>> = Arc::new(b"complete-via-416".to_vec());
    let len = body.len();
    let (base_ok, _) = spawn_mock_server(move |_req, sock, _| {
        let resp = format!(
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = sock.write_all(resp.as_bytes());
    });
    let mut asset_ok = update_asset(format!("{base_ok}/pkg.dmg"), "pkg.dmg".into(), &body);
    asset_ok.size = 0;
    let final_ok = dir_ok.path().join("pkg.dmg");
    std::fs::write(part_path_for(&final_ok), &*body).unwrap();
    let meta_ok = ResumeMeta {
        version: 1,
        tag: asset_ok.tag.clone(),
        built_at: asset_ok.built_at.clone(),
        asset_id: asset_ok.asset_id,
        name: asset_ok.name.clone(),
        url: asset_ok.url.clone(),
        size: 0,
        sha256: asset_ok.sha256.clone(),
        updated_at: asset_ok.updated_at.clone(),
        etag: None,
        last_modified: None,
    };
    std::fs::write(
        meta_path_for(&final_ok),
        serde_json::to_vec(&meta_ok).unwrap(),
    )
    .unwrap();
    let verified = download_resumable_in(
        dir_ok.path(),
        &asset_ok,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&verified).unwrap(), *body);

    // Case B: corrupt .part gets 416, discards partial and re-downloads full file.
    let dir_bad = TempUpdateDir::new("416-bad");
    let body_bad = Arc::clone(&body);
    let (base_bad, reqs_bad) = spawn_mock_server(move |req, sock, _| {
        if req.range.is_some() {
            let resp = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(resp.as_bytes());
        } else {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body_bad.len()
            );
            let _ = sock.write_all(hdr.as_bytes());
            let _ = sock.write_all(&body_bad);
        }
    });
    let mut asset_bad = update_asset(format!("{base_bad}/pkg.dmg"), "pkg.dmg".into(), &body);
    asset_bad.size = 0;
    let final_bad = dir_bad.path().join("pkg.dmg");
    std::fs::write(part_path_for(&final_bad), b"CORRUPT-BYTES-16").unwrap();
    let meta_bad = ResumeMeta {
        version: 1,
        tag: asset_bad.tag.clone(),
        built_at: asset_bad.built_at.clone(),
        asset_id: asset_bad.asset_id,
        name: asset_bad.name.clone(),
        url: asset_bad.url.clone(),
        size: 0,
        sha256: asset_bad.sha256.clone(),
        updated_at: asset_bad.updated_at.clone(),
        etag: None,
        last_modified: None,
    };
    std::fs::write(
        meta_path_for(&final_bad),
        serde_json::to_vec(&meta_bad).unwrap(),
    )
    .unwrap();
    let recovered = download_resumable_in(
        dir_bad.path(),
        &asset_bad,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&recovered).unwrap(), *body);
    assert_eq!(reqs_bad.lock().unwrap().len(), 2);
}

#[test]
fn mismatched_tag_asset_id_or_corrupt_meta_discards_old_part() {
    let dir = TempUpdateDir::new("mismatch");
    let body: Arc<Vec<u8>> = Arc::new(b"new-release-payload".to_vec());
    let body_srv = Arc::clone(&body);
    let (base, requests) = spawn_mock_server(move |_req, sock, _| {
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body_srv.len()
        );
        let _ = sock.write_all(hdr.as_bytes());
        let _ = sock.write_all(&body_srv);
    });

    let mut new_asset = update_asset(format!("{base}/pkg.dmg"), "pkg.dmg".into(), &body);
    new_asset.tag = "v2.0.0".into();
    new_asset.asset_id = Some(2002);

    let final_path = dir.path().join("pkg.dmg");
    std::fs::write(part_path_for(&final_path), b"old-partial-data").unwrap();
    let old_meta = ResumeMeta {
        version: 1,
        tag: "v1.0.0".into(),
        built_at: String::new(),
        asset_id: Some(1001),
        name: "pkg.dmg".into(),
        url: new_asset.url.clone(),
        size: body.len() as u64,
        sha256: new_asset.sha256.clone(),
        updated_at: String::new(),
        etag: None,
        last_modified: None,
    };
    std::fs::write(
        meta_path_for(&final_path),
        serde_json::to_vec(&old_meta).unwrap(),
    )
    .unwrap();
    assert_eq!(
        inspect_resume_state_in(dir.path(), &new_asset),
        ResumeState::Fresh
    );

    let path = download_resumable_in(
        dir.path(),
        &new_asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), *body);
    assert!(requests.lock().unwrap()[0].range.is_none());

    // Also test corrupt metadata JSON.
    let _ = std::fs::remove_file(&final_path);
    std::fs::write(part_path_for(&final_path), b"orphan").unwrap();
    std::fs::write(meta_path_for(&final_path), b"{not-valid-json").unwrap();
    assert_eq!(
        inspect_resume_state_in(dir.path(), &new_asset),
        ResumeState::Fresh
    );
    let path = download_resumable_in(
        dir.path(),
        &new_asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), *body);
    assert!(requests.lock().unwrap()[1].range.is_none());
}

#[test]
fn already_verified_installer_skips_download() {
    let dir = TempUpdateDir::new("already-verified");
    let body = b"already-on-disk";
    let asset = update_asset("http://127.0.0.1:9/unused".into(), "pkg.dmg".into(), body);
    let final_path = dir.path().join("pkg.dmg");
    std::fs::write(&final_path, body).unwrap();

    assert_eq!(
        inspect_resume_state_in(dir.path(), &asset),
        ResumeState::ReadyToInstall {
            total: body.len() as u64,
        }
    );

    let mut ticks = Vec::new();
    let path = download_resumable_in(
        dir.path(),
        &asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |done, total| ticks.push((done, total)),
    )
    .unwrap();
    assert_eq!(path, final_path);
    assert_eq!(ticks, vec![(body.len() as u64, body.len() as u64)]);
}

#[test]
fn concurrent_download_for_same_file_is_rejected() {
    let dir = TempUpdateDir::new("lock");
    let body = b"locked-payload";
    let asset = update_asset("http://127.0.0.1:9/unused".into(), "pkg.dmg".into(), body);
    let lock_path = dir.path().join("pkg.dmg.lock");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    lock_file.try_lock().unwrap();

    let err = download_resumable_in(
        dir.path(),
        &asset,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        fast_policy(),
        |_, _| {},
    )
    .unwrap_err();
    assert!(matches!(err, InstallError::Other(_)), "{err:?}");
}

#[test]
fn relaunch_waits_until_this_process_exits() {
    let cmd = relaunch_command(42, Path::new("/Applications/Naviduck.app"));
    let script = cmd
        .get_args()
        .nth(1)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(script.contains("kill -0"));
    assert!(script.contains("exec open"));
    assert!(!script.contains("-n"));
    let env: Vec<_> = cmd.get_envs().collect();
    assert!(env.iter().any(|(k, v)| *k == "PID" && v.unwrap() == "42"));
    assert!(
        env.iter()
            .any(|(k, v)| { *k == "APP" && v.unwrap() == "/Applications/Naviduck.app" })
    );
}

#[test]
fn a_failed_swap_restores_the_previous_app() {
    let dir = std::env::temp_dir().join(format!("naviduck-swap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("Naviduck.app");
    let staged = dir.join("Naviduck.app.new");
    let aside = dir.join("aside.app");
    std::fs::create_dir(&app).unwrap();
    std::fs::write(app.join("marker"), b"old").unwrap();
    let err = swap_app(&app, &staged, &aside).unwrap_err();
    assert!(err.contains("could not copy"), "{err}");
    assert_eq!(std::fs::read(app.join("marker")).unwrap(), b"old");
    assert!(!aside.exists());

    std::fs::create_dir_all(&aside).unwrap();
    std::fs::write(aside.join("marker"), b"old").unwrap();
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("marker"), b"partial").unwrap();
    restore_previous_app(&app, &aside).unwrap();
    assert_eq!(std::fs::read(app.join("marker")).unwrap(), b"old");
    let _ = std::fs::remove_dir_all(&dir);
}
