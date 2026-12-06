//! Capture pipeline.
//!
//! ```text
//!  GameSource ──poll──▶ sampler thread ──FrameBlock──▶ writer thread ──▶ .tlr
//!                         ▲   (normal priority,          (background mode,
//!                         │    no allocation,              EcoQoS, zstd,
//!                         │    never blocks on I/O)        file management)
//!                         └────────── empty blocks (pool) ◀──┘
//! ```
//!
//! The sampler copies raw pages into preallocated [`block::FrameBlock`]s and
//! hands full (or ~1 s old) blocks to the writer, which turns each block into
//! one chunk. Blocks come back through a bounded pool, which is filled when
//! the first recording begins and freed while the game is detached.
//!
//! Neither the sampler nor the UI ever waits for the writer. If the writer
//! falls behind, the sampler drops frames and counts them; events, and the
//! begin and end of a recording, wait in a small queue and are sent at the
//! next flush (events that do not fit are dropped, counted and reported in
//! the status). New output settings that do not fit are kept and sent at the
//! next [`Capture::set_output`] or [`Capture::status`] call.

pub mod block;
mod capture;
pub mod events;
pub mod output;
pub mod process;
mod sampler;
pub mod session;
pub mod source;
pub mod status;
pub mod steam;
mod writer;

pub use capture::{AfterFinish, Capture, CaptureConfig};
pub use output::OutputConfig;
pub use source::{GameSource, Observation, PageDesc, Phase, Polling};
pub use status::{CaptureState, StatusSnapshot};
