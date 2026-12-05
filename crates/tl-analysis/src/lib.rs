//! Game-neutral analysis of `.tlr` recordings for the viewer (no UI code):
//! the recording model, channels, time delta and decimation. Reading a
//! particular game's recordings is done by that game's crate through
//! [`GameDecoder`]; nothing here knows any game.

pub mod channel;
pub mod decode;
pub mod recording;
pub mod series;
pub mod trim;
pub mod units;

pub use channel::{Channel, ValueKind};
pub use decode::{Preloader, check_game, page_id};
pub use recording::{
    ChannelSource, Columns, FileInfo, GameDecoder, Recording, Run, column, fastest_finished,
    find_recordings, frame_count, read_game, read_info, stage_key_of,
};
pub use trim::{TrimOutcome, TrimPlan, trim_file};
