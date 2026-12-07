//! Game-neutral live timing for the in-game overlay.
//!
//! Each game crate implements [`LiveSource`]: it reads a few values from the
//! game's shared memory and tells where the current run (stage attempt, lap)
//! is: its time and its distance on the same axis as
//! [`tl_analysis::Run::x_dist`]. [`DeltaTracker`] turns that into the time
//! delta against the fastest known run ([`RefLap`]): the best run of the
//! session or one from a saved recording, whichever is faster.
//! [`LiveValues`] reads the raw pages that overlay widgets need and answers
//! `tl_widgets::Values` for them. [`LiveFollower`] attaches to the games, watches for exit and feeds the
//! tracker.

pub mod delta;
pub mod follower;
pub mod reference;
pub mod source;
pub mod values;

pub use delta::{DeltaTracker, SavedRef};
pub use follower::{FollowEvent, LiveFollower};
pub use reference::{RefLap, best_finished_run};
pub use source::{Completed, LiveSource, LiveState, RunProgress};
pub use tl_widgets::delta::{DeltaValues, RefSource};
pub use values::{LiveValues, TimingSnapshot, WidgetValues};

#[cfg(test)]
mod test_util;
