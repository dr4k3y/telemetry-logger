//! Opening recordings and decoding channels on background threads.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui;
use tl_analysis::{Channel, Columns, Recording, Run};

use crate::Viewer;
use crate::files::FileEntry;
use crate::labels::file_name;
use crate::map::{Tracks, run_tracks};
use crate::plots::run_ranges;
use crate::summaries::Summary;

pub(crate) enum Msg {
    Opened(PathBuf, Box<Result<(Recording, Columns), String>>),
    /// Channels (indices) requested from a recording and their values.
    Loaded(PathBuf, Vec<usize>, Result<Vec<Vec<f32>>, String>),
    /// Recordings of a folder listing started with sequence number `seq`.
    Listed {
        seq: u64,
        files: Vec<FileEntry>,
    },
    /// Cached summaries for listing `seq`; `done` of `total` files are known.
    Summaries {
        seq: u64,
        items: Vec<(PathBuf, Summary)>,
        done: usize,
        total: usize,
    },
    /// One summary just read for listing `seq`.
    Summary {
        seq: u64,
        path: PathBuf,
        result: Box<Summary>,
        done: usize,
        total: usize,
    },
}

/// A run to show when a recording opens: its index and finish time, as a
/// summary of the recording recorded them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunPick {
    pub index: usize,
    pub time: f32,
}

/// Index of the run `pick` means: the run at its index when finished with
/// the same time (within 5 ms), else the finished run nearest in time
/// (within 50 ms). The index may have shifted after the run split changed.
pub(crate) fn pick_run(runs: &[Run], pick: RunPick) -> Option<usize> {
    let gap = |r: &Run| (r.stage_time - pick.time).abs();
    if let Some(r) = runs.get(pick.index)
        && r.finished
        && gap(r) <= 0.005
    {
        return Some(pick.index);
    }
    runs.iter()
        .enumerate()
        .filter(|(_, r)| r.finished && gap(r) <= 0.05)
        .min_by(|(_, a), (_, b)| gap(a).total_cmp(&gap(b)))
        .map(|(i, _)| i)
}

/// Tick only run `i` of `open`.
fn show_only(open: &mut Open, i: usize) {
    for (k, shown) in open.shown.iter_mut().enumerate() {
        *shown = k == i;
    }
}

const PICK_NOT_FOUND: &str = "The chosen run was not found; showing all runs";

/// Whether a listing with sequence number `seq` is the newest one started,
/// so its result may replace the list.
fn is_latest(seq: u64, latest: u64) -> bool {
    seq == latest
}

pub(crate) struct Open {
    pub(crate) rec: Recording,
    /// Decoded physics channels by index into `rec.channels`.
    pub(crate) data: HashMap<usize, Vec<f32>>,
    /// Per channel: value range of every run, for a fixed y axis.
    pub(crate) ranges: HashMap<usize, Vec<(f32, f32)>>,
    pub(crate) pending: HashSet<usize>,
    /// Channels that could not be decoded: not requested again (while ticked).
    pub(crate) failed: HashSet<usize>,
    /// Runs shown in the plots.
    pub(crate) shown: Vec<bool>,
    /// Map tracks per run, in `rec.runs` order (made once, not per frame).
    pub(crate) tracks: Vec<Tracks>,
}

impl Open {
    pub(crate) fn new(rec: Recording, cols: Columns) -> Self {
        let tracks = rec
            .runs
            .iter()
            .map(|run| run_tracks(&rec.positions, run.pos.clone()))
            .collect();
        let mut open = Self {
            shown: vec![true; rec.runs.len()],
            tracks,
            rec,
            data: HashMap::new(),
            ranges: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
        };
        for (i, v) in cols {
            open.insert(i, v);
        }
        open
    }

    /// Store decoded values of channel `i`. Values that do not cover every
    /// frame (the file changed on disk) are rejected: plots index them by frame.
    fn insert(&mut self, i: usize, values: Vec<f32>) -> bool {
        self.pending.remove(&i);
        if values.len() != self.rec.frame_t.len() {
            self.failed.insert(i);
            return false;
        }
        self.ranges.insert(i, run_ranges(&self.rec.runs, &values));
        self.data.insert(i, values);
        true
    }

    /// Free the values of channels that are no longer ticked (`keep`); they
    /// are decoded again when ticked again.
    pub(crate) fn retain_channels(&mut self, keep: &HashSet<usize>) {
        self.data.retain(|i, _| keep.contains(i));
        self.ranges.retain(|i, _| keep.contains(i));
        self.failed.retain(|i| keep.contains(i));
    }
}

impl Viewer {
    /// Open `path` alone, or with `add` next to the open recordings (same stage only).
    pub(crate) fn open_file(&mut self, ctx: &egui::Context, path: PathBuf, add: bool) {
        self.open_file_at(ctx, path, add, None);
    }

    /// Like `open_file`; with `pick` only that run is shown once it is open.
    pub(crate) fn open_file_at(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        add: bool,
        pick: Option<RunPick>,
    ) {
        let open_at = self.opens.iter().position(|o| o.rec.path == path);
        if let Some(at) = open_at
            && (add || self.opens.len() == 1)
        {
            // Already open: no reload, only the chosen run changes.
            let Some(pick) = pick else {
                if !add {
                    self.reset_view = true;
                    self.view_x = None;
                }
                return;
            };
            let open = &mut self.opens[at];
            match pick_run(&open.rec.runs, pick) {
                Some(i) if add => open.shown[i] = true,
                Some(i) => show_only(open, i),
                None => self.error = Some(PICK_NOT_FOUND.into()),
            }
            if !add {
                self.reset_view = true;
                self.view_x = None;
            }
            self.lines.clear();
            return;
        }
        if add && open_at.is_some() {
            return;
        }
        // Decode the channels this game shows while opening (one pass).
        let preload = match tl_games::game_of(&path) {
            Ok(game) => self.channels_of(game.id),
            Err(_) => Vec::new(), // opening reports the error
        };
        if !add {
            // A file opened alone supersedes everything pending.
            self.loading.clear();
            self.queued.clear();
        } else if self.loading.iter().any(|(_, a, _)| !a) {
            if !self.queued.iter().any(|(p, _)| *p == path) {
                self.queued.push((path, pick));
            }
            return;
        }
        self.loading.push((path.clone(), add, pick));
        self.summary_worker.set_paused(true);
        self.error = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = tl_games::open_recording(&path, &preload).map_err(|e| format!("{e:#}"));
            // The receiver is gone only when the viewer closes: nothing to do then.
            let _ = tx.send(Msg::Opened(path, Box::new(res)));
            ctx.request_repaint();
        });
    }

    /// Start decoding ticked channels that are not loaded yet, and free the
    /// ones that are no longer ticked.
    pub(crate) fn request_missing(&mut self, ctx: &egui::Context) {
        for i in 0..self.opens.len() {
            let open = &mut self.opens[i];
            let ticked: HashSet<usize> = open
                .rec
                .channel_indices(&self.channels)
                .into_iter()
                .collect();
            open.retain_channels(&ticked);
            self.request_missing_in(ctx, i);
        }
    }

    pub(crate) fn request_missing_in(&mut self, ctx: &egui::Context, index: usize) {
        let open = &mut self.opens[index];
        let missing: Vec<usize> = self
            .channels
            .iter()
            .filter_map(|n| open.rec.channel_index(n))
            .filter(|i| {
                !open.data.contains_key(i) && !open.pending.contains(i) && !open.failed.contains(i)
            })
            .collect();
        if missing.is_empty() {
            return;
        }
        open.pending.extend(&missing);
        let chans: Vec<Channel> = missing
            .iter()
            .map(|&i| open.rec.channels[i].clone())
            .collect();
        let (src, path, tx, ctx) = (
            open.rec.source.clone(),
            open.rec.path.clone(),
            self.tx.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let res = src.load(&chans).map_err(|e| format!("{e:#}"));
            // The receiver is gone only when the viewer closes: nothing to do then.
            let _ = tx.send(Msg::Loaded(path, missing, res));
            ctx.request_repaint();
        });
    }

    pub(crate) fn receive(&mut self, ctx: &egui::Context) {
        // Only messages that change the decoded values or the open recordings
        // change the plot lines.
        let mut lines_changed = false;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Opened(path, res) => {
                    lines_changed = true;
                    let Some(pos) = self.loading.iter().position(|(p, ..)| *p == path) else {
                        continue; // superseded by another file
                    };
                    let (_, add, pick) = self.loading.remove(pos);
                    if !add {
                        for (p, pick) in std::mem::take(&mut self.queued) {
                            self.open_file_at(ctx, p, true, pick);
                        }
                    }
                    match *res {
                        Ok((rec, cols)) => {
                            if add {
                                if let Err(e) = self.can_add(&rec) {
                                    self.error = Some(e);
                                    continue;
                                }
                            } else {
                                self.opens.clear();
                                self.set_game(&rec);
                                self.reset_view = true;
                                self.view_x = None;
                            }
                            let mut open = Open::new(rec, cols);
                            if let Some(pick) = pick {
                                match pick_run(&open.rec.runs, pick) {
                                    Some(i) => show_only(&mut open, i),
                                    None => self.error = Some(PICK_NOT_FOUND.into()),
                                }
                            }
                            self.opens.push(open);
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Msg::Loaded(path, channels, res) => {
                    lines_changed = true;
                    let Some(open) = self.opens.iter_mut().find(|o| o.rec.path == path) else {
                        continue;
                    };
                    match res {
                        Ok(cols) => {
                            let all_ok = channels
                                .into_iter()
                                .zip(cols)
                                .fold(true, |ok, (i, v)| open.insert(i, v) && ok);
                            if !all_ok {
                                self.error = Some(format!(
                                    "{} changed on disk; open it again",
                                    file_name(&path)
                                ));
                            }
                        }
                        Err(e) => {
                            // Not requested again until unticked and ticked again.
                            for i in channels {
                                open.pending.remove(&i);
                                open.failed.insert(i);
                            }
                            self.error = Some(e);
                        }
                    }
                }
                Msg::Listed { seq, files } => {
                    // A listing that was overtaken by a newer one is dropped.
                    if is_latest(seq, self.list_seq) {
                        self.files = files;
                        self.listing = false;
                        self.start_summaries(seq);
                    }
                }
                Msg::Summaries {
                    seq,
                    items,
                    done,
                    total,
                } => {
                    if is_latest(seq, self.list_seq) {
                        self.add_summaries(items, done, total);
                    }
                }
                Msg::Summary {
                    seq,
                    path,
                    result,
                    done,
                    total,
                } => {
                    if is_latest(seq, self.list_seq) {
                        self.add_summaries([(path, *result)], done, total);
                    }
                }
            }
        }
        // Reading summaries waits while a recording opens.
        self.summary_worker.set_paused(!self.loading.is_empty());
        // Lines are made from the open recordings and their decoded values,
        // which may have changed.
        if lines_changed {
            self.lines.clear();
        }
    }

    /// Whether `rec` can be compared with the open recordings.
    pub(crate) fn can_add(&self, rec: &Recording) -> Result<(), String> {
        if self.opens.iter().any(|o| o.rec.path == rec.path) {
            return Err(format!("{} is already open", file_name(&rec.path)));
        }
        let Some(first) = self.opens.first() else {
            return Ok(());
        };
        match (first.rec.stage(), rec.stage()) {
            (Some(a), Some(b)) if a == b => Ok(()),
            (a, b) => Err(format!(
                "Only runs of the same stage can be compared: {} is {}, the open recording is {}",
                file_name(&rec.path),
                b.as_deref().unwrap_or("an unknown stage"),
                a.as_deref().unwrap_or("an unknown stage"),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_latest;

    #[test]
    fn latest_listing_is_accepted() {
        assert!(is_latest(3, 3));
    }

    #[test]
    fn older_listing_is_rejected() {
        assert!(!is_latest(2, 3));
        assert!(!is_latest(0, 1));
    }
}
