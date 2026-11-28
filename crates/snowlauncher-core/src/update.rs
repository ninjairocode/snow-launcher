//! Snow's own updates (only as an AppImage; see `packaging`). Pure: which
//! version is newer, whether it is time to look again, and what GitHub's
//! "latest release" answer says. Fetching and installing are elsewhere.
//!
//! Releases are signed with the maintainer's minisign key (project.md,
//! section 10): a release without its `.minisig` is never offered.

use std::cmp::Ordering;
use std::time::Duration;

use serde::Deserialize;

/// GitHub's latest (non-pre-release) release of Snow Launcher.
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/ninjairocode/snow-launcher/releases/latest";

/// At most one look a day.
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// A version like `0.2.0` or `0.2.0-rc1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub numbers: (u64, u64, u64),
    /// `rc1` in `0.2.0-rc1`.
    pub pre: Option<String>,
}

impl Version {
    /// `0.2.0`, `v0.2.0` or `0.2.0-rc1`; anything else is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (numbers, pre) = match text.split_once('-') {
            Some((numbers, pre)) if !pre.is_empty() => (numbers, Some(pre.to_owned())),
            Some(_) => return None,
            None => (text, None),
        };
        let mut parts = numbers.split('.').map(str::parse::<u64>);
        let numbers = (
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        );
        if parts.next().is_some() {
            return None;
        }
        Some(Self { numbers, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    /// By the numbers; at the same numbers a release is newer than any
    /// pre-release of it (`0.2.0` > `0.2.0-rc1`).
    fn cmp(&self, other: &Self) -> Ordering {
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (major, minor, patch) = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

/// A release Snow could update to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The release's page, for the user.
    pub page: String,
    pub appimage_url: String,
    pub signature_url: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

/// Reads GitHub's "latest release" answer. `None` for anything Snow would
/// not offer: unreadable, a draft or pre-release, or without both the
/// AppImage and its signature for this version.
pub fn parse_latest_release(json: &str) -> Option<Release> {
    let release: GithubRelease = serde_json::from_str(json).ok()?;
    if release.draft || release.prerelease {
        return None;
    }
    let version = Version::parse(&release.tag_name)?;
    let image_name = format!("Snow_Launcher-{version}-x86_64.AppImage");
    let url_of = |name: &str| {
        release
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .map(|asset| asset.browser_download_url.clone())
    };
    Some(Release {
        appimage_url: url_of(&image_name)?,
        signature_url: url_of(&format!("{image_name}.minisig"))?,
        version,
        page: release.html_url,
    })
}

/// The release to offer, if it is newer than the running `current`.
pub fn update_to(current: &str, latest: Option<Release>) -> Option<Release> {
    let current = Version::parse(current)?;
    latest.filter(|release| release.version > current)
}

/// Whether it is time to look again, `since` the last look (`None`: never).
pub fn check_due(since: Option<Duration>) -> bool {
    since.is_none_or(|elapsed| elapsed >= CHECK_EVERY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_compare_like_releases() {
        assert!(v("0.2.0") > v("0.1.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert!(v("0.2.0") > v("0.2.0-rc1"));
        assert!(v("0.2.0-rc2") > v("0.2.0-rc1"));
        assert_eq!(v("v0.1.0"), v("0.1.0"));
        assert_eq!(v("0.2.0-rc1").to_string(), "0.2.0-rc1");
        for bad in ["", "1.2", "1.2.3.4", "1.x.3", "1.2.3-"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    /// Shaped like GitHub's real answer for v0.1.0, with a signature.
    fn answer(tag: &str, signed: bool, prerelease: bool) -> String {
        let version = tag.trim_start_matches('v');
        let base = format!("https://github.com/ninjairocode/snow-launcher/releases/download/{tag}");
        let mut assets = vec![format!(
            r#"{{"name":"Snow_Launcher-{version}-x86_64.AppImage","browser_download_url":"{base}/Snow_Launcher-{version}-x86_64.AppImage"}}"#
        )];
        if signed {
            assets.push(format!(
                r#"{{"name":"Snow_Launcher-{version}-x86_64.AppImage.minisig","browser_download_url":"{base}/Snow_Launcher-{version}-x86_64.AppImage.minisig"}}"#
            ));
        }
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/ninjairocode/snow-launcher/releases/tag/{tag}","draft":false,"prerelease":{prerelease},"assets":[{}],"body":"notes"}}"#,
            assets.join(",")
        )
    }

    #[test]
    fn reads_a_signed_release() {
        let release = parse_latest_release(&answer("v0.2.0", true, false)).unwrap();
        assert_eq!(release.version, v("0.2.0"));
        assert!(
            release
                .appimage_url
                .ends_with("/v0.2.0/Snow_Launcher-0.2.0-x86_64.AppImage")
        );
        assert!(release.signature_url.ends_with(".AppImage.minisig"));
        assert!(release.page.ends_with("/releases/tag/v0.2.0"));
    }

    #[test]
    fn never_offers_what_cannot_be_checked() {
        assert_eq!(parse_latest_release(&answer("v0.2.0", false, false)), None); // unsigned
        assert_eq!(
            parse_latest_release(&answer("v0.2.0-rc1", true, true)),
            None
        );
        assert_eq!(parse_latest_release("not json"), None);
        assert_eq!(parse_latest_release(&answer("nightly", true, false)), None);
    }

    #[test]
    fn offers_only_newer_versions() {
        let latest = || parse_latest_release(&answer("v0.2.0", true, false));
        assert!(update_to("0.1.0", latest()).is_some());
        assert_eq!(update_to("0.2.0", latest()), None);
        assert_eq!(update_to("0.3.0", latest()), None);
        assert_eq!(update_to("0.1.0", None), None);
    }

    #[test]
    fn looks_at_most_once_a_day() {
        assert!(check_due(None));
        assert!(!check_due(Some(Duration::from_secs(60))));
        assert!(check_due(Some(CHECK_EVERY)));
    }
}
