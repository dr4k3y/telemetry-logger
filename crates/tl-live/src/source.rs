//! What a game provides to the overlay.

use std::io;

/// Where the current run is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunProgress {
    /// Changes whenever a new run (stage attempt, lap) begins.
    pub id: u64,
    /// Run time in seconds since its clock started, without pauses (`None`
    /// before the start, e.g. during a countdown).
    pub time: Option<f64>,
    /// Distance since the start of the run in metres, comparable with
    /// [`tl_analysis::Run::x_dist`] of a recorded run.
    pub dist: f64,
}

/// A run that reached the finish line (rally) or completed a lap (circuit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Completed {
    /// [`RunProgress::id`] of the run.
    pub id: u64,
    /// Official run time in seconds.
    pub time: f64,
}

/// One look at the game.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LiveState {
    /// The player is driving (not in a menu, paused or watching a replay).
    pub driving: bool,
    /// Identifies the loaded session (car and stage, or track, session and
    /// car); `None` in the menu.
    pub session_key: Option<u64>,
    pub run: Option<RunProgress>,
    /// Reported once, by the poll that noticed the run was completed.
    pub completed: Option<Completed>,
}

/// A game read live for the overlay. Implemented by each game crate.
///
/// Sources only read the game's shared memory (read-only), like the capture
/// sources; `poll` is called up to ~30 times per second and must be cheap.
pub trait LiveSource: Send {
    /// Game id (`acr`), the same as in recordings.
    fn game_id(&self) -> &'static str;

    /// Try to connect to the game. `Ok(false)` when it is not running.
    fn attach(&mut self) -> io::Result<bool>;

    fn detach(&mut self);

    fn is_attached(&self) -> bool;

    /// Whether the game is still running (called about once per second).
    fn alive(&mut self) -> bool;

    /// Read the current state. `now` is a monotonic time in seconds.
    fn poll(&mut self, now: f64) -> LiveState;

    /// Track or stage name, the same value recordings store as `track`
    /// (called when the session changes).
    fn track(&mut self) -> Option<String>;

    /// Car name, the same value recordings store as `car` (called when the
    /// session changes). `None` when unknown or not provided by the game.
    fn car(&mut self) -> Option<String> {
        None
    }

    /// Copy the latest consistent copy of the page named `page` (the
    /// `Channel::page` of the game's channels, e.g. `physics`) into `buf`.
    ///
    /// `buf` is resized to the page size and its allocation is reused.
    /// Returns false when not attached, the page is unknown, or no
    /// consistent copy could be taken; `buf` must not be used then.
    ///
    /// Called only for pages a widget needs, up to ~30 times per second: it
    /// must be cheap and must not allocate once `buf` has grown.
    fn read_page(&mut self, page: &str, buf: &mut Vec<u8>) -> bool {
        let _ = (page, buf);
        false
    }
}
