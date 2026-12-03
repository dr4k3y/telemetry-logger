use std::io;
use std::time::Duration;

use tl_win::HiResTimer;

/// Coarse game phase; each source maps its own status values onto it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    /// Main menu, loading, results screens: nothing to record.
    Menu = 0,
    /// Driving.
    Live = 1,
    Paused = 2,
    Replay = 3,
}

/// A shared-memory page offered by a source.
#[derive(Debug, Clone, Copy)]
pub struct PageDesc {
    pub id: u16,
    pub name: &'static str,
    pub size: usize,
    /// Minimum time between reads while recording (zero = every poll).
    pub min_interval: Duration,
    /// Record only while [`Phase::Live`] (physics, graphics); otherwise the
    /// page is recorded whenever it changes (static/session data).
    pub live_only: bool,
}

/// Cheap snapshot of the game state, taken on every poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub phase: Phase,
    /// Changes whenever the game produces a new physics step.
    pub physics_counter: i64,
    /// Identifies the loaded session (car + stage, ...). `None` when nothing
    /// is loaded. A change starts a new recording file.
    pub session_key: Option<u64>,
}

/// How the sampler waits between polls while driving (for sources that are
/// polled; see [`GameSource::wait_live`]). Tuned per game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Polling {
    /// Poll period while waiting for the next physics step.
    pub period: Duration,
    /// Sleep right after a new physics step was seen (the next one is rarely
    /// sooner, so polling fast right away only wastes wake-ups).
    pub after_step: Duration,
}

impl Polling {
    /// Delay before the next poll.
    pub fn delay(&self, new_step: bool) -> Duration {
        if new_step {
            self.after_step
        } else {
            self.period
        }
    }
}

impl Default for Polling {
    fn default() -> Self {
        Self {
            period: Duration::from_millis(1),
            after_step: Duration::from_millis(1),
        }
    }
}

/// A game that publishes telemetry through shared memory.
///
/// Everything game-specific of capturing lives behind this trait (one
/// implementation per game crate), so changing one game cannot affect another.
///
/// All methods are called from the sampler thread only. `observe` and
/// `read_if_changed` run in the hot loop and must not allocate or block.
pub trait GameSource: Send {
    /// Short identifier used in file names and metadata (e.g. `acr`).
    fn game_id(&self) -> &'static str;

    fn pages(&self) -> &'static [PageDesc];

    /// Try to connect to the game. `Ok(false)` when it is not running.
    fn attach(&mut self) -> io::Result<bool>;

    fn detach(&mut self);

    fn is_attached(&self) -> bool;

    /// Whether the game is still running (called about once per second).
    fn alive(&mut self) -> bool;

    /// Read the little state needed to drive recording. `now` is QPC.
    fn observe(&mut self, now: i64) -> Observation;

    /// Copy `page` into `buf` (exactly `size` bytes) if it changed since the
    /// last successful read; return whether data was copied.
    fn read_if_changed(&mut self, page: u16, buf: &mut [u8]) -> bool;

    /// Forget what was read before, so a new recording starts with a full
    /// copy of every page.
    fn reset_change_tracking(&mut self);

    /// Metadata for a new recording (car, track, game build, layout, ...).
    fn session_meta(&mut self) -> Vec<(String, String)>;

    /// Wait before the next poll while driving. `new_step` tells whether the
    /// last poll saw a new physics step. The default sleeps
    /// [`Polling::delay`] on the high-resolution timer; a game that signals
    /// new data (an event) overrides this to block on it instead.
    fn wait_live(&mut self, timer: &HiResTimer, polling: &Polling, new_step: bool) {
        let d = polling.delay(new_step);
        if timer.sleep(d).is_err() {
            // Never spin: fall back to the coarse system sleep.
            std::thread::sleep(d);
        }
    }
}

/// Lets the logger keep sources of different games in one list.
impl<T: GameSource + ?Sized> GameSource for Box<T> {
    fn game_id(&self) -> &'static str {
        (**self).game_id()
    }
    fn pages(&self) -> &'static [PageDesc] {
        (**self).pages()
    }
    fn attach(&mut self) -> io::Result<bool> {
        (**self).attach()
    }
    fn detach(&mut self) {
        (**self).detach();
    }
    fn is_attached(&self) -> bool {
        (**self).is_attached()
    }
    fn alive(&mut self) -> bool {
        (**self).alive()
    }
    fn observe(&mut self, now: i64) -> Observation {
        (**self).observe(now)
    }
    fn read_if_changed(&mut self, page: u16, buf: &mut [u8]) -> bool {
        (**self).read_if_changed(page, buf)
    }
    fn reset_change_tracking(&mut self) {
        (**self).reset_change_tracking();
    }
    fn session_meta(&mut self) -> Vec<(String, String)> {
        (**self).session_meta()
    }
    fn wait_live(&mut self, timer: &HiResTimer, polling: &Polling, new_step: bool) {
        (**self).wait_live(timer, polling, new_step);
    }
}
