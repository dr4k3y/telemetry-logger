//! Game-neutral analysis of `.tlr` recordings for the viewer (no UI code):
//! the recording model, channels, time delta and decimation. Reading a
//! particular game's recordings is done by that game's crate through
//! [`GameDecoder`]; nothing here knows any game.

pub mod channel;
pub mod common;
pub mod corners;
pub mod decode;
pub mod recording;
pub mod series;
pub mod trim;
pub mod units;

pub use channel::{Channel, ValueKind};
pub use common::{CommonChannel, gear_label};
pub use corners::{Corner, Turn, find_corners, run_corners, run_path, segment_time};
pub use decode::{Preloader, Scanned, check_game, open_checked, page_id, scan_pages};
pub use recording::{
    ChannelSource, Columns, FileInfo, GameDecoder, Recording, RecordingSummary, Run, RunTime,
    column, fastest_finished, find_recordings, frame_count, read_game, read_info, stage_key_of,
};
pub use trim::{TrimOutcome, TrimPlan, trim_file};
