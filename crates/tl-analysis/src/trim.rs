//! Trimming a recording: unfinished runs are removed from the file, and a
//! file with no finished run is deleted. Which parts of a recording hold
//! finished runs is up to the game, see [`GameDecoder::trim_plan`].

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufWriter;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tl_format::{ChunkKind, Event, Header, Reader, Writer};

use crate::recording::GameDecoder;

/// Event kinds that are always kept. The values are those of
/// `tl_capture::events`; this crate does not depend on the capture crate.
const RECORDING_START: u16 = 1;
const RECORDING_STOP: u16 = 3;

/// Stat written by [`trim_file`]: how many unfinished runs were removed.
const DISCARDED_RUNS: &str = "discarded_runs";

/// Parts of a recording to keep.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimPlan {
    /// Recording seconds of the finished runs (half-open ranges).
    pub keep: Vec<Range<f64>>,
    /// Pages whose frames are kept only inside `keep`. Frames of other pages are kept whole.
    pub filtered_pages: Vec<u16>,
}

impl TrimPlan {
    fn keeps(&self, seconds: f64) -> bool {
        self.keep.iter().any(|r| r.contains(&seconds))
    }
}

/// What [`trim_file`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimOutcome {
    /// Nothing to remove: the file was not touched.
    Unchanged,
    /// The file was rewritten without its unfinished runs.
    Trimmed { kept: usize, removed: usize },
    /// No run finished: the file was deleted.
    Deleted,
}

/// Trims the recording at `path` as its game's plan says. A file with no
/// finished run is deleted. A file is rewritten only when it has an
/// unfinished run that the plan can remove. The rewrite goes through a
/// temporary file, so a failure leaves the original in place.
pub fn trim_file(path: &Path, decoder: &dyn GameDecoder, zstd_level: i32) -> Result<TrimOutcome> {
    // The recording is dropped before the file is changed: Windows cannot
    // rename or delete a file that is still open.
    let (finished, unfinished, plan) = {
        let (rec, _columns) = decoder.open(path, &[])?;
        let finished = rec.runs.iter().filter(|r| r.finished).count();
        let unfinished = rec.runs.iter().filter(|r| !r.finished).count();
        (finished, unfinished, decoder.trim_plan(&rec))
    };
    if finished == 0 {
        std::fs::remove_file(path).with_context(|| format!("cannot delete {}", path.display()))?;
        return Ok(TrimOutcome::Deleted);
    }
    let Some(plan) = plan.filter(|_| unfinished > 0) else {
        return Ok(TrimOutcome::Unchanged);
    };
    rewrite(path, &plan, unfinished, zstd_level)?;
    Ok(TrimOutcome::Trimmed {
        kept: finished,
        removed: unfinished,
    })
}

/// Writes the trimmed copy next to `path` and replaces `path` with it.
fn rewrite(path: &Path, plan: &TrimPlan, discarded: usize, zstd_level: i32) -> Result<()> {
    let tmp = tmp_path(path);
    let result = write_trimmed(path, &tmp, plan, discarded, zstd_level);
    if result.is_err() {
        // The original is untouched; drop the partial copy.
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// `x.tlr` becomes `x.tlr.tmp`.
fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

fn write_trimmed(
    path: &Path,
    tmp: &Path,
    plan: &TrimPlan,
    discarded: usize,
    zstd_level: i32,
) -> Result<()> {
    let mut reader =
        Reader::open_path(path).with_context(|| format!("cannot open {}", path.display()))?;
    let header = reader.header().clone();
    let scan = reader.scan()?;
    let file = File::create(tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
    let mut writer = Writer::new(BufWriter::new(file), &header, zstd_level)?;

    // Frames written per page id.
    let mut kept: BTreeMap<u16, usize> = BTreeMap::new();
    let mut stats = Vec::new();
    for c in &scan.chunks {
        match c.header.kind {
            ChunkKind::Frames => {
                let frames = reader.read_frames(c)?;
                if plan.filtered_pages.contains(&frames.page) {
                    let mut timestamps = Vec::new();
                    let mut data = Vec::new();
                    for (ts, frame) in frames.iter() {
                        if plan.keeps(header.seconds(ts)) {
                            timestamps.push(ts);
                            data.extend_from_slice(frame);
                        }
                    }
                    writer.write_frames(frames.page, &timestamps, &data)?;
                    *kept.entry(frames.page).or_default() += timestamps.len();
                } else {
                    writer.write_frames(frames.page, &frames.timestamps, &frames.data)?;
                    *kept.entry(frames.page).or_default() += frames.len();
                }
            }
            ChunkKind::Events => {
                let events: Vec<Event> = reader
                    .read_events(c)?
                    .into_iter()
                    .filter(|e| {
                        matches!(e.kind, RECORDING_START | RECORDING_STOP)
                            || plan.keeps(header.seconds(e.ts))
                    })
                    .collect();
                writer.write_events(&events)?;
            }
            ChunkKind::End => stats = reader.read_end_stats(c)?,
        }
    }
    drop(reader);

    let stats = trimmed_stats(&header, stats, &kept, discarded);
    let file = writer
        .finish(&stats)?
        .into_inner()
        .map_err(|e| e.into_error())?;
    file.sync_data()?;
    drop(file);
    std::fs::rename(tmp, path).with_context(|| format!("cannot replace {}", path.display()))
}

/// The original stats with the frame counts of the trimmed file, and the
/// number of discarded runs.
fn trimmed_stats(
    header: &Header,
    stats: Vec<(String, String)>,
    kept: &BTreeMap<u16, usize>,
    discarded: usize,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = stats
        .into_iter()
        .filter(|(k, _)| k.as_str() != DISCARDED_RUNS)
        .map(|(k, v)| {
            let page = k
                .strip_prefix("frames.")
                .and_then(|name| header.pages.iter().find(|p| p.name == name));
            match page {
                Some(p) => {
                    let n = kept.get(&p.id).copied().unwrap_or(0);
                    (k, n.to_string())
                }
                None => (k, v),
            }
        })
        .collect();
    out.push((DISCARDED_RUNS.into(), discarded.to_string()));
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{ChannelSource, Columns, Recording, Run};
    use tl_format::PageInfo;

    /// Decoder whose runs have the given finished flags. It has no trim
    /// plan, so a file with unfinished runs is never rewritten.
    struct FakeDecoder {
        finished: Vec<bool>,
    }

    impl GameDecoder for FakeDecoder {
        fn game_id(&self) -> &'static str {
            "fake"
        }

        fn default_channels(&self) -> &'static [&'static str] {
            &[]
        }

        fn open(&self, path: &Path, _preload: &[String]) -> Result<(Recording, Columns)> {
            let header = Reader::open_path(path)?.header().clone();
            let runs = self
                .finished
                .iter()
                .enumerate()
                .map(|(index, &finished)| Run {
                    index,
                    start: index as f64,
                    clock_zero: Some(index as f64),
                    dist0: 0.0,
                    stage_time: 1.0,
                    length: 1.0,
                    finished,
                    frames: 0..0,
                    pos: 0..0,
                    x_time: Arc::from(Vec::new()),
                    x_dist: Arc::from(Vec::new()),
                })
                .collect();
            let rec = Recording {
                path: path.to_path_buf(),
                header,
                channels: Vec::new(),
                frame_t: Vec::new(),
                pos_t: Vec::new(),
                positions: Vec::new(),
                runs,
                events: Vec::new(),
                damaged_tail: None,
                source: ChannelSource::new(path.to_path_buf(), 0, Vec::new()),
            };
            Ok((rec, Vec::new()))
        }
    }

    /// A closed recording with a header only, in a folder of its own.
    fn fixture(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tl-analysis-trim-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rec.tlr");
        let header = Header {
            qpc_frequency: 1000,
            start_qpc: 0,
            start_unix_ms: 0,
            pages: vec![PageInfo {
                id: 0,
                name: "physics".into(),
                size: 4,
            }],
            meta: vec![("game".into(), "fake".into())],
        };
        let bytes = Writer::new(Vec::new(), &header, 1)
            .unwrap()
            .finish(&[])
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn cleanup(path: &Path) {
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn file_without_finished_run_is_deleted() {
        let path = fixture("deleted");
        let decoder = FakeDecoder {
            finished: vec![false, false],
        };
        assert_eq!(trim_file(&path, &decoder, 1).unwrap(), TrimOutcome::Deleted);
        assert!(!path.exists());
        cleanup(&path);
    }

    #[test]
    fn file_with_one_finished_run_is_unchanged() {
        let path = fixture("unchanged");
        let before = std::fs::read(&path).unwrap();
        let decoder = FakeDecoder {
            finished: vec![true],
        };
        assert_eq!(
            trim_file(&path, &decoder, 1).unwrap(),
            TrimOutcome::Unchanged
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        cleanup(&path);
    }

    #[test]
    fn unfinished_runs_without_a_plan_are_kept() {
        let path = fixture("no_plan");
        let before = std::fs::read(&path).unwrap();
        let decoder = FakeDecoder {
            finished: vec![true, false],
        };
        assert_eq!(
            trim_file(&path, &decoder, 1).unwrap(),
            TrimOutcome::Unchanged
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        cleanup(&path);
    }
}
