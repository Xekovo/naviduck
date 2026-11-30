//! Version and asset names for the in-app update check. No UI and no network.

use semver::Version;

/// `Some(version)` when `raw` is a semver strictly newer than `current`.
pub fn newer_version(raw: &str, current: &str) -> Option<String> {
    let latest = Version::parse(raw.trim().trim_start_matches('v')).ok()?;
    let current = Version::parse(current).ok()?;
    (latest > current).then(|| latest.to_string())
}

/// A nightly is newer when its `built_at` is strictly later than this build.
/// The same timestamp is the build that is running. A missing or unparseable time is not newer.
pub fn nightly_is_newer(release_built_at: &str, built_at: &str) -> bool {
    let (Ok(release), Ok(built)) = (
        release_built_at.trim().parse::<jiff::Timestamp>(),
        built_at.trim().parse::<jiff::Timestamp>(),
    ) else {
        return false;
    };
    release > built
}

/// `(os, arch, kind)` of a file the publish workflow uploads.
pub fn asset_identity(name: &str) -> Option<(&'static str, String, &'static str)> {
    if let Some(arch) = name
        .strip_prefix("Naviduck-")
        .and_then(|rest| rest.strip_suffix(".dmg"))
    {
        return Some(("macos", arch.to_string(), "dmg"));
    }
    let rest = name.strip_prefix("naviduck-")?;
    if let Some(arch) = rest.strip_suffix(".AppImage.tar.gz") {
        return Some(("linux", arch.to_string(), "appimage"));
    }
    let (os, file) = rest.split_once('-')?;
    let os = match os {
        "macos" => "macos",
        "windows" => "windows",
        "linux" => "linux",
        _ => return None,
    };
    const KINDS: [(&str, &str); 6] = [
        (".tar.gz", "tarball"),
        (".msi.zip", "msizip"),
        (".msi", "msi"),
        (".zip", "zip"),
        (".deb", "deb"),
        (".rpm", "rpm"),
    ];
    KINDS.iter().find_map(|(suffix, kind)| {
        file.strip_suffix(suffix)
            .map(|arch| (os, arch.to_string(), *kind))
    })
}

pub fn hex_encode(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

/// Normalizes a SHA-256 string (`"sha256:<hex>"` or raw `<hex>`) to trimmed lowercase hex.
pub fn normalize_sha256(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = if trimmed
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sha256:"))
    {
        &trimmed[7..]
    } else {
        trimmed
    };
    stripped.trim().to_ascii_lowercase()
}

/// Extracts the SHA-256 hex digest for `filename` from a `SHA256SUMS` file.
pub fn parse_sha256sums(contents: &str, filename: &str) -> Option<String> {
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let rest = parts.next()?.trim();
        let entry_name = rest.trim_start_matches('*');
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && entry_name == filename
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Parsed HTTP `Content-Range` header for `206 Partial Content` and `416 Range Not Satisfiable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentRange {
    Bytes {
        start: u64,
        end: u64,
        total: Option<u64>,
    },
    Unsatisfied {
        total: Option<u64>,
    },
}

/// Parses an HTTP `Content-Range` header such as `bytes 10-19/100`, `bytes 10-19/*`, or `bytes */100`.
pub fn parse_content_range(header: &str) -> Option<ContentRange> {
    let trimmed = header.trim();
    let (unit, spec) = trimmed.split_once(char::is_whitespace)?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let spec = spec.trim();
    let (range_part, total_part) = spec.split_once('/')?;
    let total = match total_part.trim() {
        "*" => None,
        raw => Some(raw.parse::<u64>().ok()?),
    };
    let range_part = range_part.trim();
    if range_part == "*" {
        return Some(ContentRange::Unsatisfied { total });
    }
    let (start_raw, end_raw) = range_part.split_once('-')?;
    let start = start_raw.trim().parse::<u64>().ok()?;
    let end = end_raw.trim().parse::<u64>().ok()?;
    if end < start {
        return None;
    }
    if let Some(total) = total
        && end >= total
    {
        return None;
    }
    Some(ContentRange::Bytes { start, end, total })
}

/// Release notes shown in the update dialog, cut on a char boundary.
pub fn notes_preview(notes: &str) -> String {
    let notes = notes.trim();
    if notes.chars().count() <= 800 {
        return notes.to_string();
    }
    let mut end = 800;
    while !notes.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &notes[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_version_compares_semver() {
        assert_eq!(newer_version("v0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert!(newer_version("0.1.0", "0.1.0").is_none());
        assert!(newer_version("0.0.9", "0.1.0").is_none());
        assert!(newer_version("nightly", "0.1.0").is_none());
    }

    #[test]
    fn nightly_is_newer_only_when_the_build_time_is_later() {
        assert!(!nightly_is_newer(
            "2026-10-16T00:00:00Z",
            "2026-10-16T00:00:00Z"
        ));
        assert!(nightly_is_newer(
            "2026-10-16T00:00:01Z",
            "2026-10-16T00:00:00Z"
        ));
        assert!(!nightly_is_newer(
            "2026-10-15T23:59:59Z",
            "2026-10-16T00:00:00Z"
        ));
        assert!(!nightly_is_newer("", "2026-10-16T00:00:00Z"));
        assert!(!nightly_is_newer("not-a-date", "2026-10-16T00:00:00Z"));
    }

    #[test]
    fn asset_names_map_to_os_arch_and_kind() {
        assert_eq!(
            asset_identity("Naviduck-aarch64.dmg"),
            Some(("macos", "aarch64".into(), "dmg"))
        );
        assert_eq!(
            asset_identity("naviduck-aarch64.AppImage.tar.gz"),
            Some(("linux", "aarch64".into(), "appimage"))
        );
        assert_eq!(
            asset_identity("naviduck-windows-x86_64.msi"),
            Some(("windows", "x86_64".into(), "msi"))
        );
        assert_eq!(
            asset_identity("naviduck-windows-x86_64.msi.zip"),
            Some(("windows", "x86_64".into(), "msizip"))
        );
        assert_eq!(
            asset_identity("naviduck-linux-x86_64.tar.gz"),
            Some(("linux", "x86_64".into(), "tarball"))
        );
        assert!(asset_identity("SHA256SUMS").is_none());
    }

    #[test]
    fn normalize_sha256_strips_prefix_and_lowercases() {
        assert_eq!(
            normalize_sha256("SHA256:ABCDEF0123"),
            "abcdef0123".to_string()
        );
        assert_eq!(normalize_sha256("  deadBEEF  "), "deadbeef".to_string());
    }

    #[test]
    fn parse_sha256sums_finds_matching_entry() {
        let sum = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let text = format!("# comment\n{sum}  Naviduck-aarch64.dmg\n0000  other.zip\n");
        assert_eq!(
            parse_sha256sums(&text, "Naviduck-aarch64.dmg").as_deref(),
            Some(sum)
        );
        assert!(parse_sha256sums(&text, "missing.dmg").is_none());
    }

    #[test]
    fn parse_content_range_handles_206_and_416_headers() {
        assert_eq!(
            parse_content_range("bytes 100-199/500"),
            Some(ContentRange::Bytes {
                start: 100,
                end: 199,
                total: Some(500),
            })
        );
        assert_eq!(
            parse_content_range("bytes 0-9/*"),
            Some(ContentRange::Bytes {
                start: 0,
                end: 9,
                total: None,
            })
        );
        assert_eq!(
            parse_content_range("bytes */500"),
            Some(ContentRange::Unsatisfied { total: Some(500) })
        );
        assert!(parse_content_range("bytes 20-10/500").is_none());
        assert!(parse_content_range("bytes 10-500/500").is_none());
        assert!(parse_content_range("items 0-5/10").is_none());
    }
}
