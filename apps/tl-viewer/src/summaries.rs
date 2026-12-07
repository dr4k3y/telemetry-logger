//! Run times of the listed recordings, read on one background thread and
//! kept in a JSON cache. The recordings panel shows best times and a
//! leaderboard from them without opening the files again.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui;
use serde::{Deserialize, Serialize};
use tl_games::{RecordingSummary, RunTime};

use crate::Viewer;
use crate::files::FileEntry;
use crate::loading::Msg;

/// Bump when the cache file format changes: older files are ignored.
const CACHE_VERSION: u32 = 1;
/// New results between two saves of the cache.
const SAVE_EVERY: usize = 10;
/// How long the worker waits at a time while a recording is opening.
const PAUSE_STEP: Duration = Duration::from_millis(50);

/// The summary of a recording, or why it could not be read.
pub(crate) type Summary = Result<RecordingSummary, String>;

/// A recording as listed. A cached summary is valid while size and change
/// time stay the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FileKey {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ms: i64,
}

/// `%LOCALAPPDATA%\telemetry_logger\viewer-summaries.json`.
pub(crate) fn cache_path() -> PathBuf {
    tl_settings::data_dir().join("viewer-summaries.json")
}

/// The files of one folder listing.
struct Job {
    seq: u64,
    root: PathBuf,
    keys: Vec<FileKey>,
}

/// State the viewer shares with the worker thread.
#[derive(Default)]
struct Shared {
    /// Sequence number of the newest job: older jobs stop.
    latest: AtomicU64,
    /// A recording is opening: the worker waits.
    paused: AtomicBool,
}

/// Works out the summaries of listed recordings on one thread. The thread
/// blocks while there is no work and ends when the viewer closes.
pub(crate) struct SummaryWorker {
    /// `None` when no thread runs (benchmark, or the thread did not start).
    jobs: Option<Sender<Job>>,
    shared: Arc<Shared>,
}

impl SummaryWorker {
    /// Start the thread. Results go to `tx`; `ctx` is asked to repaint after
    /// each message. The cache is read from and saved to `cache_path`.
    pub(crate) fn start(tx: Sender<Msg>, ctx: egui::Context, cache_path: PathBuf) -> Self {
        let (jobs, rx) = channel();
        let shared = Arc::new(Shared::default());
        let worker = Worker {
            rx,
            tx,
            ctx,
            shared: Arc::clone(&shared),
            cache_path,
        };
        // Default thread priority, never changed: the game wins any contention.
        let started = std::thread::Builder::new()
            .name("summaries".into())
            .spawn(move || worker.run())
            .is_ok();
        Self {
            jobs: started.then_some(jobs),
            shared,
        }
    }

    /// A worker without a thread: jobs are ignored (benchmark).
    #[cfg(test)]
    pub(crate) fn idle() -> Self {
        Self {
            jobs: None,
            shared: Arc::default(),
        }
    }

    /// Read the summaries of `keys`, listed from `root` by listing `seq`.
    /// An older job still running stops before its next file.
    pub(crate) fn submit(&self, seq: u64, root: PathBuf, keys: Vec<FileKey>) {
        self.shared.latest.fetch_max(seq, Ordering::SeqCst);
        if let Some(jobs) = &self.jobs {
            // The thread ends only when the viewer closes: nothing to do then.
            let _ = jobs.send(Job { seq, root, keys });
        }
    }

    /// Wait before the next file while `paused` (a recording is opening).
    pub(crate) fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }
}

struct Worker {
    rx: Receiver<Job>,
    tx: Sender<Msg>,
    ctx: egui::Context,
    shared: Arc<Shared>,
    cache_path: PathBuf,
}

impl Worker {
    fn run(self) {
        let mut cache = None;
        // `recv` blocks while there is no work.
        while let Ok(mut job) = self.rx.recv() {
            // Only the newest listing matters.
            while let Ok(newer) = self.rx.try_recv() {
                job = newer;
            }
            let cache = cache.get_or_insert_with(|| Cache::load(&self.cache_path));
            if self.process(job, cache).is_none() {
                break; // the viewer closed
            }
        }
    }

    /// Send the cached summaries of `job`, then work out the others, newest
    /// file first. Returns `None` when the viewer is gone.
    fn process(&self, job: Job, cache: &mut Cache) -> Option<()> {
        let listed: HashSet<&Path> = job.keys.iter().map(|k| k.path.as_path()).collect();
        cache.prune(&job.root, &listed);
        let total = job.keys.len();
        let mut items = Vec::new();
        let mut misses = Vec::new();
        for key in &job.keys {
            match cache.fresh(key) {
                Some(s) => items.push((key.path.clone(), s.clone())),
                None => misses.push(key),
            }
        }
        misses.sort_by_key(|k| Reverse(k.mtime_ms));
        let mut done = items.len();
        if misses.is_empty() {
            cache.save_if_dirty(&self.cache_path);
        }
        let seq = job.seq;
        self.send(Msg::Summaries {
            seq,
            items,
            done,
            total,
        })?;
        let mut unsaved = 0;
        for key in misses {
            if !self.wait_while_paused(seq) {
                break;
            }
            let result = summarize(&key.path);
            cache.insert(key, result.clone());
            done += 1;
            unsaved += 1;
            // Saved before the last result is sent, so the file is complete
            // once the viewer has every result.
            if unsaved >= SAVE_EVERY || done == total {
                cache.save_if_dirty(&self.cache_path);
                unsaved = 0;
            }
            self.send(Msg::Summary {
                seq,
                path: key.path.clone(),
                result: Box::new(result),
                done,
                total,
            })?;
        }
        cache.save_if_dirty(&self.cache_path);
        Some(())
    }

    /// Wait while paused. `false` when a newer job has arrived.
    fn wait_while_paused(&self, seq: u64) -> bool {
        loop {
            if self.shared.latest.load(Ordering::SeqCst) != seq {
                return false;
            }
            if !self.shared.paused.load(Ordering::Relaxed) {
                return true;
            }
            std::thread::sleep(PAUSE_STEP);
        }
    }

    fn send(&self, msg: Msg) -> Option<()> {
        self.tx.send(msg).ok()?;
        self.ctx.request_repaint();
        Some(())
    }
}

/// Summary of the recording at `path`. A panic while decoding becomes an error.
fn summarize(path: &Path) -> Summary {
    match catch_unwind(AssertUnwindSafe(|| tl_games::summarize_recording(path))) {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(format!("{e:#}")),
        Err(panic) => {
            let text = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown error".into());
            Err(format!("reading run times failed: {text}"))
        }
    }
}

/// A cached summary and what it was worked out from.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    size: u64,
    mtime_ms: i64,
    game: String,
    /// The game's `runs_version` when the summary was made.
    runs_version: u32,
    result: Summary,
}

/// Summaries by path. Errors are kept too, so a broken file is not read
/// again until it changes.
#[derive(Debug, Default)]
struct Cache {
    entries: HashMap<PathBuf, Entry>,
    /// Changed since the last save.
    dirty: bool,
}

impl Cache {
    /// The cache at `path`; empty when missing, corrupt or of another version.
    fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| Self::from_json(&bytes))
            .unwrap_or_default()
    }

    fn from_json(bytes: &[u8]) -> Option<Self> {
        let file: CacheFile = serde_json::from_slice(bytes).ok()?;
        if file.version != CACHE_VERSION {
            return None;
        }
        let entries = file
            .entries
            .into_iter()
            .filter_map(EntryDto::into_entry)
            .collect();
        Some(Self {
            entries,
            dirty: false,
        })
    }

    fn to_json(&self) -> Vec<u8> {
        let mut entries: Vec<EntryDto> = self
            .entries
            .iter()
            .filter_map(|(path, e)| EntryDto::from_entry(path, e))
            .collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let file = CacheFile {
            version: CACHE_VERSION,
            entries,
        };
        // Plain data with string keys: serialising cannot fail.
        serde_json::to_vec(&file).unwrap_or_default()
    }

    /// Write the cache when it changed: to a `.tmp` file first, then renamed,
    /// so a crash never leaves half a file. A failed save is tried again later.
    fn save_if_dirty(&mut self, path: &Path) {
        if self.dirty && write_replacing(path, &self.to_json()).is_ok() {
            self.dirty = false;
        }
    }

    /// The cached summary of `key` while it is still valid: same size and
    /// change time, and the game still splits runs the same way.
    fn fresh(&self, key: &FileKey) -> Option<&Summary> {
        let e = self.entries.get(&key.path)?;
        let valid = e.size == key.size
            && e.mtime_ms == key.mtime_ms
            && e.runs_version == tl_games::runs_version(&e.game);
        valid.then_some(&e.result)
    }

    fn insert(&mut self, key: &FileKey, result: Summary) {
        let game = match &result {
            Ok(s) => s.game.clone(),
            Err(_) => tl_analysis::read_info(&key.path)
                .map(|i| i.game)
                .unwrap_or_default(),
        };
        let entry = Entry {
            size: key.size,
            mtime_ms: key.mtime_ms,
            runs_version: tl_games::runs_version(&game),
            game,
            result,
        };
        self.entries.insert(key.path.clone(), entry);
        self.dirty = true;
    }

    /// Forget recordings under `root` that are no longer `listed`. Entries
    /// of other folders stay: the user may switch back to them.
    fn prune(&mut self, root: &Path, listed: &HashSet<&Path>) {
        let before = self.entries.len();
        self.entries
            .retain(|p, _| !p.starts_with(root) || listed.contains(p.as_path()));
        self.dirty |= self.entries.len() != before;
    }
}

/// Write `bytes` to `path` through a `.tmp` file next to it.
fn write_replacing(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    entries: Vec<EntryDto>,
}

#[derive(Serialize, Deserialize)]
struct EntryDto {
    path: String,
    size: u64,
    mtime_ms: i64,
    game: String,
    runs_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<SummaryDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SummaryDto {
    car: String,
    track: String,
    class: Option<String>,
    start_unix_ms: i64,
    run_count: usize,
    finished: Vec<RunDto>,
}

#[derive(Serialize, Deserialize)]
struct RunDto {
    index: usize,
    time: f32,
}

impl EntryDto {
    /// `None` for a path that is not valid Unicode (JSON cannot hold it).
    fn from_entry(path: &Path, e: &Entry) -> Option<Self> {
        let (summary, error) = match &e.result {
            Ok(s) => (
                Some(SummaryDto {
                    car: s.car.clone(),
                    track: s.track.clone(),
                    class: s.class.clone(),
                    start_unix_ms: s.start_unix_ms,
                    run_count: s.run_count,
                    finished: s
                        .finished
                        .iter()
                        .map(|r| RunDto {
                            index: r.index,
                            time: r.time,
                        })
                        .collect(),
                }),
                None,
            ),
            Err(err) => (None, Some(err.clone())),
        };
        Some(Self {
            path: path.to_str()?.to_string(),
            size: e.size,
            mtime_ms: e.mtime_ms,
            game: e.game.clone(),
            runs_version: e.runs_version,
            summary,
            error,
        })
    }

    /// `None` for an entry with neither a summary nor an error.
    fn into_entry(self) -> Option<(PathBuf, Entry)> {
        let result = match (self.summary, self.error) {
            (Some(s), _) => Ok(RecordingSummary {
                game: self.game.clone(),
                car: s.car,
                track: s.track,
                class: s.class,
                start_unix_ms: s.start_unix_ms,
                run_count: s.run_count,
                finished: s
                    .finished
                    .into_iter()
                    .map(|r| RunTime {
                        index: r.index,
                        time: r.time,
                    })
                    .collect(),
            }),
            (None, Some(e)) => Err(e),
            (None, None) => return None,
        };
        let entry = Entry {
            size: self.size,
            mtime_ms: self.mtime_ms,
            game: self.game,
            runs_version: self.runs_version,
            result,
        };
        Some((PathBuf::from(self.path), entry))
    }
}

impl Viewer {
    /// Keep the summaries of the listed files only, then ask the worker for
    /// all of them (listing `seq`).
    pub(crate) fn start_summaries(&mut self, seq: u64) {
        let listed: HashSet<&Path> = self.files.iter().map(|f| f.path.as_path()).collect();
        self.summaries.retain(|p, _| listed.contains(p.as_path()));
        self.summary_progress = (0, self.files.len());
        self.summary_gen += 1;
        if let Some(root) = self.settings.folder.clone() {
            let keys = self.files.iter().map(FileEntry::key).collect();
            self.summary_worker.submit(seq, root, keys);
        }
    }

    /// Take summaries from the worker: `done` of `total` files are known.
    pub(crate) fn add_summaries(
        &mut self,
        items: impl IntoIterator<Item = (PathBuf, Summary)>,
        done: usize,
        total: usize,
    ) {
        self.summaries.extend(items);
        self.summary_progress = (done, total);
        self.summary_gen += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::BufWriter;
    use std::sync::mpsc::Receiver;

    use tl_format::{Header, PageInfo, Writer};

    use super::*;

    /// A new empty folder in the temp folder.
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tl-viewer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `rec/<folder>/<name>`.
    fn key(folder: &str, name: &str, size: u64, mtime_ms: i64) -> FileKey {
        FileKey {
            path: Path::new("rec").join(folder).join(name),
            size,
            mtime_ms,
        }
    }

    fn summary(car: &str, class: Option<&str>) -> RecordingSummary {
        RecordingSummary {
            game: "acr".into(),
            car: car.into(),
            track: "Stage".into(),
            class: class.map(str::to_string),
            start_unix_ms: 1_700_000_000_123,
            run_count: 3,
            finished: vec![
                RunTime {
                    index: 0,
                    time: 123.456,
                },
                RunTime {
                    index: 2,
                    time: 0.1 + 0.2,
                },
            ],
        }
    }

    #[test]
    fn cache_round_trip() {
        let mut cache = Cache::default();
        let a = key("ACR", "a.tlr", 10, 1000);
        let b = key("ACR", "b.tlr", 20, 2000);
        cache.insert(&a, Ok(summary("Skoda Fabia RS Rally2", Some("Rally2"))));
        cache.insert(&b, Err("broken".into()));
        let back = Cache::from_json(&cache.to_json()).unwrap();
        assert_eq!(back.entries, cache.entries);
        assert!(!back.dirty);

        // Through a file, replacing an older one.
        let dir = temp_dir("summary-cache");
        let path = dir.join("cache.json");
        std::fs::write(&path, b"old").unwrap();
        cache.save_if_dirty(&path);
        assert!(!cache.dirty);
        assert_eq!(Cache::load(&path).entries, cache.entries);
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        assert!(!Path::new(&tmp).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupt_missing_or_old_cache_is_empty() {
        assert!(Cache::from_json(b"{ not json").is_none());
        assert!(Cache::from_json(br#"{"version":0,"entries":[]}"#).is_none());
        let missing = std::env::temp_dir().join("tl-viewer-no-such-cache.json");
        assert!(Cache::load(&missing).entries.is_empty());
        let dir = temp_dir("summary-corrupt");
        let path = dir.join("cache.json");
        std::fs::write(&path, b"\0\0garbage").unwrap();
        assert!(Cache::load(&path).entries.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn entries_go_stale_on_size_mtime_or_runs_version() {
        let mut cache = Cache::default();
        let k = key("ACR", "a.tlr", 10, 1000);
        cache.insert(&k, Ok(summary("Car", None)));
        assert!(cache.fresh(&k).is_some());
        assert!(cache.fresh(&key("ACR", "a.tlr", 11, 1000)).is_none());
        assert!(cache.fresh(&key("ACR", "a.tlr", 10, 1001)).is_none());
        assert!(cache.fresh(&key("ACR", "b.tlr", 10, 1000)).is_none());
        // Made with older run splitting rules of the game.
        let e = cache.entries.get_mut(&k.path).unwrap();
        assert_eq!(e.runs_version, tl_games::runs_version("acr"));
        e.runs_version -= 1;
        assert!(cache.fresh(&k).is_none());
    }

    #[test]
    fn pruning_keeps_other_folders() {
        let mut cache = Cache::default();
        let listed = key("ACR", "a.tlr", 1, 1);
        let gone = key("LMU", "b.tlr", 1, 1);
        let other = FileKey {
            path: Path::new("old").join("ACR").join("c.tlr"),
            ..key("ACR", "c.tlr", 1, 1)
        };
        for k in [&listed, &gone, &other] {
            cache.insert(k, Err("x".into()));
        }
        cache.dirty = false;
        cache.prune(Path::new("rec"), &HashSet::from([listed.path.as_path()]));
        assert!(cache.dirty);
        let mut left: Vec<&PathBuf> = cache.entries.keys().collect();
        left.sort();
        assert_eq!(left, [&other.path, &listed.path]);
    }

    /// An ACR recording with its pages and no frames (no runs).
    fn write_acr(path: &Path, car: &str) -> FileKey {
        let header = Header {
            qpc_frequency: 1_000_000,
            start_qpc: 0,
            start_unix_ms: 0,
            pages: [("physics", 800), ("graphics", 1588), ("static", 820)]
                .iter()
                .enumerate()
                .map(|(i, (name, size))| PageInfo {
                    id: i as u16,
                    name: (*name).into(),
                    size: *size,
                })
                .collect(),
            meta: vec![
                ("game".into(), "acr".into()),
                ("layout".into(), "acc-1.8".into()),
                ("car".into(), car.into()),
                ("track".into(), "Test Stage".into()),
            ],
        };
        Writer::new(BufWriter::new(File::create(path).unwrap()), &header, 1)
            .unwrap()
            .finish(&[])
            .unwrap();
        let meta = std::fs::metadata(path).unwrap();
        FileKey {
            path: path.to_path_buf(),
            size: meta.len(),
            mtime_ms: crate::files::unix_ms(meta.modified().unwrap()),
        }
    }

    fn next(rx: &Receiver<Msg>) -> Msg {
        rx.recv_timeout(Duration::from_secs(20)).unwrap()
    }

    /// Messages of a job up to its last result: the cached items, then
    /// every computed path.
    fn collect(rx: &Receiver<Msg>, seq: u64) -> (Vec<(PathBuf, Summary)>, Vec<PathBuf>) {
        let (mut cached, mut computed) = (Vec::new(), Vec::new());
        loop {
            match next(rx) {
                Msg::Summaries {
                    seq: s,
                    items,
                    done,
                    total,
                } => {
                    assert_eq!(s, seq);
                    assert_eq!(done, items.len());
                    cached = items;
                    if done == total {
                        return (cached, computed);
                    }
                }
                Msg::Summary {
                    seq: s,
                    path,
                    result,
                    done,
                    total,
                } => {
                    assert_eq!(s, seq);
                    let s = (*result).unwrap();
                    assert_eq!((s.game.as_str(), s.run_count), ("acr", 0));
                    computed.push(path);
                    if done == total {
                        return (cached, computed);
                    }
                }
                _ => panic!("unexpected message"),
            }
        }
    }

    #[test]
    fn worker_computes_then_serves_from_cache() {
        let dir = temp_dir("summary-worker");
        let root = dir.join("rec");
        std::fs::create_dir_all(root.join("ACR")).unwrap();
        let older = write_acr(&root.join("ACR").join("a.tlr"), "Car A");
        let mut newer = write_acr(&root.join("ACR").join("b.tlr"), "Car B");
        newer.mtime_ms = older.mtime_ms + 1; // keys only: the newest goes first
        let keys = vec![older.clone(), newer.clone()];
        let cache = dir.join("cache.json");
        let ctx = egui::Context::default();

        // First run: both are read, newest first, and the cache is saved.
        let (tx, rx) = channel();
        let worker = SummaryWorker::start(tx, ctx.clone(), cache.clone());
        worker.submit(1, root.clone(), keys.clone());
        let (cached, computed) = collect(&rx, 1);
        assert!(cached.is_empty());
        assert_eq!(computed, [newer.path.clone(), older.path.clone()]);
        drop(worker);

        // A new worker serves both from the saved cache.
        let (tx, rx) = channel();
        let worker = SummaryWorker::start(tx, ctx.clone(), cache.clone());
        worker.submit(1, root.clone(), keys.clone());
        let (cached, computed) = collect(&rx, 1);
        assert!(computed.is_empty());
        assert_eq!(cached.len(), 2);
        assert!(cached.iter().all(|(_, s)| s.is_ok()));
        drop(worker);

        // A newer listing cancels the older job before its next file.
        let (tx, rx) = channel();
        let worker = SummaryWorker::start(tx, ctx, dir.join("other-cache.json"));
        worker.set_paused(true);
        worker.submit(1, root.clone(), keys.clone());
        match next(&rx) {
            Msg::Summaries { seq: 1, items, .. } => assert!(items.is_empty()),
            _ => panic!("expected the cached summaries of job 1"),
        }
        worker.submit(2, root.clone(), keys);
        worker.set_paused(false);
        let (cached, computed) = collect(&rx, 2);
        assert!(cached.is_empty());
        assert_eq!(computed.len(), 2);
        assert!(rx.try_recv().is_err());
        drop(worker);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn viewer_keeps_listed_summaries_and_ignores_old_listings() {
        let mut v = Viewer::for_bench(Vec::new(), Vec::new());
        let ctx = egui::Context::default();
        let (a, b) = (PathBuf::from("a.tlr"), PathBuf::from("b.tlr"));
        v.summaries.insert(a.clone(), Ok(summary("A", None)));
        v.summaries.insert(b.clone(), Err("x".into()));
        v.list_seq = 2;
        let file = FileEntry {
            path: a.clone(),
            ..FileEntry::default()
        };
        let gen0 = v.summary_gen;
        v.tx.send(Msg::Listed {
            seq: 2,
            files: vec![file],
        })
        .unwrap();
        v.receive(&ctx);
        assert_eq!(v.summaries.keys().collect::<Vec<_>>(), [&a]);
        assert_eq!(v.summary_progress, (0, 1));
        assert!(v.summary_gen > gen0);

        // A result of an older listing is dropped; the newest is taken.
        let one = |seq, result: Summary| Msg::Summary {
            seq,
            path: a.clone(),
            result: Box::new(result),
            done: 1,
            total: 1,
        };
        v.tx.send(one(1, Err("old".into()))).unwrap();
        v.receive(&ctx);
        assert!(v.summaries[&a].is_ok());
        let gen1 = v.summary_gen;
        v.tx.send(one(2, Err("new".into()))).unwrap();
        v.receive(&ctx);
        assert_eq!(v.summaries[&a], Err("new".to_string()));
        assert_eq!(v.summary_progress, (1, 1));
        assert!(v.summary_gen > gen1);
    }
}
