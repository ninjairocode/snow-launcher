//! Closing the house when Battle.net does not close by itself (O15: a
//! stuck session ignored the close request and left Wine hanging).
//!
//! Gradual, as the project's rules ask: a normal close request, then
//! `wineserver`'s SIGTERM, then SIGKILL, each followed by a wait. Before
//! every step the house is checked again for games (or Windows programs
//! that could be games): if one shows up, it stops right there. Done means
//! the whole house is empty, `wineserver` included.
//!
//! Last resort, the house's processes are signalled one by one (SIGTERM,
//! then SIGKILL), found by their `WINEPREFIX` like everywhere else. Needed
//! when the house lost its `wineserver` (seen after a suspend: Battle.net
//! and Wine's services kept running, orphaned). Without a server the steps
//! that go through it are skipped: they cannot reach the orphans, and the
//! close request would even start a second, empty Wine in the house.
//!
//! Pure: the house is reached through [`HouseControl`].

use std::time::Duration;

/// One step of the shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ForceStep {
    /// Wine's `taskkill` without `/f`: a normal close request (E10).
    Request,
    /// `wineserver -k15`: SIGTERM to the house's processes.
    Terminate,
    /// `wineserver -k`: SIGKILL to the house's processes.
    Kill,
    /// SIGTERM to each of the house's processes, directly.
    TerminateProcesses,
    /// SIGKILL to each of the house's processes, directly.
    KillProcesses,
}

impl ForceStep {
    /// The signal `wineserver -k` sends, if this step uses it.
    pub fn wineserver_signal(self) -> Option<u8> {
        match self {
            ForceStep::Terminate => Some(15),
            ForceStep::Kill => Some(9),
            ForceStep::Request | ForceStep::TerminateProcesses | ForceStep::KillProcesses => None,
        }
    }

    /// The signal sent to each process directly, if this step does that.
    pub fn process_signal(self) -> Option<&'static str> {
        match self {
            ForceStep::TerminateProcesses => Some("TERM"),
            ForceStep::KillProcesses => Some("KILL"),
            ForceStep::Request | ForceStep::Terminate | ForceStep::Kill => None,
        }
    }

    /// What the step does, for `--dry-run` and messages.
    pub fn describe(self) -> &'static str {
        match self {
            ForceStep::Request => "ask Battle.net to close (taskkill without /f)",
            ForceStep::Terminate => "SIGTERM through wineserver -k15",
            ForceStep::Kill => "SIGKILL through wineserver -k",
            ForceStep::TerminateProcesses => "SIGTERM to each of the house's processes",
            ForceStep::KillProcesses => "SIGKILL to each of the house's processes",
        }
    }

    /// How the house emptied, when this step did it.
    pub fn emptied_by(self) -> &'static str {
        match self {
            ForceStep::Request => "closed normally",
            ForceStep::Terminate => "ended with SIGTERM through wineserver",
            ForceStep::Kill => "ended with SIGKILL through wineserver",
            ForceStep::TerminateProcesses => "ended with SIGTERM to each process",
            ForceStep::KillProcesses => "ended with SIGKILL to each process",
        }
    }

    /// Whether the step works through the house's `wineserver` (it cannot
    /// do anything for a house that lost it).
    pub fn needs_server(self) -> bool {
        matches!(
            self,
            ForceStep::Request | ForceStep::Terminate | ForceStep::Kill
        )
    }
}

/// How long Battle.net gets to answer the close request. A healthy one
/// leaves in about a second (E10); one still there after this ignored the
/// request (seen after a suspend), and waiting longer would not help.
pub const REQUEST_ANSWER: Duration = Duration::from_secs(10);

/// The steps, in order, and how long to wait after each for the house to
/// empty. After a normal close the Agent and the launchers take ~20 s to
/// leave (O13); that wait only happens if Battle.net answered the request
/// (see [`REQUEST_ANSWER`]).
pub const FORCE_STEPS: [(ForceStep, Duration); 5] = [
    (ForceStep::Request, Duration::from_secs(30)),
    (ForceStep::Terminate, Duration::from_secs(10)),
    (ForceStep::Kill, Duration::from_secs(10)),
    (ForceStep::TerminateProcesses, Duration::from_secs(10)),
    (ForceStep::KillProcesses, Duration::from_secs(5)),
];

/// The house, as the shutdown sees it.
pub trait HouseControl {
    type Error;

    /// Games, or Windows programs that could be games, running in the
    /// house, by name. Empty means it is safe to go on.
    fn blocking_programs(&mut self) -> Result<Vec<String>, Self::Error>;

    /// Everything still running in the house, by name.
    fn running(&mut self) -> Result<Vec<String>, Self::Error>;

    /// Whether the house's `wineserver` runs.
    fn server_running(&mut self) -> Result<bool, Self::Error>;

    fn apply(&mut self, step: ForceStep) -> Result<(), Self::Error>;

    /// Waits up to `limit` for the house to be empty; `true` if it is.
    fn wait_empty(&mut self, limit: Duration) -> Result<bool, Self::Error>;

    /// Waits up to `limit` for Battle.net itself to be gone; `true` if it
    /// is.
    fn wait_battlenet_gone(&mut self, limit: Duration) -> Result<bool, Self::Error>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForceOutcome {
    /// Nothing was running.
    AlreadyEmpty,
    /// Stopped: these programs run in the house.
    ProgramsRunning(Vec<String>),
    /// The house emptied after this step.
    Emptied(ForceStep),
    /// Even SIGKILL left these running.
    StillRunning(Vec<String>),
}

/// Empties the house step by step (see the module docs).
pub fn force_quit<C: HouseControl>(house: &mut C) -> Result<ForceOutcome, C::Error> {
    if house.running()?.is_empty() {
        return Ok(ForceOutcome::AlreadyEmpty);
    }
    for (step, wait) in FORCE_STEPS {
        // Asked at every step: the server may go away along the way.
        if step.needs_server() && !house.server_running()? {
            continue;
        }
        let blocking = house.blocking_programs()?;
        if !blocking.is_empty() {
            return Ok(ForceOutcome::ProgramsRunning(blocking));
        }
        house.apply(step)?;
        // An ignored close request: no point waiting for the house to empty
        // (it would take the whole wait, then go on anyway).
        if step == ForceStep::Request && !house.wait_battlenet_gone(REQUEST_ANSWER)? {
            continue;
        }
        if house.wait_empty(wait)? {
            return Ok(ForceOutcome::Emptied(step));
        }
    }
    Ok(ForceOutcome::StillRunning(house.running()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A house that empties after a given step; a game may show up, and it
    /// may have lost its server.
    struct FakeHouse {
        empties_after: Option<ForceStep>,
        game_appears_after: Option<ForceStep>,
        applied: Vec<ForceStep>,
        empty: bool,
        server: bool,
        /// Battle.net does not answer the close request (after a suspend).
        ignores_request: bool,
        /// The longest wait for the house to empty after each step.
        waited: Vec<(ForceStep, Duration)>,
    }

    impl FakeHouse {
        fn new(empties_after: Option<ForceStep>) -> Self {
            Self {
                empties_after,
                game_appears_after: None,
                applied: Vec::new(),
                empty: false,
                server: true,
                ignores_request: false,
                waited: Vec::new(),
            }
        }
    }

    impl HouseControl for FakeHouse {
        type Error = ();

        fn blocking_programs(&mut self) -> Result<Vec<String>, ()> {
            let game = self
                .game_appears_after
                .is_some_and(|after| self.applied.last() == Some(&after));
            Ok(if game {
                vec!["Wow.exe".to_owned()]
            } else {
                Vec::new()
            })
        }

        fn running(&mut self) -> Result<Vec<String>, ()> {
            Ok(if self.empty {
                Vec::new()
            } else {
                vec!["wineserver".to_owned()]
            })
        }

        fn server_running(&mut self) -> Result<bool, ()> {
            Ok(self.server)
        }

        fn apply(&mut self, step: ForceStep) -> Result<(), ()> {
            self.applied.push(step);
            Ok(())
        }

        fn wait_battlenet_gone(&mut self, _limit: Duration) -> Result<bool, ()> {
            Ok(!self.ignores_request)
        }

        fn wait_empty(&mut self, limit: Duration) -> Result<bool, ()> {
            if let Some(&step) = self.applied.last() {
                self.waited.push((step, limit));
            }
            self.empty = self
                .empties_after
                .is_some_and(|after| self.applied.last() == Some(&after));
            Ok(self.empty)
        }
    }

    #[test]
    fn a_healthy_house_closes_on_the_normal_request() {
        let mut house = FakeHouse::new(Some(ForceStep::Request));
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::Emptied(ForceStep::Request))
        );
        assert_eq!(house.applied, [ForceStep::Request]);
    }

    #[test]
    fn a_stuck_house_gets_sigterm_then_sigkill() {
        let mut house = FakeHouse::new(Some(ForceStep::Kill));
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::Emptied(ForceStep::Kill))
        );
        assert_eq!(
            house.applied,
            [ForceStep::Request, ForceStep::Terminate, ForceStep::Kill]
        );

        let mut never = FakeHouse::new(None);
        assert_eq!(
            force_quit(&mut never),
            Ok(ForceOutcome::StillRunning(vec!["wineserver".to_owned()]))
        );
        assert_eq!(never.applied, FORCE_STEPS.map(|(step, _)| step));
    }

    #[test]
    fn an_answered_request_gives_the_agent_time_to_leave() {
        let mut house = FakeHouse::new(Some(ForceStep::Request));
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::Emptied(ForceStep::Request))
        );
        assert_eq!(house.waited, [(ForceStep::Request, FORCE_STEPS[0].1)]);
    }

    #[test]
    fn an_ignored_request_moves_on_without_the_long_wait() {
        // After a suspend: Battle.net ignores the request, SIGTERM works.
        let mut house = FakeHouse::new(Some(ForceStep::Terminate));
        house.ignores_request = true;
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::Emptied(ForceStep::Terminate))
        );
        // Still gradual: the request went out first...
        assert_eq!(house.applied, [ForceStep::Request, ForceStep::Terminate]);
        // ...but the 30 s wait for the house to empty was skipped.
        assert!(
            house
                .waited
                .iter()
                .all(|(step, _)| *step != ForceStep::Request)
        );
    }

    #[test]
    fn processes_are_signalled_directly_when_the_server_cannot_reach_them() {
        let mut house = FakeHouse::new(Some(ForceStep::TerminateProcesses));
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::Emptied(ForceStep::TerminateProcesses))
        );
        assert_eq!(
            house.applied,
            [
                ForceStep::Request,
                ForceStep::Terminate,
                ForceStep::Kill,
                ForceStep::TerminateProcesses
            ]
        );
    }

    #[test]
    fn an_orphaned_house_skips_the_server_steps() {
        // Seen after a suspend: Battle.net and Wine's services running,
        // their wineserver gone.
        let mut house = FakeHouse::new(Some(ForceStep::TerminateProcesses));
        house.server = false;
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::Emptied(ForceStep::TerminateProcesses))
        );
        // No close request: it would start a second, empty Wine.
        assert_eq!(house.applied, [ForceStep::TerminateProcesses]);
    }

    #[test]
    fn a_game_also_stops_the_direct_signals() {
        let mut house = FakeHouse::new(None);
        house.server = false;
        house.game_appears_after = None;
        house.empties_after = None;
        // A game shows up after SIGTERM to each process: no SIGKILL.
        house.game_appears_after = Some(ForceStep::TerminateProcesses);
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::ProgramsRunning(vec!["Wow.exe".to_owned()]))
        );
        assert_eq!(house.applied, [ForceStep::TerminateProcesses]);
    }

    #[test]
    fn a_game_stops_the_shutdown_before_any_signal() {
        let mut house = FakeHouse::new(Some(ForceStep::Kill));
        house.game_appears_after = Some(ForceStep::Request);
        assert_eq!(
            force_quit(&mut house),
            Ok(ForceOutcome::ProgramsRunning(vec!["Wow.exe".to_owned()]))
        );
        // Only the normal request went out: no signal.
        assert_eq!(house.applied, [ForceStep::Request]);
    }

    #[test]
    fn an_empty_house_needs_nothing() {
        let mut house = FakeHouse::new(None);
        house.empty = true;
        assert_eq!(force_quit(&mut house), Ok(ForceOutcome::AlreadyEmpty));
        assert!(house.applied.is_empty());
    }

    #[test]
    fn signals_per_step() {
        let signals: Vec<Option<u8>> = FORCE_STEPS
            .iter()
            .map(|(step, _)| step.wineserver_signal())
            .collect();
        assert_eq!(signals, [None, Some(15), Some(9), None, None]);
        let direct: Vec<Option<&str>> = FORCE_STEPS
            .iter()
            .map(|(step, _)| step.process_signal())
            .collect();
        assert_eq!(direct, [None, None, None, Some("TERM"), Some("KILL")]);
    }
}
