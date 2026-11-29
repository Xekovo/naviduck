//! In-app update check and install.
//!
//! Both channels read `latest.json` from the GitHub releases of [`REPO`]. The file's
//! `releases` list is every published release; the top-level fields stay this
//! release's own version and assets. The stable channel skips pre-releases and
//! the rolling `nightly` tag. Nightly is compared by `built_at`, the same clock
//! baked into the binary. A download
//! resumes from content-addressed storage and is installed only when its full
//! SHA-256 matches the manifest. Missing or malformed checksums are rejected.

mod install;

const REPO: &str = "ekovovo/naviduck";

mod cache;
mod download;
mod http;
mod manifest;
mod ui;

#[cfg(test)]
mod download_tests;
#[cfg(test)]
mod tests;

pub(crate) use manifest::current_label;
pub use manifest::{arm_smoke_watchdog, arm_smoke_window, is_nightly_build, is_smoke_test};
pub use ui::{manual_check, startup_check};
