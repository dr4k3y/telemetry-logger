//! Decides when to start, split and stop recordings.
//!
//! Pure logic (no I/O, no clock): it is fed observations with timestamps and
//! returns decisions, which keeps it easy to test with scripted sequences.

use crate::source::{Observation, Phase};

/// Timing rules, in QPC ticks.
#[derive(Debug, Clone, Copy)]
pub struct TrackerConfig {
    /// The car counts as "driving" if physics advanced within this window.
    pub active_window: i64,
    /// Stop after this long in the menu (absorbs brief menu flickers).
    pub menu_grace: i64,
    /// Stop after this long paused, in replay or with frozen physics.
    pub idle_timeout: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    GameExited,
    BackToMenu,
    Inactive,
    SessionChanged,
    Disabled,
    Shutdown,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            StopReason::GameExited => "game exited",
            StopReason::BackToMenu => "back to menu",
            StopReason::Inactive => "inactive",
            StopReason::SessionChanged => "session changed",
            StopReason::Disabled => "auto-recording disabled",
            StopReason::Shutdown => "shutdown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Not recording.
    Idle,
    /// Open a new recording.
    Start,
    /// Keep recording; `live` says whether live-only pages should be sampled.
    Continue { live: bool },
    /// Close the current recording and immediately open a new one.
    Split,
    /// Close the current recording.
    Stop(StopReason),
}

#[derive(Debug)]
pub struct SessionTracker {
    cfg: TrackerConfig,
    recording: bool,
    session_key: Option<u64>,
    last_counter: Option<i64>,
    last_advance: Option<i64>,
    inactive_since: Option<i64>,
}

impl SessionTracker {
    pub fn new(cfg: TrackerConfig) -> Self {
        Self {
            cfg,
            recording: false,
            session_key: None,
            last_counter: None,
            last_advance: None,
            inactive_since: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Feed the state at `now`; `obs` is `None` when the game is not attached.
    pub fn update(&mut self, now: i64, obs: Option<Observation>) -> Decision {
        let Some(obs) = obs else {
            self.last_counter = None;
            self.last_advance = None;
            return self.stop_if_recording(StopReason::GameExited);
        };

        if self.last_counter != Some(obs.physics_counter) {
            // The first value seen proves nothing; only a change does.
            if self.last_counter.is_some() {
                self.last_advance = Some(now);
            }
            self.last_counter = Some(obs.physics_counter);
        }
        let advancing = self
            .last_advance
            .is_some_and(|t| now - t <= self.cfg.active_window);
        let active = obs.phase == Phase::Live && advancing;

        if !self.recording {
            if active && obs.session_key.is_some() {
                self.recording = true;
                self.session_key = obs.session_key;
                self.inactive_since = None;
                return Decision::Start;
            }
            return Decision::Idle;
        }

        if obs.session_key.is_some() && obs.session_key != self.session_key {
            self.session_key = obs.session_key;
            self.inactive_since = None;
            if active {
                return Decision::Split;
            }
            self.recording = false;
            return Decision::Stop(StopReason::SessionChanged);
        }

        if active {
            self.inactive_since = None;
            return Decision::Continue { live: true };
        }

        let since = *self.inactive_since.get_or_insert(now);
        let (limit, reason) = if obs.phase == Phase::Menu {
            (self.cfg.menu_grace, StopReason::BackToMenu)
        } else {
            (self.cfg.idle_timeout, StopReason::Inactive)
        };
        if now - since >= limit {
            self.recording = false;
            return Decision::Stop(reason);
        }
        Decision::Continue {
            live: obs.phase == Phase::Live,
        }
    }

    /// Stop recording for an external reason (shutdown, user disabled auto-recording).
    pub fn stop_if_recording(&mut self, reason: StopReason) -> Decision {
        if self.recording {
            self.recording = false;
            self.inactive_since = None;
            Decision::Stop(reason)
        } else {
            Decision::Idle
        }
    }
}

#[cfg(test)]
mod tests;
