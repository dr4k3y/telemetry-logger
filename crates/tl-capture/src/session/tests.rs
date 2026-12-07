use super::*;

// 1 tick = 1 ms in these tests.
const CFG: TrackerConfig = TrackerConfig {
    active_window: 1_000,
    menu_grace: 5_000,
    idle_timeout: 60_000,
};

/// Drives a tracker with a simulated game whose physics counter advances
/// only while `driving`.
struct Sim {
    t: SessionTracker,
    now: i64,
    counter: i64,
    phase: Phase,
    key: Option<u64>,
    driving: bool,
}

impl Sim {
    fn new() -> Self {
        Self {
            t: SessionTracker::new(CFG),
            now: 0,
            counter: 0,
            phase: Phase::Menu,
            key: None,
            driving: false,
        }
    }

    /// Advance time by `ms` in 10 ms steps; return all non-trivial decisions.
    fn run(&mut self, ms: i64) -> Vec<Decision> {
        let mut out = Vec::new();
        for _ in 0..ms / 10 {
            self.now += 10;
            if self.driving {
                self.counter += 3;
            }
            let obs = Observation {
                phase: self.phase,
                physics_counter: self.counter,
                session_key: self.key,
            };
            match self.t.update(self.now, Some(obs)) {
                Decision::Idle | Decision::Continue { .. } => {}
                d => out.push(d),
            }
        }
        out
    }

    fn drive(&mut self, key: u64) {
        self.phase = Phase::Live;
        self.key = Some(key);
        self.driving = true;
    }
}

#[test]
fn menu_and_loading_do_not_record() {
    let mut s = Sim::new();
    assert!(s.run(10_000).is_empty());
    // Live status but frozen physics (loading screen, countdown).
    s.phase = Phase::Live;
    s.key = Some(1);
    assert!(s.run(10_000).is_empty());
    // Physics running but no session loaded yet.
    s.key = None;
    s.driving = true;
    assert!(s.run(10_000).is_empty());
    assert!(!s.t.is_recording());
}

#[test]
fn starts_when_driving() {
    let mut s = Sim::new();
    s.drive(1);
    assert_eq!(s.run(100), [Decision::Start]);
    assert!(s.run(30_000).is_empty());
    assert!(s.t.is_recording());
}

#[test]
fn short_pause_keeps_the_file_open() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(5_000);
    s.phase = Phase::Paused;
    s.driving = false;
    assert!(s.run(30_000).is_empty());
    s.drive(1);
    assert!(s.run(5_000).is_empty());
    assert!(s.t.is_recording());
}

#[test]
fn long_pause_stops() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(1_000);
    s.phase = Phase::Paused;
    s.driving = false;
    assert_eq!(s.run(61_000), [Decision::Stop(StopReason::Inactive)]);
    // Resuming starts a new file.
    s.drive(1);
    assert_eq!(s.run(100), [Decision::Start]);
}

#[test]
fn back_to_menu_stops_after_grace() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(1_000);
    s.phase = Phase::Menu;
    s.driving = false;
    assert!(s.run(4_000).is_empty(), "within grace");
    assert_eq!(s.run(2_000), [Decision::Stop(StopReason::BackToMenu)]);
}

#[test]
fn menu_flicker_is_ignored() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(1_000);
    s.phase = Phase::Menu;
    s.run(500);
    s.phase = Phase::Live;
    assert!(s.run(10_000).is_empty());
    assert!(s.t.is_recording());
}

#[test]
fn new_stage_while_driving_splits() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(1_000);
    s.key = Some(2);
    assert_eq!(s.run(100), [Decision::Split]);
    assert!(s.t.is_recording());
}

#[test]
fn new_stage_after_menu_stops_then_starts() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(1_000);
    // Menu with a different stage loaded but not driving yet.
    s.phase = Phase::Menu;
    s.driving = false;
    s.key = Some(2);
    assert_eq!(s.run(100), [Decision::Stop(StopReason::SessionChanged)]);
    s.drive(2);
    assert_eq!(s.run(100), [Decision::Start]);
}

#[test]
fn game_exit_stops() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(1_000);
    assert_eq!(
        s.t.update(s.now + 10, None),
        Decision::Stop(StopReason::GameExited)
    );
    assert_eq!(s.t.update(s.now + 20, None), Decision::Idle);
}

#[test]
fn session_key_disappearing_does_not_split() {
    let mut s = Sim::new();
    s.drive(1);
    s.run(1_000);
    s.key = None;
    assert!(s.run(5_000).is_empty());
    assert!(s.t.is_recording());
}
