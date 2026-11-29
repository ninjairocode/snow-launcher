//! What `snowd` does around suspend and resume.
//!
//! On resume it waits for the network and then, after every suspend,
//! closes and reopens Battle.net: it often keeps a dead connection
//! otherwise. Never under a game (whose dead connection the continuous
//! watch in `connections.rs` reports), never if Battle.net was closed, and
//! at most [`RESTART_LIMIT`] times in [`RESTART_WINDOW`]. The decision is
//! `snowlauncher_core::sleep::resume_action`; the house is reached through
//! [`ResumeHouse`].

use std::future::Future;
use std::time::Duration;

use snowlauncher_core::desktop::{Notification, Notifier};
use snowlauncher_core::network::NetworkMonitor;
use snowlauncher_core::sleep::{
    AfterResume, RESTART_LIMIT, RESTART_WINDOW, RestartLimit, ResumeAction, SleepEvent,
    resume_action,
};
use tokio::time::Instant;
use tracing::{info, warn};

use crate::SleepHandler;

/// The house as seen right after a resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HouseNow {
    /// `[sleep] restart_battlenet_after_resume`, read again each time so
    /// the switch in the window applies without restarting `snowd`.
    pub enabled: bool,
    pub battlenet_running: bool,
    /// Games, or Windows programs that could be games, by name.
    pub games: Vec<String>,
}

/// The house, for the restart after a resume (a fake in tests).
pub trait ResumeHouse {
    fn look(&mut self) -> impl Future<Output = HouseNow> + Send;
    /// Closes and reopens Battle.net; the error says why it did not.
    fn restart(&mut self) -> impl Future<Output = Result<(), String>> + Send;
}

/// Outcome of waiting for the network after resume.
#[derive(Debug)]
pub enum NetworkWait {
    Online {
        after: Duration,
    },
    TimedOut,
    /// The network state could not be checked (e.g. no NetworkManager).
    Unavailable(anyhow::Error),
}

/// Waits up to `timeout` for the network to come back.
pub async fn wait_for_network<N: NetworkMonitor>(
    network: &mut N,
    timeout: Duration,
) -> NetworkWait {
    let start = Instant::now();
    match tokio::time::timeout(timeout, network.wait_online()).await {
        Ok(Ok(())) => NetworkWait::Online {
            after: start.elapsed(),
        },
        Ok(Err(error)) => NetworkWait::Unavailable(error.into()),
        Err(_elapsed) => NetworkWait::TimedOut,
    }
}

/// Handles sleep events: on resume, waits for the network and restarts
/// Battle.net (see the module docs).
pub struct ResumeWatcher<N, H, M> {
    pub network: N,
    pub network_timeout: Duration,
    pub house: H,
    pub notifier: M,
    pub limit: RestartLimit,
}

impl<N, H, M> ResumeWatcher<N, H, M>
where
    N: NetworkMonitor + Send,
    H: ResumeHouse + Send,
    M: Notifier + Send,
{
    async fn tell(&mut self, body: String) {
        let notification = Notification {
            summary: "Snow Launcher".to_owned(),
            body,
            urgent: false,
        };
        if let Err(error) = self.notifier.notify(&notification).await {
            warn!(%error, "could not show a notification");
        }
    }

    async fn resumed(&mut self) {
        info!("system woke up, waiting for the network");
        let network_back = match wait_for_network(&mut self.network, self.network_timeout).await {
            NetworkWait::Online { after } => {
                info!(after_ms = after.as_millis(), "network is back");
                Some(true)
            }
            NetworkWait::TimedOut => {
                warn!(
                    timeout_s = self.network_timeout.as_secs(),
                    "network did not come back in time"
                );
                Some(false)
            }
            NetworkWait::Unavailable(error) => {
                warn!(error = format!("{error:#}"), "could not check the network");
                None
            }
        };
        let now = self.house.look().await;
        let state = AfterResume {
            enabled: now.enabled,
            battlenet_running: now.battlenet_running,
            games: now.games,
            network_back,
        };
        match resume_action(&state, &mut self.limit, std::time::Instant::now()) {
            ResumeAction::Nothing => {}
            ResumeAction::GameRunning(games) => {
                info!(?games, "a game runs: Battle.net is left as it is");
            }
            ResumeAction::NoNetwork => {
                warn!("Battle.net not restarted: no network");
                self.tell(
                    "Battle.net was not restarted after sleep: the network did not come back. \
                     Restart it from the tray once you are online."
                        .to_owned(),
                )
                .await;
            }
            ResumeAction::TooMany => {
                warn!("Battle.net not restarted: too many automatic restarts");
                self.tell(format!(
                    "Battle.net was not restarted after sleep: it already was {RESTART_LIMIT} \
                     times in the last {} minutes. Restart it from the tray if needed.",
                    RESTART_WINDOW.as_secs() / 60
                ))
                .await;
            }
            ResumeAction::Restart => {
                info!("restarting Battle.net after sleep");
                match self.house.restart().await {
                    Ok(()) => {
                        info!("Battle.net restarted after sleep");
                        self.tell("Battle.net restarted after sleep.".to_owned())
                            .await;
                    }
                    Err(problem) => {
                        warn!(%problem, "Battle.net not restarted after sleep");
                        self.tell(format!(
                            "Could not restart Battle.net after sleep: {problem}"
                        ))
                        .await;
                    }
                }
            }
        }
    }
}

impl<N, H, M> SleepHandler for ResumeWatcher<N, H, M>
where
    N: NetworkMonitor + Send,
    H: ResumeHouse + Send,
    M: Notifier + Send,
{
    async fn handle(&mut self, event: SleepEvent) {
        match event {
            SleepEvent::Suspending => info!("system is going to sleep"),
            SleepEvent::Resumed => self.resumed().await,
        }
    }
}

/// The real house: Snow's own, through the wine crate.
pub struct WineResumeHouse {
    pub config_path: Option<std::path::PathBuf>,
}

impl ResumeHouse for WineResumeHouse {
    fn look(&mut self) -> impl Future<Output = HouseNow> + Send {
        let config_path = self.config_path.clone();
        async move {
            let enabled = config_path
                .and_then(|path| {
                    snowlauncher_wine::config_file::read_config(&path)
                        .ok()
                        .flatten()
                })
                .is_none_or(|loaded| loaded.config.sleep.restart_battlenet_after_resume);
            let looked = tokio::task::spawn_blocking(|| {
                use snowlauncher_core::process::QuitDecision;
                use snowlauncher_wine::house::{open_house, quit_check};
                // No house (or not readable): nothing to restart.
                let Ok((house, _)) = open_house() else {
                    return (false, Vec::new());
                };
                match quit_check(&house.prefix) {
                    Ok(QuitDecision::Quit) => (true, Vec::new()),
                    Ok(QuitDecision::ProgramsRunning(names)) => (true, names),
                    Ok(QuitDecision::NotRunning) | Err(_) => (false, Vec::new()),
                }
            })
            .await;
            let (battlenet_running, games) = looked.unwrap_or((false, Vec::new()));
            HouseNow {
                enabled,
                battlenet_running,
                games,
            }
        }
    }

    async fn restart(&mut self) -> Result<(), String> {
        tokio::task::spawn_blocking(restart_house)
            .await
            .map_err(|error| error.to_string())?
    }
}

/// Closes and reopens Battle.net in Snow's house; also the tray's
/// "Restart Battle.net".
pub fn restart_house() -> Result<(), String> {
    use snowlauncher_wine::house::{RestartOutcome, open_house, restart_battlenet};
    let (_, runner) = open_house().map_err(|error| error.to_string())?;
    match restart_battlenet(&runner).map_err(|error| error.to_string())? {
        RestartOutcome::Restarted { closed_by, .. } => {
            info!(?closed_by, "Battle.net closed and opened again");
            Ok(())
        }
        RestartOutcome::ProgramsRunning(names) => Err(format!(
            "Battle.net stays open while {} runs. Close it first.",
            names.join(", ")
        )),
        RestartOutcome::StillRunning(names) => Err(format!(
            "Battle.net did not close (still running: {}). Try `snowctl house quit --force`.",
            names.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;

    /// Comes online after a fixed delay (in Tokio's virtual time).
    struct OnlineAfter(Duration);

    impl NetworkMonitor for OnlineAfter {
        type Error = std::io::Error;

        fn wait_online(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
            let delay = self.0;
            async move {
                tokio::time::sleep(delay).await;
                Ok(())
            }
        }

        fn is_online(&mut self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
            std::future::ready(Ok(true))
        }
    }

    struct Broken;

    impl NetworkMonitor for Broken {
        type Error = std::io::Error;

        fn wait_online(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
            std::future::ready(Err(std::io::Error::other("no NetworkManager")))
        }

        fn is_online(&mut self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
            std::future::ready(Err(std::io::Error::other("no NetworkManager")))
        }
    }

    const TIMEOUT: Duration = Duration::from_secs(60);

    // `start_paused` runs on virtual time: sleeps finish instantly, but
    // durations are measured as if they had really passed.

    #[tokio::test(start_paused = true)]
    async fn reports_how_long_the_network_took() {
        let mut network = OnlineAfter(Duration::from_secs(5));
        let result = wait_for_network(&mut network, TIMEOUT).await;
        assert!(matches!(result, NetworkWait::Online { after } if after == Duration::from_secs(5)));
    }

    #[tokio::test(start_paused = true)]
    async fn already_online_returns_immediately() {
        let mut network = OnlineAfter(Duration::ZERO);
        let result = wait_for_network(&mut network, TIMEOUT).await;
        assert!(matches!(result, NetworkWait::Online { after } if after == Duration::ZERO));
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_after_timeout() {
        let mut network = OnlineAfter(Duration::from_secs(3600));
        let result = wait_for_network(&mut network, TIMEOUT).await;
        assert!(matches!(result, NetworkWait::TimedOut));
    }

    #[tokio::test]
    async fn reports_monitor_errors() {
        let result = wait_for_network(&mut Broken, TIMEOUT).await;
        assert!(matches!(result, NetworkWait::Unavailable(_)));
    }

    /// A house that answers `look` with a fixed state and counts restarts.
    struct FakeHouse {
        now: HouseNow,
        restarts: usize,
        fails: bool,
    }

    impl ResumeHouse for FakeHouse {
        fn look(&mut self) -> impl Future<Output = HouseNow> + Send {
            std::future::ready(self.now.clone())
        }

        fn restart(&mut self) -> impl Future<Output = Result<(), String>> + Send {
            self.restarts += 1;
            std::future::ready(if self.fails {
                Err("stuck".to_owned())
            } else {
                Ok(())
            })
        }
    }

    #[derive(Default)]
    struct Told(Vec<String>);

    impl Notifier for Told {
        type Error = std::io::Error;

        fn notify(
            &mut self,
            notification: &Notification,
        ) -> impl Future<Output = Result<(), Self::Error>> + Send {
            self.0.push(notification.body.clone());
            std::future::ready(Ok(()))
        }
    }

    fn watcher<N>(network: N, now: HouseNow) -> ResumeWatcher<N, FakeHouse, Told> {
        ResumeWatcher {
            network,
            network_timeout: TIMEOUT,
            house: FakeHouse {
                now,
                restarts: 0,
                fails: false,
            },
            notifier: Told::default(),
            limit: RestartLimit::default(),
        }
    }

    fn open() -> HouseNow {
        HouseNow {
            enabled: true,
            battlenet_running: true,
            games: Vec::new(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn restarts_battlenet_after_every_resume_up_to_the_limit() {
        let mut watcher = watcher(OnlineAfter(Duration::from_secs(2)), open());
        watcher.handle(SleepEvent::Suspending).await;
        assert_eq!(watcher.house.restarts, 0);
        for _ in 0..RESTART_LIMIT {
            watcher.handle(SleepEvent::Resumed).await;
        }
        assert_eq!(watcher.house.restarts, RESTART_LIMIT);
        assert!(
            watcher
                .notifier
                .0
                .iter()
                .all(|told| told.contains("restarted"))
        );
        // One more right away: left alone, and the user is told why.
        watcher.handle(SleepEvent::Resumed).await;
        assert_eq!(watcher.house.restarts, RESTART_LIMIT);
        assert!(
            watcher
                .notifier
                .0
                .last()
                .unwrap()
                .contains("already was 3 times")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn never_restarts_under_a_game_or_a_closed_or_disabled_battlenet() {
        let cases = [
            HouseNow {
                games: vec!["World of Warcraft".to_owned()],
                ..open()
            },
            HouseNow {
                battlenet_running: false,
                ..open()
            },
            HouseNow {
                enabled: false,
                ..open()
            },
        ];
        for now in cases {
            let mut watcher = watcher(OnlineAfter(Duration::ZERO), now);
            watcher.handle(SleepEvent::Resumed).await;
            assert_eq!(watcher.house.restarts, 0);
            assert!(watcher.notifier.0.is_empty());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn without_network_it_waits_then_tells_the_user() {
        let mut watcher = watcher(OnlineAfter(Duration::from_secs(3600)), open());
        watcher.handle(SleepEvent::Resumed).await;
        assert_eq!(watcher.house.restarts, 0);
        assert!(watcher.notifier.0[0].contains("network did not come back"));
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_network_still_restarts_and_failures_are_told() {
        let mut watcher = watcher(Broken, open());
        watcher.house.fails = true;
        watcher.handle(SleepEvent::Resumed).await;
        assert_eq!(watcher.house.restarts, 1);
        assert!(watcher.notifier.0[0].contains("Could not restart Battle.net after sleep: stuck"));
    }
}
