use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use naviduck_util::update::hex_encode;
use sha2::{Digest as _, Sha256};

#[cfg(unix)]
use super::cache::regular_file_len;
use super::cache::{Cache, saved_bytes};
use super::download::download_verified_in;
use super::manifest::{InstallError, MAX_DOWNLOAD, UpdateAsset};

pub(super) struct Fixture(pub(super) PathBuf);

impl Fixture {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "naviduck-resume-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        )))
    }

    pub(super) fn seed(&self, asset: &UpdateAsset, bytes: &[u8]) -> PathBuf {
        let cache = Cache::open(&self.0, asset).unwrap();
        std::fs::write(cache.partial(), bytes).unwrap();
        cache.partial().to_path_buf()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    pub(super) bytes: Vec<u8>,
}

impl Response {
    fn full(body: &[u8]) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Length".into(), body.len().to_string())],
            bytes: body.to_vec(),
        }
    }

    pub(super) fn range(body: &[u8], start: usize) -> Self {
        Self {
            status: 206,
            headers: vec![
                ("Content-Length".into(), (body.len() - start).to_string()),
                (
                    "Content-Range".into(),
                    format!("bytes {start}-{}/{}", body.len() - 1, body.len()),
                ),
            ],
            bytes: body[start..].to_vec(),
        }
    }

    fn rejected() -> Self {
        Self {
            status: 416,
            headers: vec![("Content-Length".into(), "0".into())],
            bytes: vec![],
        }
    }
}

pub(super) struct Server {
    pub(super) url: String,
    task: std::thread::JoinHandle<Vec<String>>,
}

impl Server {
    pub(super) fn new(responses: Vec<Response>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/pkg.dmg", listener.local_addr().unwrap());
        let task = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for response in responses {
                let deadline = Instant::now() + Duration::from_secs(15);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => {
                            socket.set_nonblocking(false).unwrap();
                            break socket;
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "no update request arrived");
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) => panic!("{err}"),
                    }
                };
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                    assert!(request.len() < 16 * 1024);
                }
                requests.push(String::from_utf8(request).unwrap().to_ascii_lowercase());
                let mut header =
                    format!("HTTP/1.1 {} Test\r\nConnection: close\r\n", response.status);
                for (name, value) in response.headers {
                    header.push_str(&format!("{name}: {value}\r\n"));
                }
                header.push_str("\r\n");
                // A paused/killed client is allowed to close the socket early.
                let _ = socket.write_all(header.as_bytes());
                let _ = socket.write_all(&response.bytes);
            }
            requests
        });
        Self { url, task }
    }

    pub(super) fn finish(self) -> Vec<String> {
        self.task.join().unwrap()
    }
}

pub(super) fn asset(body: &[u8], url: &str) -> UpdateAsset {
    UpdateAsset {
        name: "naviduck.dmg".into(),
        sha256: hex_encode(&Sha256::digest(body)),
        size: body.len() as u64,
        url: url.into(),
    }
}

fn download(
    root: &Path,
    asset: &UpdateAsset,
) -> Result<super::cache::VerifiedDownload, InstallError> {
    download_verified_in(root, asset, &AtomicBool::new(false), |_, _| {})
}

#[test]
fn pause_then_rebuild_resumes_from_disk_and_reuses_the_verified_package() {
    let fixture = Fixture::new();
    let body = vec![b'p'; 256 * 1024];
    let server = Server::new(vec![Response::full(&body)]);
    let mut package = asset(&body, &server.url);
    let cancel = AtomicBool::new(false);
    let err = download_verified_in(&fixture.0, &package, &cancel, |done, _| {
        if done > 0 {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .unwrap_err();
    assert_eq!(err, InstallError::Cancelled);
    assert!(!server.finish()[0].contains("\r\nrange:"));
    let offset = saved_bytes(&fixture.0, &package).unwrap() as usize;
    assert!(offset > 0 && offset < body.len());
    let server = Server::new(vec![Response::range(&body, offset)]);
    package.url = server.url.clone();
    let mut ticks = Vec::new();
    let ready = download_verified_in(
        &fixture.0,
        &package,
        &AtomicBool::new(false),
        |done, total| ticks.push((done, total)),
    )
    .unwrap();
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    assert_eq!(ticks[0], (offset as u64, body.len() as u64));
    let other = asset(b"other release", "http://127.0.0.1:1/offline");
    let other_part = fixture.seed(&other, b"other");
    super::install::cleanup_download(ready.path());
    assert_eq!(std::fs::read(other_part).unwrap(), b"other");
    std::fs::write(ready.path(), &body).unwrap();
    let requests = server.finish();
    assert!(
        requests[0].contains(&format!("range: bytes={offset}-\r\n")),
        "{requests:?}"
    );
    assert!(requests[0].contains("accept-encoding: identity\r\n"));
    assert!(
        Cache::open(&fixture.0, &package).is_err(),
        "the installer still owns the lock"
    );
    drop(ready);
    package.url = "http://127.0.0.1:1/offline".into();
    let cached = download(&fixture.0, &package).unwrap();
    assert_eq!(std::fs::read(cached.path()).unwrap(), body);
}

#[test]
fn pausing_during_a_failed_request_is_not_reported_as_a_transport_error() {
    let fixture = Fixture::new();
    let body = b"a package whose request will be interrupted";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let package = asset(
        body,
        &format!("http://{}/pkg.dmg", listener.local_addr().unwrap()),
    );
    let part = fixture.seed(&package, &body[..10]);
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let task = scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(15);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => {
                        socket.set_nonblocking(false).unwrap();
                        break socket;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "no update request arrived");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) => panic!("{err}"),
                }
            };
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
                assert!(request.len() < 16 * 1024);
            }
            cancel.store(true, Ordering::Relaxed);
            socket
                .write_all(b"HTTP/1.1 invalid response\r\n\r\n")
                .unwrap();
        });
        let result = download_verified_in(&fixture.0, &package, &cancel, |_, _| {});
        task.join().unwrap();
        assert_eq!(result.unwrap_err(), InstallError::Cancelled);
    });
    assert_eq!(std::fs::read(part).unwrap(), &body[..10]);
}

#[test]
fn truncated_response_preserves_bytes_for_a_new_downloader() {
    let fixture = Fixture::new();
    let body = vec![b'n'; 128 * 1024];
    let mut truncated = Response::full(&body);
    truncated.bytes.truncate(32 * 1024);
    let server = Server::new(vec![truncated]);
    let mut package = asset(&body, &server.url);
    assert!(matches!(
        download(&fixture.0, &package),
        Err(InstallError::Other(_))
    ));
    server.finish();
    let offset = saved_bytes(&fixture.0, &package).unwrap() as usize;
    assert!(offset > 0 && offset < body.len());
    let server = Server::new(vec![Response::range(&body, offset)]);
    package.url = server.url.clone();
    let ready = download(&fixture.0, &package).unwrap();
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    assert!(server.finish()[0].contains(&format!("range: bytes={offset}-")));
}

#[test]
fn ignored_range_replaces_instead_of_appending() {
    let fixture = Fixture::new();
    let body = b"the complete new installation package";
    let server = Server::new(vec![Response::full(body)]);
    let package = asset(body, &server.url);
    fixture.seed(&package, &body[..10]);
    let ready = download(&fixture.0, &package).unwrap();
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    assert!(server.finish()[0].contains("range: bytes=10-"));
}

#[test]
fn redirects_keep_the_range_headers_and_an_unknown_total_comes_from_content_range() {
    let fixture = Fixture::new();
    let body = b"package served through a temporary GitHub asset URL";
    let asset_server = Server::new(vec![Response::range(body, 10)]);
    let release_server = Server::new(vec![Response {
        status: 302,
        headers: vec![
            ("Location".into(), asset_server.url.clone()),
            ("Content-Length".into(), "0".into()),
        ],
        bytes: vec![],
    }]);
    let mut package = asset(body, &release_server.url);
    package.size = 0;
    package.sha256.make_ascii_uppercase();
    fixture.seed(&package, &body[..10]);
    let mut ticks = Vec::new();
    let ready = download_verified_in(
        &fixture.0,
        &package,
        &AtomicBool::new(false),
        |done, total| {
            ticks.push((done, total));
        },
    )
    .unwrap();
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    assert_eq!(ticks.last(), Some(&(body.len() as u64, body.len() as u64)));
    for request in [
        release_server.finish().remove(0),
        asset_server.finish().remove(0),
    ] {
        assert!(request.contains("range: bytes=10-"));
        assert!(request.contains("accept-encoding: identity"));
    }
}

#[test]
fn missing_checksums_and_oversized_responses_never_create_an_installer() {
    let fixture = Fixture::new();
    let mut package = asset(b"package", "http://127.0.0.1:1/offline");
    for hash in ["", "   ", "deadbeef", &"g".repeat(64)] {
        package.sha256 = hash.into();
        assert_eq!(
            download(&fixture.0, &package).unwrap_err(),
            InstallError::Checksum
        );
    }
    for status in [200, 206] {
        let mut response = Response::full(b"oversized");
        response.status = status;
        response.headers[0].1 = (MAX_DOWNLOAD + 1).to_string();
        if status == 206 {
            response.headers.push((
                "Content-Range".into(),
                format!("bytes 0-{MAX_DOWNLOAD}/{}", MAX_DOWNLOAD + 1),
            ));
        }
        let server = Server::new(vec![response]);
        let mut package = asset(b"package", &server.url);
        package.size = 0;
        let part = fixture.seed(&package, b"");
        assert!(matches!(
            download(&fixture.0, &package),
            Err(InstallError::Other(_))
        ));
        assert_eq!(std::fs::metadata(part).unwrap().len(), 0);
        assert_eq!(saved_bytes(&fixture.0, &package), None);
        server.finish();
    }
}

#[test]
fn rejected_range_retries_once_as_a_full_download() {
    let fixture = Fixture::new();
    let body = b"the complete new installation package";
    let server = Server::new(vec![Response::rejected(), Response::full(body)]);
    let package = asset(body, &server.url);
    fixture.seed(&package, &body[..10]);
    let ready = download(&fixture.0, &package).unwrap();
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    let requests = server.finish();
    assert!(requests[0].contains("range: bytes=10-"));
    assert!(!requests[1].contains("\r\nrange:"));

    let fixture = Fixture::new();
    let server = Server::new(vec![Response::rejected(), Response::rejected()]);
    let package = asset(body, &server.url);
    let part = fixture.seed(&package, &body[..10]);
    assert!(download(&fixture.0, &package).is_err());
    assert_eq!(std::fs::read(part).unwrap(), &body[..10]);
    assert_eq!(server.finish().len(), 2);
}

#[test]
fn invalid_responses_never_modify_the_saved_prefix() {
    let body = b"the complete new installation package";
    let mut cases = Vec::new();
    for range in [
        "bytes 0-9/36",
        "bytes 10-100/36",
        "bytes 10-9/36",
        "bytes 10-35/*",
        "bytes 10-35/37",
        "bytes 10-35/18446744073709551615",
        "nonsense",
    ] {
        let mut response = Response::range(body, 10);
        response.headers[1].1 = range.into();
        cases.push(response);
    }
    let mut encoded = Response::range(body, 10);
    encoded
        .headers
        .push(("Content-Encoding".into(), "gzip".into()));
    cases.push(encoded);
    let mut wrong_length = Response::full(body);
    wrong_length.headers[0].1 = "999".into();
    cases.push(wrong_length);
    let mut wrong_remaining = Response::range(body, 10);
    wrong_remaining.headers[0].1 = "1".into();
    cases.push(wrong_remaining);
    let mut failure = Response::full(body);
    failure.status = 503;
    cases.push(failure);
    let mut too_big = Response::full(body);
    too_big.headers[0].1 = (MAX_DOWNLOAD + 1).to_string();
    cases.push(too_big);
    for response in cases {
        let fixture = Fixture::new();
        let server = Server::new(vec![response]);
        let package = asset(body, &server.url);
        let part = fixture.seed(&package, &body[..10]);
        assert!(matches!(
            download(&fixture.0, &package),
            Err(InstallError::Other(_))
        ));
        assert_eq!(std::fs::read(part).unwrap(), &body[..10]);
        server.finish();
    }
}

#[test]
fn completed_partial_is_verified_offline_and_corruption_is_removed() {
    let fixture = Fixture::new();
    let body = b"already downloaded before a kill";
    let package = asset(body, "http://127.0.0.1:1/offline");
    let part = fixture.seed(&package, body);
    let ready = download(&fixture.0, &package).unwrap();
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    assert!(!part.exists());
    drop(ready);
    // A corrupted completed cache is never passed to the installer.
    let cache = Cache::open(&fixture.0, &package).unwrap();
    std::fs::write(cache.ready(), b"damaged cache").unwrap();
    drop(cache);
    assert!(download(&fixture.0, &package).is_err());

    let fixture = Fixture::new();
    let part = fixture.seed(&package, &vec![b'x'; body.len()]);
    assert_eq!(
        download(&fixture.0, &package).unwrap_err(),
        InstallError::Checksum
    );
    assert!(!part.exists());
}

#[test]
fn checksum_failure_discards_only_the_corrupted_version() {
    let fixture = Fixture::new();
    let body = b"correct package";
    let server = Server::new(vec![Response::full(b"corrupt package")]);
    let mut package = asset(body, &server.url);
    let other = asset(b"different nightly", "http://127.0.0.1:1/offline");
    let untouched = fixture.seed(&other, b"different");
    let part = fixture.seed(&package, b"");
    assert_eq!(
        download(&fixture.0, &package).unwrap_err(),
        InstallError::Checksum
    );
    server.finish();
    assert!(!part.exists());
    assert_eq!(std::fs::read(untouched).unwrap(), b"different");
    package.sha256 = "../outside".into();
    assert_eq!(
        download(&fixture.0, &package).unwrap_err(),
        InstallError::Checksum
    );
    package.sha256 = hex_encode(&Sha256::digest(body));
    package.size = MAX_DOWNLOAD + 1;
    assert!(download(&fixture.0, &package).is_err());
}

#[test]
fn an_unknown_total_and_a_sanitized_name_still_verify() {
    let fixture = Fixture::new();
    let body = b"package with neither size header nor manifest size";
    let mut response = Response::full(body);
    response.headers.clear();
    let server = Server::new(vec![response]);
    let mut package = asset(body, &server.url);
    package.size = 0;
    package.name = "../../naviduck.dmg".into();
    let ready = download(&fixture.0, &package).unwrap();
    assert!(ready.path().starts_with(&fixture.0));
    assert_eq!(ready.path().file_name().unwrap(), "naviduck.dmg");
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    server.finish();
}

#[cfg(unix)]
#[test]
fn symlinks_are_rejected_without_touching_the_target() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let package = asset(b"package", "http://127.0.0.1:1/offline");
    let cache = Cache::open(&fixture.0, &package).unwrap();
    let outside = fixture.0.join("outside");
    std::fs::write(&outside, b"untouched").unwrap();
    symlink(&outside, cache.partial()).unwrap();
    drop(cache);
    assert!(download(&fixture.0, &package).is_err());
    assert_eq!(std::fs::read(&outside).unwrap(), b"untouched");
    assert!(regular_file_len(&fixture.0.join(package.sha256).join("download.part")).is_err());
}

/// Invoked in a separate process by the kill/restart regression below.
#[test]
fn download_in_child() {
    let Some(root) = std::env::var_os("NAVIDUCK_RESUME_CHILD_ROOT") else {
        return;
    };
    let body = vec![b'k'; 256 * 1024];
    let package = asset(&body, &std::env::var("NAVIDUCK_RESUME_CHILD_URL").unwrap());
    let root = PathBuf::from(root);
    let _ = download_verified_in(&root, &package, &AtomicBool::new(false), |done, _| {
        if done > 0 {
            std::fs::write(root.join("written.tmp"), done.to_string()).unwrap();
            std::fs::rename(root.join("written.tmp"), root.join("written")).unwrap();
            loop {
                std::thread::park();
            }
        }
    });
    panic!("the parent should kill the download process");
}

#[test]
fn killed_process_releases_the_lock_and_the_next_process_resumes() {
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let fixture = Fixture::new();
    let body = vec![b'k'; 256 * 1024];
    let server = Server::new(vec![Response::full(&body)]);
    let mut child = Child(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "update::download_tests::download_in_child",
                "--nocapture",
            ])
            .env("NAVIDUCK_RESUME_CHILD_ROOT", &fixture.0)
            .env("NAVIDUCK_RESUME_CHILD_URL", &server.url)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    let marker = fixture.0.join("written");
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "child did not write download bytes"
        );
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "child exited before the kill"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let offset: usize = std::fs::read_to_string(marker).unwrap().parse().unwrap();
    assert!(offset > 0 && offset < body.len());
    server.finish();
    let server = Server::new(vec![Response::range(&body, offset)]);
    let package = asset(&body, &server.url);
    let ready = download(&fixture.0, &package).unwrap();
    assert_eq!(std::fs::read(ready.path()).unwrap(), body);
    assert!(server.finish()[0].contains(&format!("range: bytes={offset}-")));
}
