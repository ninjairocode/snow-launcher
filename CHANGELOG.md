# Changelog

What changed in each Snow Launcher release. The same notes, shorter, are in
`data/io.github.ninjairocode.SnowLauncher.metainfo.xml`, which software
centers show. Versions follow [Semantic Versioning](https://semver.org/);
releases are on [GitHub](https://github.com/ninjairocode/snow-launcher/releases).

## 0.3.8 (2026-12-07)

Security update.

- serde_json 1.0.157 fixes RUSTSEC-2026-0649 and RUSTSEC-2026-0650. Snow only
  reads JSON from GitHub's releases API, over HTTPS, so the risk was low.
- pin-project-lite 0.2.19 replaces a yanked 0.2.18 (pulled in by zbus).
- Releases now also ask COPR to build the RPM.

## 0.3.7 (2026-11-30)

Battle.net stays open when Snow's background service restarts, and Snow
comes as an RPM.

- Restarting or updating Snow's background service no longer closes
  Battle.net, or a game it opened: Battle.net, its installer and the window
  now run in a systemd scope of their own, not inside the service.
- The first run of a system package (RPM) turns on the background service
  the package ships, once; turning it off later in Preferences sticks.
  `snowctl service install` and `uninstall` turn a package's service on and
  off instead of writing their own.
- The window no longer sends people to a terminal: a missing background
  service gets a hint that fits how Snow was installed.
- New pictures: Snow outside a dark doghouse when something is missing or
  went wrong, and Snow in full in About.
- An RPM package, built with `packaging/rpm/make-srpm.sh` (and on COPR).
- Internal: `config.toml` is read in one place, Preferences switches share
  one helper, two unused dependencies are gone, and the crates are marked as
  not for crates.io.

## 0.3.6 (2026-11-30)

Battle.net restarts reliably after a suspend, and faster.

- A Battle.net left stuck by a suspend is closed and reopened, where before the restart and Quit Battle.net could fail
- Opening Battle.net on a stuck house starts it fresh instead of leaving it stuck
- The restart no longer waits half a minute for a Battle.net that ignores the request to close

## 0.3.5 (2026-11-29)

The tray menu follows the game again.

- Quit and Restart Battle.net no longer stay greyed out in the tray after a game closes

## 0.3.4 (2026-11-29)

Battle.net comes back connected after a suspend.

- After every suspend, once the network is back, Snow closes and reopens Battle.net; never while a game runs, and it can be turned off in Preferences
- A Restart Battle.net item in the tray, and the tray says why Quit or Restart is off while a game runs
- The chosen Battle.net size shows in full in Preferences

## 0.3.3 (2026-11-28)

Battle.net keeps its size after a restart.

- When Battle.net opens by itself at login, it no longer follows the screen's scale, which the desktop may not have set yet; it could turn 100% on a scaled screen
- An unknown screen scale never changes Battle.net's size

## 0.3.2 (2026-11-28)

Works with more Protons, and keeps Battle.net at the right size.

- Uses another Proton, such as Valve's from Steam, when there is no GE-Proton (GE-Proton stays recommended)
- Battle.net follows a change of the screen's scale the next time it opens, with a backup of its settings first
- A Battle.net size setting in Preferences: Automatic, or 100% to 250%

## 0.3.1 (2026-11-28)

Snow Launcher brings everything it needs except Proton.

- umu-launcher is built in: it no longer needs to be installed, nor Lutris
- A click on the tray icon opens Snow's window on KDE Plasma and other desktops; the menu is on the other button

## 0.3.0 (2026-11-28)

Snow Launcher sets itself up on the first run.

- Creates its Battle.net house by itself, showing each step, and says what to install if something is missing
- The AppImage starts its background service by itself, and follows the AppImage if it is moved
- Installation instructions for the AppImage

## 0.2.0 (2026-11-28)

Snow Launcher keeps itself up to date as an AppImage.

- Tells when a newer version is out, and updates itself with one click
- Updates are checked against the maintainer's signature before they are installed
- Releases are now signed

## 0.1.0 (2026-11-28)

First test release: the Battle.net house, a GNOME window and a tray icon.
