//! Programs that must outlive whoever starts them run in a systemd scope of
//! their own, as desktops do for every app they open.
//!
//! systemd puts everything a service starts in the service's group, and
//! stopping or restarting the service ends the whole group. Battle.net
//! opened by `snowd` (at login, from the tray, after a suspend) was in
//! `snowd.service`'s group: restarting `snowd` (an update, a crash) closed
//! Battle.net, and any game it had opened. In a scope of its own,
//! Battle.net does not depend on who opened it.
//!
//! `systemd-run --user --scope` becomes the program (same PID, same
//! environment), so the caller still waits for it. Without systemd's user
//! manager, the program starts directly, as before.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A command for `program` that runs in a scope of its own, described as
/// `what` (shown by `systemctl --user status`).
pub fn command_in_own_scope(program: impl AsRef<OsStr>, what: &str) -> Command {
    match systemd_run() {
        Some(run) => {
            let mut command = Command::new(run);
            command
                .args(["--user", "--scope", "--quiet", "--collect"])
                .arg(format!("--description={what} (Snow Launcher)"))
                .arg("--")
                .arg(program);
            command
        }
        None => Command::new(program),
    }
}

/// `systemd-run`, when the user's systemd manager is there to take the
/// scope (its private socket in `$XDG_RUNTIME_DIR`).
fn systemd_run() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    if !Path::new(&runtime).join("systemd/private").exists() {
        return None;
    }
    crate::runtime::on_path("systemd-run")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_the_program_or_runs_it_directly() {
        let command = command_in_own_scope("/usr/bin/umu-run", "Battle.net");
        let program = command.get_program().to_string_lossy().into_owned();
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        if program.ends_with("systemd-run") {
            assert_eq!(
                args,
                [
                    "--user",
                    "--scope",
                    "--quiet",
                    "--collect",
                    "--description=Battle.net (Snow Launcher)",
                    "--",
                    "/usr/bin/umu-run",
                ]
            );
        } else {
            // No user manager here (a CI container): the program itself.
            assert_eq!(program, "/usr/bin/umu-run");
            assert!(args.is_empty());
        }
    }
}
