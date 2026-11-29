//! System suspend and resume.
//!
//! After the machine wakes up, Battle.net often keeps a dead connection
//! (seen by the maintainer after a 45-minute suspend). So after every
//! suspend, with the network back, the daemon closes and reopens it, as
//! long as no game runs ([`resume_action`]); [`RestartLimit`] keeps that
//! from ever looping.

use std::collections::VecDeque;
use std::future::Future;
use std::time::{Duration, Instant};

use crate::config::SleepConfig;

/// A change in the system's sleep state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepEvent {
    /// The system is about to suspend or hibernate.
    Suspending,
    /// The system has just woken up.
    Resumed,
}

impl SleepEvent {
    /// Converts the argument of logind's `PrepareForSleep(start)` signal:
    /// `true` before sleeping, `false` after waking up.
    pub fn from_prepare_for_sleep(start: bool) -> Self {
        if start {
            Self::Suspending
        } else {
            Self::Resumed
        }
    }
}

/// Source of sleep events. The real implementation listens to logind over
/// D-Bus; tests use a scripted list of events.
pub trait SleepMonitor {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Waits for the next event. `Ok(None)` means the source is gone
    /// (for example, the D-Bus connection was closed) and no more events
    /// will arrive.
    ///
    /// Written as `-> impl Future` rather than `async fn` so implementations
    /// are required to return a `Send` future, usable from any Tokio task.
    fn next_event(
        &mut self,
    ) -> impl Future<Output = Result<Option<SleepEvent>, Self::Error>> + Send;
}

/// At most this many automatic restarts of Battle.net...
pub const RESTART_LIMIT: usize = 3;
/// ...within this window (the project's rule, like `snowd`'s own unit).
pub const RESTART_WINDOW: Duration = Duration::from_secs(10 * 60);

/// Counts automatic restarts, so that nothing automatic can loop (a bug,
/// a Battle.net that fails to start, a lid opened and closed again and
/// again). The user's own restarts (tray) are not counted.
#[derive(Debug, Clone)]
pub struct RestartLimit {
    max: usize,
    window: Duration,
    recent: VecDeque<Instant>,
}

impl Default for RestartLimit {
    fn default() -> Self {
        Self::new(RESTART_LIMIT, RESTART_WINDOW)
    }
}

impl RestartLimit {
    pub fn new(max: usize, window: Duration) -> Self {
        Self {
            max,
            window,
            recent: VecDeque::new(),
        }
    }

    /// Whether one more restart may happen at `now`; if so, it is counted.
    pub fn allow(&mut self, now: Instant) -> bool {
        while self
            .recent
            .front()
            .is_some_and(|&at| now.saturating_duration_since(at) >= self.window)
        {
            self.recent.pop_front();
        }
        if self.recent.len() >= self.max {
            return false;
        }
        self.recent.push_back(now);
        true
    }
}

/// What the house looks like once the machine is awake again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfterResume {
    /// `[sleep] restart_battlenet_after_resume`.
    pub enabled: bool,
    /// Battle.net runs in the house. A program running now was running
    /// before the suspend, so nothing needs recording before sleeping
    /// (Snow takes no lock that would hold the suspend back).
    pub battlenet_running: bool,
    /// Games, or Windows programs that could be games, by name.
    pub games: Vec<String>,
    /// The network came back (`None`: unknown, e.g. no NetworkManager).
    pub network_back: Option<bool>,
}

/// What to do about Battle.net after a resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeAction {
    /// The option is off, or Battle.net was not open: nothing to do.
    Nothing,
    /// Close and reopen Battle.net (counted against the limit).
    Restart,
    /// A game runs: it is never closed. Its connection watch warns if the
    /// connection died.
    GameRunning(Vec<String>),
    /// The network did not come back: reopening would not help. The user
    /// is told.
    NoNetwork,
    /// Too many automatic restarts lately: left alone, the user is told.
    TooMany,
}

/// Decides [`ResumeAction`]. An unknown network state does not hold the
/// restart back: Battle.net reconnects once it can. Counts the restart in
/// `limit` only when it returns [`ResumeAction::Restart`].
pub fn resume_action(state: &AfterResume, limit: &mut RestartLimit, now: Instant) -> ResumeAction {
    if !state.enabled || !state.battlenet_running {
        ResumeAction::Nothing
    } else if !state.games.is_empty() {
        ResumeAction::GameRunning(state.games.clone())
    } else if state.network_back == Some(false) {
        ResumeAction::NoNetwork
    } else if !limit.allow(now) {
        ResumeAction::TooMany
    } else {
        ResumeAction::Restart
    }
}

/// Whether automatic suspend must be blocked right now.
pub fn should_inhibit_suspend(games_running: bool, config: &SleepConfig) -> bool {
    games_running && !config.allow_suspend_while_playing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inhibits_only_while_playing_and_not_allowed() {
        let default = SleepConfig::default();
        let allowed = SleepConfig {
            allow_suspend_while_playing: true,
            ..SleepConfig::default()
        };
        assert!(should_inhibit_suspend(true, &default));
        assert!(!should_inhibit_suspend(false, &default));
        assert!(!should_inhibit_suspend(true, &allowed));
        assert!(!should_inhibit_suspend(false, &allowed));
    }

    fn awake() -> AfterResume {
        AfterResume {
            enabled: true,
            battlenet_running: true,
            games: Vec::new(),
            network_back: Some(true),
        }
    }

    #[test]
    fn restarts_battlenet_after_every_resume() {
        let now = Instant::now();
        let mut limit = RestartLimit::default();
        assert_eq!(
            resume_action(&awake(), &mut limit, now),
            ResumeAction::Restart
        );
        // Network state unknown (no NetworkManager): still restarted.
        let unknown = AfterResume {
            network_back: None,
            ..awake()
        };
        assert_eq!(
            resume_action(&unknown, &mut limit, now),
            ResumeAction::Restart
        );
    }

    #[test]
    fn leaves_battlenet_alone_when_it_should() {
        let now = Instant::now();
        let mut limit = RestartLimit::default();
        let off = AfterResume {
            enabled: false,
            ..awake()
        };
        let closed = AfterResume {
            battlenet_running: false,
            ..awake()
        };
        let playing = AfterResume {
            games: vec!["World of Warcraft".to_owned()],
            ..awake()
        };
        let offline = AfterResume {
            network_back: Some(false),
            ..awake()
        };
        assert_eq!(resume_action(&off, &mut limit, now), ResumeAction::Nothing);
        assert_eq!(
            resume_action(&closed, &mut limit, now),
            ResumeAction::Nothing
        );
        assert_eq!(
            resume_action(&playing, &mut limit, now),
            ResumeAction::GameRunning(vec!["World of Warcraft".to_owned()])
        );
        assert_eq!(
            resume_action(&offline, &mut limit, now),
            ResumeAction::NoNetwork
        );
        // None of these used up a restart.
        for _ in 0..RESTART_LIMIT {
            assert_eq!(
                resume_action(&awake(), &mut limit, now),
                ResumeAction::Restart
            );
        }
    }

    #[test]
    fn at_most_three_automatic_restarts_in_ten_minutes() {
        let start = Instant::now();
        let at = |minutes: u64| start + Duration::from_secs(minutes * 60);
        let mut limit = RestartLimit::default();
        assert!(limit.allow(at(0)));
        assert!(limit.allow(at(1)));
        assert!(limit.allow(at(2)));
        assert!(!limit.allow(at(3)));
        assert_eq!(
            resume_action(&awake(), &mut limit, at(9)),
            ResumeAction::TooMany
        );
        // Ten minutes after the first one, room for one more.
        assert!(limit.allow(at(10)));
        assert!(!limit.allow(at(10)));
        assert!(limit.allow(at(11)));
    }
}
