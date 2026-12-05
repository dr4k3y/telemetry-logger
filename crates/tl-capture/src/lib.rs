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
//! one chunk. Blocks come back through a bounded pool; if the writer falls
//! behind, the sampler drops frames and counts them instead of blocking.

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
