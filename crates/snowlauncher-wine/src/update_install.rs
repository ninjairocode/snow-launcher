//! Installing a newer Snow Launcher AppImage (only an AppImage updates
//! itself; see `snowlauncher_core::packaging`):
//!
//! 1. the new AppImage and its `.minisig` are downloaded with the system's
//!    `curl`, next to the current AppImage (so the final swap is a rename);
//! 2. the download is checked against Snow's own key and the release's
//!    version (`snowlauncher_core::update::verify_update`); a failure
//!    removes it and changes nothing;
//! 3. the current AppImage is kept as `<name>.previous`, a way back;
//! 4. the new one takes the current path, so the service and the menu entry
//!    stay valid. If that last step fails, the previous one is put back.
//!
//! The running programs keep working: they run from the old file's mount.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use snowlauncher_core::update::{Release, UPDATE_PUBLIC_KEY, VerifyError, verify_update};

use crate::update_check::CURRENT_VERSION;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("Snow cannot write in {}, where its AppImage is; move the AppImage to a folder of yours", .0.display())]
    FolderNotWritable(PathBuf),
    #[error("the download failed: {0}")]
    Download(String),
    #[error("the update was refused: {0}")]
    Refused(#[from] VerifyError),
    #[error("could not {what} {}", path.display())]
    Io {
        what: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

fn io_error<'a>(what: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> UpdateError + 'a {
    move |source| UpdateError::Io {
        what,
        path: path.to_owned(),
        source,
    }
}

/// Downloads `url` with `curl`, to `to` (a file) or, without it, into
/// memory.
fn curl(url: &str, to: Option<&Path>) -> Result<Vec<u8>, UpdateError> {
    let mut command = Command::new("curl");
    command
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--max-time", "900"])
        .args(["--user-agent", &format!("snow-launcher/{CURRENT_VERSION}")])
        .stdin(Stdio::null());
    if let Some(to) = to {
        command.arg("--output").arg(to);
    }
    let output = command
        .arg(url)
        .output()
        .map_err(|error| UpdateError::Download(format!("could not run curl: {error}")))?;
    if !output.status.success() {
        return Err(UpdateError::Download(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(output.stdout)
}

/// What [`install_update`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The AppImage, now the new version.
    pub appimage: PathBuf,
    /// The version it replaced, kept for going back.
    pub previous: PathBuf,
}

/// The way back kept next to `appimage`.
pub fn previous_path(appimage: &Path) -> PathBuf {
    let mut name = appimage.file_name().unwrap_or_default().to_owned();
    name.push(".previous");
    appimage.with_file_name(name)
}

/// Installs `release` in place of `appimage` (see the module docs).
pub fn install_update(release: &Release, appimage: &Path) -> Result<Installed, UpdateError> {
    install_with(release, appimage, curl)
}

/// [`install_update`] with the downloads given, for tests.
fn install_with(
    release: &Release,
    appimage: &Path,
    download: impl Fn(&str, Option<&Path>) -> Result<Vec<u8>, UpdateError>,
) -> Result<Installed, UpdateError> {
    let dir = appimage
        .parent()
        .ok_or_else(|| UpdateError::FolderNotWritable(appimage.to_owned()))?;
    let name = appimage.file_name().unwrap_or_default().to_string_lossy();
    let incoming = dir.join(format!(".{name}.download"));
    // Writable? A failure here changes nothing.
    fs::write(&incoming, b"").map_err(|_| UpdateError::FolderNotWritable(dir.to_owned()))?;

    let result = (|| {
        let signature = download(&release.signature_url, None)?;
        download(&release.appimage_url, Some(&incoming))?;
        let bytes = fs::read(&incoming).map_err(io_error("read", &incoming))?;
        verify_update(
            UPDATE_PUBLIC_KEY,
            &bytes,
            &String::from_utf8_lossy(&signature),
            &release.version,
        )?;
        fs::set_permissions(&incoming, fs::Permissions::from_mode(0o755))
            .map_err(io_error("make executable", &incoming))
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&incoming);
        return Err(error);
    }

    let previous = previous_path(appimage);
    fs::rename(appimage, &previous).map_err(io_error("keep the current version as", &previous))?;
    if let Err(error) = fs::rename(&incoming, appimage) {
        // Put the running version back where it was.
        let _ = fs::rename(&previous, appimage);
        let _ = fs::remove_file(&incoming);
        return Err(io_error("put the new version at", appimage)(error));
    }
    Ok(Installed {
        appimage: appimage.to_owned(),
        previous,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use snowlauncher_core::update::Version;

    fn release() -> Release {
        Release {
            version: Version::parse("0.2.0").unwrap(),
            page: "https://example.invalid/page".to_owned(),
            appimage_url: "https://example.invalid/Snow.AppImage".to_owned(),
            signature_url: "https://example.invalid/Snow.AppImage.minisig".to_owned(),
        }
    }

    /// Serves a download that is not signed by Snow's key.
    fn unsigned(url: &str, to: Option<&Path>) -> Result<Vec<u8>, UpdateError> {
        if url.ends_with(".minisig") {
            return Ok(b"not a signature".to_vec());
        }
        if let Some(to) = to {
            fs::write(to, b"evil").unwrap();
        }
        Ok(Vec::new())
    }

    #[test]
    fn an_unsigned_download_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let appimage = tmp.path().join("Snow_Launcher-0.1.0-x86_64.AppImage");
        fs::write(&appimage, b"current").unwrap();

        let error = install_with(&release(), &appimage, unsigned).unwrap_err();
        assert!(matches!(error, UpdateError::Refused(_)), "{error}");
        assert_eq!(fs::read(&appimage).unwrap(), b"current");
        assert!(!previous_path(&appimage).exists());
        let leftovers: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "the download was removed");
    }

    #[test]
    fn a_failed_download_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let appimage = tmp.path().join("Snow.AppImage");
        fs::write(&appimage, b"current").unwrap();
        let offline = |_: &str, _: Option<&Path>| Err(UpdateError::Download("offline".to_owned()));
        assert!(matches!(
            install_with(&release(), &appimage, offline),
            Err(UpdateError::Download(_))
        ));
        assert_eq!(fs::read(&appimage).unwrap(), b"current");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    /// The whole path against the real GitHub release and Snow's real key:
    /// `SNOW_E2E_APPIMAGE` is a copy of an older AppImage (its folder is
    /// changed), `SNOW_E2E_CURRENT` its version (default 0.1.0).
    #[test]
    #[ignore = "talks to GitHub and replaces the AppImage in SNOW_E2E_APPIMAGE"]
    fn updates_a_real_appimage_from_github() {
        let appimage = PathBuf::from(std::env::var_os("SNOW_E2E_APPIMAGE").unwrap());
        let current = std::env::var("SNOW_E2E_CURRENT").unwrap_or_else(|_| "0.1.0".to_owned());
        let latest = crate::update_check::fetch_latest();
        let release = snowlauncher_core::update::update_to(&current, latest)
            .expect("GitHub has a newer, signed release");
        let installed = install_update(&release, &appimage).unwrap();
        println!(
            "updated to {} at {}",
            release.version,
            installed.appimage.display()
        );
        println!("previous kept at {}", installed.previous.display());
    }

    #[test]
    fn the_way_back_sits_next_to_the_appimage() {
        assert_eq!(
            previous_path(Path::new("/home/u/Apps/Snow.AppImage")),
            PathBuf::from("/home/u/Apps/Snow.AppImage.previous")
        );
    }
}
