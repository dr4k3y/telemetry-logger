use std::io;
use std::time::Duration;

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

/// A game that publishes telemetry through shared memory.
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
}
