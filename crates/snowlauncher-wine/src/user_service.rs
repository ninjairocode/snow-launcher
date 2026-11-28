//! The `snowd` user service, through `systemctl --user` (separate
//! arguments, never a shell string). Installing and removing the unit is
//! `snowctl service`; this only looks at it and turns it on or off.

use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use directories::BaseDirs;
use snowlauncher_core::packaging::InstallKind;

/// How this copy of Snow was installed (see `snowlauncher_core::packaging`),
/// from `$APPIMAGE` and the running executable.
pub fn install_kind() -> InstallKind {
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
    let exe = std::env::current_exe().unwrap_or_default();
    snowlauncher_core::packaging::detect(appimage.as_deref(), &exe)
}

/// The unit `snowctl service install` writes.
pub const UNIT_NAME: &str = "snowd.service";

/// `~/.config/systemd/user/snowd.service`.
pub fn unit_path() -> Option<PathBuf> {
    BaseDirs::new().map(|dirs| dirs.config_dir().join("systemd/user").join(UNIT_NAME))
}

/// Whether the service is installed (its unit file exists).
pub fn is_installed() -> bool {
    unit_path().is_some_and(|path| path.is_file())
}

fn systemctl(args: &[&str]) -> io::Result<bool> {
    Ok(Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success())
}

/// Whether `snowd` runs as the service now.
pub fn is_active() -> io::Result<bool> {
    systemctl(&["--quiet", "is-active", UNIT_NAME])
}

/// Whether `snowd` starts at login.
pub fn starts_at_login() -> io::Result<bool> {
    systemctl(&["--quiet", "is-enabled", UNIT_NAME])
}

fn checked(args: &[&str]) -> io::Result<()> {
    if systemctl(args)? {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "`systemctl --user {}` failed",
            args.join(" ")
        )))
    }
}

/// Starts `snowd` now.
pub fn start() -> io::Result<()> {
    checked(&["start", UNIT_NAME])
}

/// Stops `snowd` now. It is not restarted: the unit only restarts it after
/// a failure.
pub fn stop() -> io::Result<()> {
    checked(&["stop", UNIT_NAME])
}

/// What [`ensure_service`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceUpdate {
    Unchanged,
    /// First run of an AppImage: installed, enabled and started.
    Installed,
    /// The AppImage moved: the service now runs it from its new place.
    Repointed,
}

/// Sets the `snowd` service up for an AppImage (see
/// `snowlauncher_core::packaging::service_action`): installs it on the
/// first run, or points it at the AppImage's new place after a move (the
/// old unit kept as `snowd.service.bak`). Anything else is left alone,
/// including a service the user turned off at login.
pub fn ensure_service(kind: &InstallKind) -> io::Result<ServiceUpdate> {
    use snowlauncher_core::packaging::{ServiceAction, render_unit, service_action};
    let Some(path) = unit_path() else {
        return Ok(ServiceUpdate::Unchanged);
    };
    let existing = std::fs::read_to_string(&path).ok();
    let action = service_action(kind, existing.as_deref(), |program| program.exists());
    if action == ServiceAction::Leave {
        return Ok(ServiceUpdate::Unchanged);
    }
    let snowd = std::env::current_exe()?.with_file_name("snowd");
    let (program, args) = kind.snowd_command(&snowd);
    let unit = render_unit(&program, &args).map_err(io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if let Some(old) = &existing {
        let mut backup = path.clone().into_os_string();
        backup.push(".bak");
        crate::house::write_atomic(&PathBuf::from(backup), old.as_bytes())?;
    }
    crate::house::write_atomic(&path, unit.as_bytes())?;
    checked(&["daemon-reload"])?;
    Ok(match action {
        ServiceAction::Install => {
            checked(&["enable", "--now", UNIT_NAME])?;
            ServiceUpdate::Installed
        }
        // Enabled or not stays the user's choice; only the path changed.
        _ => {
            checked(&["restart", UNIT_NAME])?;
            ServiceUpdate::Repointed
        }
    })
}

/// Restarts `snowd` (to run a newly installed version).
pub fn restart() -> io::Result<()> {
    checked(&["restart", UNIT_NAME])
}

/// Turns starting at login on or off (does not start or stop it now).
pub fn set_starts_at_login(on: bool) -> io::Result<()> {
    checked(&[if on { "enable" } else { "disable" }, UNIT_NAME])
}
