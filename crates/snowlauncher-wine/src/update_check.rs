//! Looking for a newer Snow Launcher on GitHub (rules in
//! `snowlauncher_core::update`): at most once a day, with the system's
//! `curl` (separate arguments; it uses the system's certificates and
//! proxy), sending nothing about the user but a generic User-Agent. The
//! last answer is kept, so the window can show it without asking again.
//! Any problem (no network, no `curl`) just means no update is shown.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use snowlauncher_core::update::{
    LATEST_RELEASE_URL, Release, Version, check_due, parse_latest_release, update_to,
};

use crate::house::{record_path, write_atomic};

/// The version of this build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What is kept between looks.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    /// Unix time of the last look.
    checked_at: u64,
    release: Option<StoredRelease>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredRelease {
    version: String,
    page: String,
    appimage_url: String,
    signature_url: String,
}

/// `~/.local/state/snow-launcher/update-check.toml`.
fn stored_path() -> Option<PathBuf> {
    record_path().and_then(|path| path.parent().map(|dir| dir.join("update-check.toml")))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// GitHub's latest release, through `curl` (no cache: see
/// [`available_update`]).
pub fn fetch_latest() -> Option<Release> {
    let output = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--max-time", "15"])
        .args(["--header", "Accept: application/vnd.github+json"])
        .args(["--user-agent", &format!("snow-launcher/{CURRENT_VERSION}")])
        .arg(LATEST_RELEASE_URL)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_latest_release(&String::from_utf8_lossy(&output.stdout))
}

/// The update to offer to a build at `current`, if any: from GitHub when a
/// day has passed since the last look, else from the last answer.
pub fn available_update(current: &str) -> Option<Release> {
    let path = stored_path()?;
    let stored: Stored = fs::read_to_string(&path)
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default();
    let since = now()
        .checked_sub(stored.checked_at)
        .map(Duration::from_secs)
        .filter(|_| stored.checked_at > 0);
    let latest = if check_due(since) {
        let latest = fetch_latest();
        let keep = Stored {
            checked_at: now(),
            release: latest.as_ref().map(|release| StoredRelease {
                version: release.version.to_string(),
                page: release.page.clone(),
                appimage_url: release.appimage_url.clone(),
                signature_url: release.signature_url.clone(),
            }),
        };
        if let Ok(text) = toml::to_string(&keep) {
            if let Some(dir) = path.parent() {
                let _ = fs::create_dir_all(dir);
            }
            let _ = write_atomic(&path, text.as_bytes());
        }
        latest
    } else {
        stored.release.and_then(|release| {
            Some(Release {
                version: Version::parse(&release.version)?,
                page: release.page,
                appimage_url: release.appimage_url,
                signature_url: release.signature_url,
            })
        })
    };
    update_to(current, latest)
}
