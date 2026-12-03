//! Loading and analysing `.tlr` recordings for the viewer (no UI code here).

pub mod recording;
pub mod runs;
pub mod series;

pub use recording::{ChannelSource, Recording, Run, read_stage};
