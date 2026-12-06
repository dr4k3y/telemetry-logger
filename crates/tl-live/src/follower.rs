//! Follows the running game: attaches to it, notices when it exits and
//! feeds the session, the run progress and completed runs to the
//! [`DeltaTracker`].

use crate::delta::DeltaTracker;
use crate::source::LiveSource;

/// How often the game is checked to be still running.
const ALIVE_EVERY_S: f64 = 1.0;

/// What happened during one poll, for the app to log or act on.
#[derive(Debug, Clone, PartialEq)]
pub enum FollowEvent {
    /// A game was found running.
    Attached { game: &'static str },
    /// The followed game exited.
    Exited { game: &'static str },
    /// A new session began; `stage` is its stage key, if known.
    Session { stage: Option<String> },
    /// A run was completed. `reference` is the reference time before it.
    Completed {
        time: f64,
        reference: Option<f64>,
        new_best: bool,
    },
}

/// Attaches to one of the games and keeps the delta tracker up to date.
pub struct LiveFollower {
    sources: Vec<Box<dyn LiveSource>>,
    active: Option<usize>,
    attach_every_s: f64,
    next_attach: f64,
    next_alive: f64,
    session: Option<u64>,
    driving: bool,
    /// Time of the current run from the last poll.
    run_time: Option<f64>,
    tracker: DeltaTracker,
}

impl LiveFollower {
    /// `attach_every_s`: how often to look for a game while none runs.
    pub fn new(sources: Vec<Box<dyn LiveSource>>, attach_every_s: f64) -> Self {
        Self {
            sources,
            active: None,
            attach_every_s,
            next_attach: 0.0,
            next_alive: 0.0,
            session: None,
            driving: false,
            run_time: None,
            tracker: DeltaTracker::new(),
        }
    }

    /// Poll the game; `now` is a monotonic time in seconds. Calls `event` for each thing that happened, in order.
    pub fn poll(&mut self, now: f64, mut event: impl FnMut(FollowEvent)) {
        let Some(i) = self.active else {
            self.driving = false;
            self.run_time = None;
            if now < self.next_attach {
                return;
            }
            self.next_attach = now + self.attach_every_s;
            for (i, s) in self.sources.iter_mut().enumerate() {
                if let Ok(true) = s.attach() {
                    event(FollowEvent::Attached { game: s.game_id() });
                    self.active = Some(i);
                    self.next_alive = now + ALIVE_EVERY_S;
                    break;
                }
            }
            return;
        };
        let source = &mut self.sources[i];
        if now >= self.next_alive {
            self.next_alive = now + ALIVE_EVERY_S;
            if !source.alive() {
                event(FollowEvent::Exited {
                    game: source.game_id(),
                });
                source.detach();
                self.active = None;
                self.driving = false;
                self.run_time = None;
                return;
            }
        }
        let state = source.poll(now);
        if state.driving && !self.driving {
            // The overlay appears again (after a menu, pause or restart):
            // show nothing of the previous run.
            self.tracker.clear_view();
        }
        self.driving = state.driving;
        if let Some(key) = state.session_key
            && self.session != Some(key)
        {
            self.session = Some(key);
            let game = source.game_id();
            let stage = source
                .track()
                .and_then(|t| tl_analysis::stage_key_of(game, &t));
            event(FollowEvent::Session {
                stage: stage.clone(),
            });
            self.tracker.session(key, stage);
        }
        if let Some(c) = state.completed {
            let reference = self.tracker.reference().map(|(r, _)| r.total());
            let v = *self.tracker.complete(&c);
            event(FollowEvent::Completed {
                time: c.time,
                reference,
                new_best: v.new_best,
            });
        }
        self.run_time = state.run.and_then(|p| p.time);
        if let Some(p) = state.run {
            self.tracker.update(&p);
        }
    }

    /// Game id of the active source.
    pub fn game(&self) -> Option<&'static str> {
        self.active.map(|i| self.sources[i].game_id())
    }

    /// The source of the followed game, for reading its raw pages
    /// ([`crate::LiveValues::update`]). `None` while no game is followed.
    pub fn source_mut(&mut self) -> Option<&mut dyn LiveSource> {
        let i = self.active?;
        Some(self.sources[i].as_mut())
    }

    /// A game is being followed.
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The player is driving in the followed game.
    pub fn driving(&self) -> bool {
        self.driving
    }

    /// Time of the current run in seconds, from the last poll. `None` when
    /// no game is followed or the game gave no run time.
    pub fn run_time(&self) -> Option<f64> {
        self.run_time
    }

    pub fn tracker(&self) -> &DeltaTracker {
        &self.tracker
    }

    pub fn tracker_mut(&mut self) -> &mut DeltaTracker {
        &mut self.tracker
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::source::{Completed, LiveState, RunProgress};

    /// What the fake game reports; the test changes it between polls.
    #[derive(Default)]
    struct Script {
        running: bool,
        alive: bool,
        state: LiveState,
        track: Option<String>,
    }

    type Shared = Arc<Mutex<Script>>;

    struct Fake {
        script: Shared,
        attached: bool,
    }

    impl LiveSource for Fake {
        fn game_id(&self) -> &'static str {
            "acr"
        }

        fn attach(&mut self) -> io::Result<bool> {
            self.attached = self.script.lock().unwrap().running;
            Ok(self.attached)
        }

        fn detach(&mut self) {
            self.attached = false;
        }

        fn is_attached(&self) -> bool {
            self.attached
        }

        fn alive(&mut self) -> bool {
            self.script.lock().unwrap().alive
        }

        fn poll(&mut self, _now: f64) -> LiveState {
            self.script.lock().unwrap().state
        }

        fn track(&mut self) -> Option<String> {
            self.script.lock().unwrap().track.clone()
        }
    }

    /// A follower with one fake game, not running yet.
    fn setup() -> (LiveFollower, Shared) {
        let script = Shared::default();
        let source = Fake {
            script: script.clone(),
            attached: false,
        };
        let follower = LiveFollower::new(vec![Box::new(source)], 2.0);
        (follower, script)
    }

    fn events(f: &mut LiveFollower, now: f64) -> Vec<FollowEvent> {
        let mut out = Vec::new();
        f.poll(now, |e| out.push(e));
        out
    }

    #[test]
    fn no_attach_before_the_next_attempt() {
        let (mut f, script) = setup();
        assert!(events(&mut f, 0.0).is_empty(), "not running yet");
        assert!(f.source_mut().is_none());
        script.lock().unwrap().running = true;
        assert!(events(&mut f, 1.9).is_empty(), "throttled");
        assert!(!f.is_active());
        assert_eq!(
            events(&mut f, 2.0),
            vec![FollowEvent::Attached { game: "acr" }]
        );
        assert!(f.is_active());
        assert_eq!(f.game(), Some("acr"));
        assert_eq!(f.source_mut().map(|s| s.game_id()), Some("acr"));
    }

    #[test]
    fn exit_is_noticed_once_a_second_later() {
        let (mut f, script) = setup();
        {
            let mut s = script.lock().unwrap();
            s.running = true;
            s.alive = true;
        }
        assert_eq!(
            events(&mut f, 0.0),
            vec![FollowEvent::Attached { game: "acr" }]
        );
        assert!(events(&mut f, 0.5).is_empty());
        script.lock().unwrap().alive = false;
        assert!(events(&mut f, 0.9).is_empty(), "alive check not due yet");
        assert_eq!(
            events(&mut f, 1.0),
            vec![FollowEvent::Exited { game: "acr" }]
        );
        assert!(!f.is_active());
        assert_eq!(f.game(), None);
        assert!(!f.driving());
    }

    #[test]
    fn a_new_session_is_reported_once() {
        let (mut f, script) = setup();
        {
            let mut s = script.lock().unwrap();
            s.running = true;
            s.alive = true;
            s.track = Some("Spa".into());
            s.state.session_key = Some(7);
        }
        events(&mut f, 0.0);
        let stage = tl_analysis::stage_key_of("acr", "Spa");
        assert!(stage.is_some());
        assert_eq!(
            events(&mut f, 0.1),
            vec![FollowEvent::Session {
                stage: stage.clone()
            }]
        );
        assert!(events(&mut f, 0.2).is_empty(), "same key");
    }

    #[test]
    fn a_completed_run_reports_no_reference_the_first_time() {
        let (mut f, script) = setup();
        {
            let mut s = script.lock().unwrap();
            s.running = true;
            s.alive = true;
            s.state.session_key = Some(7);
            s.state.completed = Some(Completed { id: 1, time: 100.0 });
        }
        events(&mut f, 0.0);
        assert_eq!(
            events(&mut f, 0.1),
            vec![
                FollowEvent::Session { stage: None },
                FollowEvent::Completed {
                    time: 100.0,
                    reference: None,
                    new_best: false,
                },
            ]
        );
        // Reported once: the source clears it after the poll that saw it.
        script.lock().unwrap().state.completed = None;
        script.lock().unwrap().state.run = Some(RunProgress {
            id: 2,
            time: Some(1.0),
            dist: 10.0,
        });
        assert!(events(&mut f, 0.2).is_empty());
    }
}
