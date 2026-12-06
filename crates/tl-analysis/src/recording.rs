//! Game-neutral model of an opened recording. Building it is up to the game's
//! [`GameDecoder`]; the viewer only works with this model.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use tl_format::{ChunkRef, Event, Header, Reader};

use crate::channel::Channel;
use crate::common::CommonChannel;
use crate::trim::TrimPlan;

/// Channel index (into [`Recording::channels`]) and its value at every frame.
pub type Columns = Vec<(usize, Vec<f32>)>;

/// Reads one game's recordings. Implemented by each game crate; the list of
/// games lives in `tl-games`.
pub trait GameDecoder: Sync {
    /// Value of the `game` header entry of this game's recordings.
    fn game_id(&self) -> &'static str;

    /// Channels shown the first time a recording of this game is opened.
    fn default_channels(&self) -> &'static [&'static str];

    /// What a run is called in this game ("Run" for a stage attempt, "Lap").
    fn run_noun(&self) -> &'static str {
        "Run"
    }

    /// Open a recording of this game and decode the channels named in
    /// `preload` in the same pass (unknown names are skipped).
    fn open(&self, path: &Path, preload: &[String]) -> Result<(Recording, Columns)>;

    /// Whether the game can remove unfinished runs from a recording (see
    /// [`GameDecoder::trim_plan`]).
    fn trims_runs(&self) -> bool {
        false
    }

    /// Which parts of the recording hold finished runs. `None` keeps every
    /// run; a file with no finished run is still deleted by [`crate::trim_file`].
    fn trim_plan(&self, _rec: &Recording) -> Option<TrimPlan> {
        None
    }

    /// Every channel the game publishes live, of all pages the live source
    /// can read (`Channel::page` names the page), without opening a file.
    /// Used by overlay widgets. Empty for games without live widgets.
    fn live_channels(&self) -> Vec<Channel> {
        Vec::new()
    }

    /// Name of this game's channel (in [`GameDecoder::live_channels`]) that
    /// holds `c`, if the game publishes it.
    fn common_channel(&self, _c: CommonChannel) -> Option<&'static str> {
        None
    }
}

/// One run: a stage attempt (rally) or a lap (circuit).
#[derive(Debug, Clone)]
pub struct Run {
    pub index: usize,
    /// Recording time of the first sample.
    pub start: f64,
    /// Recording time at which the run's clock read 0 (`None`: never started).
    pub clock_zero: Option<f64>,
    /// Absolute distance when the clock started.
    pub dist0: f32,
    /// Run time (s): the stage or lap time if finished.
    pub stage_time: f32,
    /// Distance driven after the clock started (m), up to the finish line if finished.
    pub length: f32,
    /// Driven to the finish line (rally) or a complete lap (circuit).
    pub finished: bool,
    /// Frames of the channel page in this run.
    pub frames: Range<usize>,
    /// Position samples of this run.
    pub pos: Range<usize>,
    /// Channel-page x axes: time since the clock started (s) and monotonic distance (m).
    pub x_time: Arc<[f64]>,
    pub x_dist: Arc<[f64]>,
}

impl Run {
    /// Time axis value of a recording time.
    pub fn time_of(&self, t: f64) -> f64 {
        t - self.clock_zero.unwrap_or(self.start)
    }
}

/// Decodes channels of one page; cheap to clone and `Send`, so loading can
/// run on a background thread.
#[derive(Clone)]
pub struct ChannelSource {
    path: PathBuf,
    page: u16,
    chunks: Arc<[ChunkRef]>,
}

impl ChannelSource {
    /// Frames of page `page` stored in `chunks` of the file at `path`.
    pub fn new(path: PathBuf, page: u16, chunks: Vec<ChunkRef>) -> Self {
        Self {
            path,
            page,
            chunks: chunks.into(),
        }
    }

    /// Values of `channels` for every frame of the page, in one pass.
    pub fn load(&self, channels: &[Channel]) -> Result<Vec<Vec<f32>>> {
        let mut r = Reader::open_path(&self.path)?;
        // Every column gets one value per frame: allocate once.
        let frames = self.frame_count();
        let mut out: Vec<Vec<f32>> = channels.iter().map(|_| column(frames)).collect();
        for c in self.chunks.iter() {
            let frames = r.read_frames(c)?;
            for (ch, v) in channels.iter().zip(&mut out) {
                v.extend((0..frames.len()).map(|i| ch.value(frames.frame(i))));
            }
        }
        for v in &mut out {
            v.shrink_to_fit();
        }
        Ok(out)
    }

    /// Number of frames of the page, from the chunk headers.
    pub fn frame_count(&self) -> usize {
        frame_count(&self.chunks)
    }

    /// Page id the channels are decoded from.
    pub fn page(&self) -> u16 {
        self.page
    }
}

pub struct Recording {
    pub path: PathBuf,
    pub header: Header,
    /// Channels available for plotting (all from one page).
    pub channels: Vec<Channel>,
    /// Seconds since the recording start of every frame of the channel page.
    pub frame_t: Vec<f64>,
    /// Seconds since the recording start of every position sample.
    pub pos_t: Vec<f64>,
    /// Car position seen from above in metres, `[east, north]` (north up).
    pub positions: Vec<[f32; 2]>,
    pub runs: Vec<Run>,
    pub events: Vec<Event>,
    /// Why the end of the file could not be read (crash while recording).
    pub damaged_tail: Option<String>,
    pub source: ChannelSource,
}

impl Recording {
    pub fn game(&self) -> &str {
        self.header.meta(tl_format::meta::GAME).unwrap_or("")
    }

    pub fn car(&self) -> &str {
        self.header.meta(tl_format::meta::CAR).unwrap_or("")
    }

    pub fn track(&self) -> &str {
        self.header.meta(tl_format::meta::TRACK).unwrap_or("")
    }

    /// Stage identity used to decide which recordings can be compared
    /// (`None` if the recording does not name its stage).
    pub fn stage(&self) -> Option<String> {
        stage_key(&self.header)
    }

    /// Recording length in seconds.
    pub fn duration(&self) -> f64 {
        self.frame_t.last().copied().unwrap_or(0.0)
    }

    /// Index of a channel by name.
    pub fn channel_index(&self, name: &str) -> Option<usize> {
        self.channels.iter().position(|c| c.name == name)
    }

    /// Indices of the channels named in `names` (unknown names skipped).
    pub fn channel_indices(&self, names: &[String]) -> Vec<usize> {
        names.iter().filter_map(|n| self.channel_index(n)).collect()
    }
}

/// Total frames in `chunks` according to their headers. Only a capacity
/// hint: headers come from the file, so a chunk counts at most as many
/// frames as its payload can hold (8-byte timestamp plus at least one byte).
pub fn frame_count(chunks: &[ChunkRef]) -> usize {
    chunks
        .iter()
        .map(|c| c.header.count.min(c.header.raw_len / 9) as usize)
        .sum()
}

/// Empty column with room for `hint` values. The hint comes from the file:
/// if that much memory is not available the column grows as it is filled.
pub fn column<T>(hint: usize) -> Vec<T> {
    let mut v = Vec::new();
    let _ = v.try_reserve_exact(hint);
    v
}

/// Game and stage of a recording: runs can only be compared when both match.
fn stage_key(header: &Header) -> Option<String> {
    stage_key_of(
        header.meta(tl_format::meta::GAME).unwrap_or(""),
        header.meta(tl_format::meta::TRACK)?,
    )
}

/// Stage identity of game `game` on track `track` (`None` without a track
/// name), the same as [`Recording::stage`] of its recordings.
pub fn stage_key_of(game: &str, track: &str) -> Option<String> {
    let track = track.trim();
    (!track.is_empty()).then(|| format!("{game}: {track}"))
}

/// Game id and stage of a recording, read from its header only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// Value of the `game` header entry (empty if missing).
    pub game: String,
    /// Stage identity, see [`Recording::stage`].
    pub stage: Option<String>,
}

/// The item whose run is the fastest finished one (lowest stage time). On a
/// tie the first item wins.
pub fn fastest_finished<T>(
    items: impl IntoIterator<Item = T>,
    run: impl Fn(&T) -> &Run,
) -> Option<T> {
    items
        .into_iter()
        .filter(|x| run(x).finished)
        .min_by(|a, b| run(a).stage_time.total_cmp(&run(b).stage_time))
}

/// Recordings in `dir` and down to `depth` levels of subfolders, with their
/// metadata. Entries whose metadata cannot be read are skipped.
pub fn find_recordings(dir: &Path, depth: u32) -> Vec<(PathBuf, std::fs::Metadata)> {
    let mut out = Vec::new();
    collect_recordings(dir, depth, &mut out);
    out
}

fn collect_recordings(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, std::fs::Metadata)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            if depth > 0 {
                collect_recordings(&path, depth - 1, out);
            }
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case(tl_format::EXTENSION))
        {
            out.push((path, meta));
        }
    }
}

/// Game and stage of the recording at `path` from one header read (cheap
/// enough for listing a folder); `None` if it is not a readable recording.
pub fn read_info(path: &Path) -> Option<FileInfo> {
    let r = Reader::open_path(path).ok()?;
    let header = r.header();
    Some(FileInfo {
        game: header.meta(tl_format::meta::GAME).unwrap_or("").to_string(),
        stage: stage_key(header),
    })
}

/// Game id of the recording at `path`, read from its header only.
pub fn read_game(path: &Path) -> Result<String> {
    let r = Reader::open_path(path)?;
    Ok(r.header()
        .meta(tl_format::meta::GAME)
        .unwrap_or("")
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tl_format::{ChunkHeader, ChunkKind, Codec};

    fn chunk(count: u32, raw_len: u32) -> ChunkRef {
        ChunkRef {
            offset: 0,
            header: ChunkHeader {
                kind: ChunkKind::Frames,
                codec: Codec::None,
                page: 1,
                count,
                first_ts: 0,
                last_ts: 0,
                raw_len,
                stored_len: raw_len,
                crc: 0,
            },
        }
    }

    #[test]
    fn frame_count_is_capped_by_payload_size() {
        // 9 bytes per frame at least (8-byte timestamp and one value byte).
        assert_eq!(frame_count(&[chunk(10, 18)]), 2);
        // The header count wins when the payload can hold it.
        assert_eq!(frame_count(&[chunk(3, 900)]), 3);
        assert_eq!(frame_count(&[chunk(3, 900), chunk(10, 18)]), 5);
        assert_eq!(frame_count(&[]), 0);
    }

    #[test]
    fn stage_key_trims_and_rejects_empty_track() {
        assert_eq!(
            stage_key_of("acr", "  Test Stage \t"),
            Some("acr: Test Stage".to_string())
        );
        assert_eq!(stage_key_of("acr", ""), None);
        assert_eq!(stage_key_of("acr", " \t "), None);
    }

    #[test]
    fn run_time_counts_from_clock_zero() {
        let run = |clock_zero| Run {
            index: 0,
            start: 5.0,
            clock_zero,
            dist0: 0.0,
            stage_time: 0.0,
            length: 0.0,
            finished: false,
            frames: 0..0,
            pos: 0..0,
            x_time: Arc::from(Vec::new()),
            x_dist: Arc::from(Vec::new()),
        };
        assert_eq!(run(Some(10.0)).time_of(12.5), 2.5);
        // Without a clock start the run counts from its first sample.
        assert_eq!(run(None).time_of(12.5), 7.5);
    }

    fn run_with(stage_time: f32, finished: bool) -> Run {
        Run {
            index: 0,
            start: 0.0,
            clock_zero: Some(0.0),
            dist0: 0.0,
            stage_time,
            length: 0.0,
            finished,
            frames: 0..0,
            pos: 0..0,
            x_time: Arc::from(Vec::new()),
            x_dist: Arc::from(Vec::new()),
        }
    }

    #[test]
    fn fastest_finished_skips_unfinished_and_keeps_the_first_tie() {
        let items = vec![
            ("slow", run_with(5.0, true)),
            ("unfinished", run_with(3.0, false)),
            ("first", run_with(4.0, true)),
            ("tie", run_with(4.0, true)),
        ];
        assert_eq!(
            fastest_finished(items, |x| &x.1).map(|x| x.0),
            Some("first")
        );
        let none = vec![("open", run_with(1.0, false))];
        assert!(fastest_finished(none, |x| &x.1).is_none());
        let empty: Vec<Run> = Vec::new();
        assert!(fastest_finished(empty, |r| r).is_none());
    }

    #[test]
    fn find_recordings_by_extension_and_depth() {
        let root = std::env::temp_dir().join(format!("tl-analysis-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let deep = root.join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        for p in [
            root.join("one.tlr"),
            root.join("TWO.TLR"),
            root.join("note.txt"),
            root.join("a").join("three.tlr"),
            deep.join("four.tlr"),
        ] {
            std::fs::write(p, b"x").unwrap();
        }
        let mut names: Vec<String> = find_recordings(&root, 1)
            .into_iter()
            .map(|(p, meta)| {
                assert!(meta.is_file());
                p.file_name().unwrap().to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        // `four.tlr` is two levels down, beyond depth 1.
        assert_eq!(names, ["TWO.TLR", "one.tlr", "three.tlr"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
