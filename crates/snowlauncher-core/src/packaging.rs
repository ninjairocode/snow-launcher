//! How Snow Launcher was installed, and what follows from it. Pure.
//!
//! | | AppImage | System package (RPM…) | Development (`cargo install`) |
//! |---|---|---|---|
//! | `snowd` service runs | the AppImage, with `snowd` | the packaged `snowd` | `snowd` next to `snowctl` |
//! | Menu entry and icon | Snow writes them | the package ships them | Snow writes them |
//! | Updates | Snow offers them | the system's package manager | the developer rebuilds |
//!
//! Inside an AppImage the programs run from a temporary mount
//! (`/tmp/.mount_…`) that disappears when they exit, so nothing outside
//! may point at them there: always at the AppImage file itself.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// Running from this AppImage file (its `$APPIMAGE`).
    AppImage(PathBuf),
    /// Installed by the system (`/usr/…`), e.g. from an RPM.
    SystemPackage,
    /// Built by hand: `cargo install`, `cargo run`.
    Development,
}

/// From the `$APPIMAGE` variable (set by the AppImage runtime) and the
/// running executable's path.
pub fn detect(appimage: Option<&Path>, exe: &Path) -> InstallKind {
    if let Some(image) = appimage.filter(|image| image.is_absolute()) {
        return InstallKind::AppImage(image.to_owned());
    }
    if exe.starts_with("/usr") {
        return InstallKind::SystemPackage;
    }
    InstallKind::Development
}

impl InstallKind {
    /// The command the `snowd` service runs: the program and its
    /// arguments. `snowd_beside` is `snowd` next to the running program.
    pub fn snowd_command(&self, snowd_beside: &Path) -> (PathBuf, Vec<String>) {
        match self {
            InstallKind::AppImage(image) => (image.clone(), vec!["snowd".to_owned()]),
            InstallKind::SystemPackage | InstallKind::Development => {
                (snowd_beside.to_owned(), Vec::new())
            }
        }
    }

    /// Whether Snow writes its own menu entry and icon (a package ships
    /// them instead).
    pub fn writes_desktop_entry(&self) -> bool {
        !matches!(self, InstallKind::SystemPackage)
    }

    /// How to get the background service when it is not installed, for
    /// the user: only a build from source needs a command.
    pub fn service_setup_hint(&self) -> &'static str {
        match self {
            InstallKind::AppImage(_) => {
                "Snow sets it up when its window opens: close Snow Launcher and open it again."
            }
            InstallKind::SystemPackage => {
                "It comes with the package: reinstall Snow Launcher if it is missing."
            }
            InstallKind::Development => "Install it with `snowctl service install`.",
        }
    }

    /// Whether Snow looks for and offers its own updates: only as an
    /// AppImage. A package is updated by the system; a program must not
    /// replace files a package manager owns.
    pub fn offers_updates(&self) -> bool {
        matches!(self, InstallKind::AppImage(_))
    }
}

/// The `snowd` user service, `@SNOWD@` standing for its command.
pub const SERVICE_TEMPLATE: &str = include_str!("../../../data/systemd/snowd.service.in");
const SERVICE_PLACEHOLDER: &str = "@SNOWD@";

/// Why a service unit could not be written for a command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnitError {
    #[error("the snowd path must be absolute: {0}")]
    NotAbsolute(String),
    #[error("unsupported character in the snowd path: {0}")]
    UnsupportedPath(String),
    #[error("unsupported argument for the snowd service: {0:?}")]
    UnsupportedArgument(Vec<String>),
}

/// The service unit running `program` with `args`: the program quoted for
/// systemd, the arguments simple words only (like `snowd` for the
/// AppImage), so nothing ever needs escaping.
pub fn render_unit(program: &Path, args: &[String]) -> Result<String, UnitError> {
    let simple = |arg: &String| {
        !arg.is_empty()
            && arg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    if !args.iter().all(simple) {
        return Err(UnitError::UnsupportedArgument(args.to_vec()));
    }
    let text = program.to_string_lossy();
    if !program.is_absolute() {
        return Err(UnitError::NotAbsolute(text.into_owned()));
    }
    // Quotes, backslashes, line breaks and non-UTF-8 would need systemd
    // escaping: refused rather than risking a misread ExecStart line.
    if program.to_str().is_none() || text.contains(['"', '\\', '\n']) {
        return Err(UnitError::UnsupportedPath(text.into_owned()));
    }
    // `%` starts a systemd specifier (like `%h`); `%%` is a literal `%`.
    let mut command = format!("\"{}\"", text.replace('%', "%%"));
    for arg in args {
        command.push(' ');
        command.push_str(arg);
    }
    Ok(SERVICE_TEMPLATE.replace(SERVICE_PLACEHOLDER, &command))
}

/// The program an existing unit runs: the first, quoted, word of its
/// `ExecStart` (as [`render_unit`] writes it).
pub fn unit_program(unit: &str) -> Option<PathBuf> {
    let exec = unit
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="))?;
    let quoted = exec.strip_prefix('"')?;
    let end = quoted.find('"')?;
    Some(PathBuf::from(quoted[..end].replace("%%", "%")))
}

/// Whether the window turns on the service a package shipped. A package
/// installs `snowd.service` without turning it on: that is each user's
/// call (and Fedora wants services off by default). So the window turns it
/// on the first time it opens, once: after that, a service the user turned
/// off (Preferences, "Start Snow at login") stays off. `done_before`: the
/// window already did this for this user.
pub fn enables_packaged_service(
    kind: &InstallKind,
    unit_known: bool,
    enabled: bool,
    done_before: bool,
) -> bool {
    matches!(kind, InstallKind::SystemPackage) && unit_known && !enabled && !done_before
}

/// What to do with the `snowd` service when the window opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceAction {
    /// First run of an AppImage: no service yet, install and start it.
    Install,
    /// The service runs an AppImage that is gone (it was moved): point it
    /// at this one.
    Repoint,
    /// Anything else: a package, a development build, or a service set up
    /// for another install. Also a service the user turned off at login.
    Leave,
}

/// Decides [`ServiceAction`] from how this copy was installed, the unit
/// already there (if any) and whether a path exists.
pub fn service_action(
    kind: &InstallKind,
    existing: Option<&str>,
    exists: impl Fn(&Path) -> bool,
) -> ServiceAction {
    let InstallKind::AppImage(image) = kind else {
        return ServiceAction::Leave;
    };
    let Some(unit) = existing else {
        return ServiceAction::Install;
    };
    match unit_program(unit) {
        Some(program) if program == *image => ServiceAction::Leave,
        Some(program)
            if program.extension().is_some_and(|ext| ext == "AppImage") && !exists(&program) =>
        {
            ServiceAction::Repoint
        }
        _ => ServiceAction::Leave,
    }
}

/// The menu entry and the icon, as shipped in `data/` (the entry has
/// `Exec=snow-launcher`, right for a package).
pub const APP_ID: &str = "io.github.ninjairocode.SnowLauncher";

/// The menu entry with `Exec` set to `program` (an absolute path: the
/// `snow-launcher` of a development build, or the `.AppImage` file),
/// quoted as the Desktop Entry specification asks.
pub fn desktop_entry_for(template: &str, program: &Path) -> String {
    let exec = format!("Exec={}", desktop_exec_quote(&program.to_string_lossy()));
    let mut out = String::with_capacity(template.len() + 64);
    for line in template.lines() {
        if line.starts_with("Exec=") {
            out.push_str(&exec);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// One `Exec` argument: in double quotes, with `"`, `` ` ``, `$` and `\`
/// escaped by a backslash, and `%` doubled (it starts a field code).
fn desktop_exec_quote(argument: &str) -> String {
    let mut quoted = String::from('"');
    for c in argument.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: &str = "/home/u/Apps/Snow_Launcher-x86_64.AppImage";

    #[test]
    fn detects_how_it_was_installed() {
        let mount = Path::new("/tmp/.mount_SnowLaX1y2/usr/bin/snowctl");
        assert_eq!(
            detect(Some(Path::new(IMAGE)), mount),
            InstallKind::AppImage(PathBuf::from(IMAGE))
        );
        assert_eq!(
            detect(None, Path::new("/usr/bin/snowctl")),
            InstallKind::SystemPackage
        );
        assert_eq!(
            detect(None, Path::new("/home/u/.cargo/bin/snowctl")),
            InstallKind::Development
        );
        // A relative $APPIMAGE is not trusted.
        assert_eq!(
            detect(
                Some(Path::new("Snow.AppImage")),
                Path::new("/home/u/.cargo/bin/snowctl")
            ),
            InstallKind::Development
        );
    }

    #[test]
    fn the_service_runs_the_appimage_file_never_its_mount() {
        let beside = Path::new("/tmp/.mount_SnowLaX1y2/usr/bin/snowd");
        let (program, args) = InstallKind::AppImage(PathBuf::from(IMAGE)).snowd_command(beside);
        assert_eq!(program, PathBuf::from(IMAGE));
        assert_eq!(args, ["snowd"]);

        let cargo = Path::new("/home/u/.cargo/bin/snowd");
        assert_eq!(
            InstallKind::Development.snowd_command(cargo),
            (cargo.to_owned(), Vec::new())
        );
    }

    #[test]
    fn updates_and_menu_entries_per_kind() {
        let image = InstallKind::AppImage(PathBuf::from(IMAGE));
        assert!(image.offers_updates() && image.writes_desktop_entry());
        assert!(!InstallKind::SystemPackage.offers_updates());
        assert!(!InstallKind::SystemPackage.writes_desktop_entry());
        assert!(!InstallKind::Development.offers_updates());
        assert!(InstallKind::Development.writes_desktop_entry());
    }

    const TEMPLATE: &str = "[Desktop Entry]\nName=Snow Launcher\nExec=snow-launcher\nIcon=io.github.ninjairocode.SnowLauncher\n";

    #[test]
    fn the_entry_runs_the_absolute_program() {
        let entry = desktop_entry_for(TEMPLATE, Path::new(IMAGE));
        assert!(entry.contains(&format!("\nExec=\"{IMAGE}\"\n")), "{entry}");
        assert!(entry.contains("Icon=io.github.ninjairocode.SnowLauncher\n"));
        assert_eq!(entry.matches("Exec=").count(), 1);
    }

    #[test]
    fn hard_paths_are_quoted_by_the_spec() {
        let entry = desktop_entry_for(
            TEMPLATE,
            Path::new("/home/u/My \"Apps\"/100% $x/Snow.AppImage"),
        );
        assert!(
            entry.contains(r#"Exec="/home/u/My \"Apps\"/100%% \$x/Snow.AppImage""#),
            "{entry}"
        );
    }

    #[test]
    fn units_run_the_right_command() {
        let unit = render_unit(Path::new(IMAGE), &["snowd".to_owned()]).unwrap();
        assert!(
            unit.contains(&format!("ExecStart=\"{IMAGE}\" snowd\n")),
            "{unit}"
        );
        assert!(unit.contains("Restart=on-failure"));
        assert_eq!(unit_program(&unit), Some(PathBuf::from(IMAGE)));
        let odd = render_unit(Path::new("/home/u/100%/snowd"), &[]).unwrap();
        assert_eq!(
            unit_program(&odd),
            Some(PathBuf::from("/home/u/100%/snowd"))
        );
        assert!(render_unit(Path::new("snowd"), &[]).is_err());
        assert!(render_unit(Path::new("/a\"b/snowd"), &[]).is_err());
        assert!(render_unit(Path::new(IMAGE), &["$(x)".to_owned()]).is_err());
    }

    #[test]
    fn the_service_is_installed_once_and_follows_a_moved_appimage() {
        let here = InstallKind::AppImage(PathBuf::from(IMAGE));
        let gone = |_: &Path| false;
        let there = |_: &Path| true;
        assert_eq!(service_action(&here, None, gone), ServiceAction::Install);

        let same = render_unit(Path::new(IMAGE), &["snowd".to_owned()]).unwrap();
        assert_eq!(
            service_action(&here, Some(&same), gone),
            ServiceAction::Leave
        );

        let old = render_unit(
            Path::new("/home/u/Downloads/Snow.AppImage"),
            &["snowd".to_owned()],
        )
        .unwrap();
        assert_eq!(
            service_action(&here, Some(&old), gone),
            ServiceAction::Repoint
        );
        // Another AppImage that still exists: someone's choice, left alone.
        assert_eq!(
            service_action(&here, Some(&old), there),
            ServiceAction::Leave
        );

        // A development build's service is never touched by an AppImage.
        let dev = render_unit(Path::new("/home/u/.cargo/bin/snowd"), &[]).unwrap();
        assert_eq!(
            service_action(&here, Some(&dev), gone),
            ServiceAction::Leave
        );
        // And only an AppImage sets the service up by itself.
        assert_eq!(
            service_action(&InstallKind::Development, None, gone),
            ServiceAction::Leave
        );
        assert_eq!(
            service_action(&InstallKind::SystemPackage, None, gone),
            ServiceAction::Leave
        );
    }

    #[test]
    fn only_a_build_from_source_is_told_to_run_a_command() {
        let appimage = InstallKind::AppImage(PathBuf::from(IMAGE));
        assert!(!appimage.service_setup_hint().contains("snowctl"));
        assert!(
            !InstallKind::SystemPackage
                .service_setup_hint()
                .contains("snowctl")
        );
        assert!(
            InstallKind::Development
                .service_setup_hint()
                .contains("snowctl service install")
        );
    }

    #[test]
    fn a_packaged_service_is_turned_on_once() {
        let package = InstallKind::SystemPackage;
        // First run: shipped, off, never done: on.
        assert!(enables_packaged_service(&package, true, false, false));
        // Already on, or turned off by the user after the first run: left.
        assert!(!enables_packaged_service(&package, true, true, false));
        assert!(!enables_packaged_service(&package, true, false, true));
        // Not shipped (no unit): nothing to turn on.
        assert!(!enables_packaged_service(&package, false, false, false));
        // An AppImage or a build from source sets its own service up.
        let image = InstallKind::AppImage(PathBuf::from(IMAGE));
        assert!(!enables_packaged_service(&image, true, false, false));
        assert!(!enables_packaged_service(
            &InstallKind::Development,
            true,
            false,
            false
        ));
    }
}
