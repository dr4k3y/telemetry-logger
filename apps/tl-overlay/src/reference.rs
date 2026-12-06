//! Loading the reference from recordings, on a background thread (lowered
//! priority: never competes with the game).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use anyhow::{Context, Result};
use tl_live::{RefLap, RefSource, SavedRef, best_finished_run};

/// What to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// No saved reference (the session's best only).
    None,
    /// The fastest run of this recording.
    File(PathBuf),
    /// The fastest run of `stage` among the recordings in `dir`.
    Folder { dir: PathBuf, stage: String },
}

/// Result of a request.
pub struct Loaded {
    pub saved: Option<SavedRef>,
    /// What happened, for the log.
    pub note: String,
}

/// Loads references on its own thread; only the newest request counts.
pub struct Loader {
    tx: Sender<(u64, Request)>,
    rx: Receiver<(u64, Loaded)>,
    last: Option<Request>,
    current: u64,
}

impl Loader {
    /// Start the thread; `wake` wakes the message loop when a result is ready.
    pub fn start(wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (tx, requests) = channel::<(u64, Request)>();
        let (results, rx) = channel();
        std::thread::Builder::new()
            .name("tl-overlay-reference".into())
            .spawn(move || {
                // Decoding recordings must never compete with the game.
                let _ = tl_win::thread::set_background_mode(true);
                let mut cache = Cache::default();
                while let Ok(mut next) = requests.recv() {
                    // Only the newest request matters.
                    while let Ok(newer) = requests.try_recv() {
                        next = newer;
                    }
                    let (id, req) = next;
                    let loaded = cache.load(&req);
                    if results.send((id, loaded)).is_err() {
                        return;
                    }
                    wake();
                }
            })?;
        Ok(Self {
            tx,
            rx,
            last: None,
            current: 0,
        })
    }

    /// Ask for `req` unless it is what was asked last.
    pub fn request(&mut self, req: Request) {
        if self.last.as_ref() == Some(&req) {
            return;
        }
        self.current += 1;
        self.last = Some(req.clone());
        let _ = self.tx.send((self.current, req));
    }

    /// Forget the last request, so the same one is loaded again (the file
    /// may have changed).
    pub fn reload(&mut self) {
        if let Some(req) = self.last.take() {
            self.request(req);
        }
    }

    /// The result of the newest request, once ready.
    pub fn try_recv(&mut self) -> Option<Loaded> {
        let mut out = None;
        while let Ok((id, loaded)) = self.rx.try_recv() {
            if id == self.current {
                out = Some(loaded);
            }
        }
        out
    }
}

/// Stage and fastest finished run of a recording.
type Best = Option<(String, RefLap)>;

/// Best run of each recording read so far, by path (valid while its size and
/// modification time stay the same).
#[derive(Default)]
struct Cache {
    files: HashMap<PathBuf, (u64, Option<SystemTime>, Best)>,
    /// Stage from the header of each recording, by path (same validity).
    stages: HashMap<PathBuf, (u64, Option<SystemTime>, Option<String>)>,
}

impl Cache {
    fn load(&mut self, req: &Request) -> Loaded {
        match req {
            Request::None => Loaded {
                saved: None,
                note: "reference: best run of the session".into(),
            },
            Request::File(path) => match self.best_of(path) {
                Ok(Some((stage, lap))) => Loaded {
                    note: format!(
                        "reference: {} ({stage}, {:.3} s)",
                        path.display(),
                        lap.total()
                    ),
                    saved: Some(SavedRef {
                        stage,
                        lap,
                        source: RefSource::File,
                    }),
                },
                Ok(None) => Loaded {
                    saved: None,
                    note: format!("reference: {} has no finished run", path.display()),
                },
                Err(e) => Loaded {
                    saved: None,
                    note: format!("reference: {e:#}"),
                },
            },
            Request::Folder { dir, stage } => self.fastest_in(dir, stage),
        }
    }

    /// Stage and fastest finished run of the recording at `path`.
    fn best_of(&mut self, path: &Path) -> Result<Best> {
        let meta =
            std::fs::metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
        let key = (meta.len(), meta.modified().ok());
        if let Some((len, modified, best)) = self.files.get(path)
            && (*len, *modified) == key
        {
            return Ok(best.clone());
        }
        let (rec, _) = tl_games::open_recording(path, &[])?;
        let best = rec.stage().and_then(|stage| {
            let lap = RefLap::from_run(best_finished_run(&rec)?)?;
            Some((stage, lap))
        });
        self.files
            .insert(path.to_path_buf(), (key.0, key.1, best.clone()));
        Ok(best)
    }

    /// Drop entries of recordings that are no longer listed.
    fn forget_unlisted(&mut self, listed: &[(PathBuf, u64, Option<SystemTime>)]) {
        let keep: HashSet<&Path> = listed.iter().map(|(p, ..)| p.as_path()).collect();
        self.files.retain(|p, _| keep.contains(p.as_path()));
        self.stages.retain(|p, _| keep.contains(p.as_path()));
    }

    /// Stage from the header of the recording at `path`, read again only
    /// when its size or modification time changed.
    fn stage_of(&mut self, path: &Path, len: u64, modified: Option<SystemTime>) -> Option<String> {
        if let Some((l, m, stage)) = self.stages.get(path)
            && (*l, *m) == (len, modified)
        {
            return stage.clone();
        }
        let stage = tl_analysis::read_info(path).and_then(|i| i.stage);
        self.stages
            .insert(path.to_path_buf(), (len, modified, stage.clone()));
        stage
    }

    fn fastest_in(&mut self, dir: &Path, stage: &str) -> Loaded {
        let files: Vec<(PathBuf, u64, Option<SystemTime>)> = tl_analysis::find_recordings(dir, 1)
            .into_iter()
            .map(|(path, meta)| (path, meta.len(), meta.modified().ok()))
            .collect();
        self.forget_unlisted(&files);
        let mut best: Option<(PathBuf, RefLap)> = None;
        let mut read = 0;
        for (path, len, modified) in files {
            // The header is cheap: open only recordings of the stage.
            if self.stage_of(&path, len, modified).as_deref() != Some(stage) {
                continue;
            }
            read += 1;
            if let Ok(Some((s, lap))) = self.best_of(&path)
                && s == stage
                && best.as_ref().is_none_or(|(_, b)| lap.total() < b.total())
            {
                best = Some((path, lap));
            }
        }
        match best {
            Some((path, lap)) => Loaded {
                note: format!(
                    "reference: fastest of {read} recording(s) of {stage}: {} ({:.3} s)",
                    path.display(),
                    lap.total()
                ),
                saved: Some(SavedRef {
                    stage: stage.to_string(),
                    lap,
                    source: RefSource::Folder,
                }),
            },
            None => Loaded {
                saved: None,
                note: format!(
                    "reference: no finished run of {stage} in {} ({read} recording(s))",
                    dir.display()
                ),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn newest_request_wins() {
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        let a = dir.join(format!("missing-a-{pid}.tlr"));
        let b = dir.join(format!("missing-b-{pid}.tlr"));
        let (wake_tx, wake_rx) = channel();
        let mut loader = Loader::start(move || {
            let _ = wake_tx.send(());
        })
        .unwrap();
        loader.request(Request::File(a));
        loader.request(Request::File(b));

        // The first wake may belong to request a, which is then dropped.
        let deadline = Instant::now() + Duration::from_secs(5);
        let loaded = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            wake_rx.recv_timeout(left).expect("no result for request b");
            if let Some(loaded) = loader.try_recv() {
                break loaded;
            }
        };
        assert!(loaded.note.contains("missing-b"), "{}", loaded.note);
        assert!(!loaded.note.contains("missing-a"), "{}", loaded.note);
    }

    #[test]
    fn cached_best_is_used_until_the_file_changes() {
        let path =
            std::env::temp_dir().join(format!("tl-overlay-cache-{}.tlr", std::process::id()));
        std::fs::write(&path, b"not a recording").unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        let lap = RefLap::from_samples([(0.0, 0.0), (10.0, 100.0)], 10.0).unwrap();
        let mut cache = Cache::default();
        cache.files.insert(
            path.clone(),
            (
                meta.len(),
                meta.modified().ok(),
                Some(("stage".to_string(), lap.clone())),
            ),
        );
        // The file is not a recording, so this only works from the cache.
        assert_eq!(
            cache.best_of(&path).unwrap(),
            Some(("stage".to_string(), lap))
        );

        // A new size makes the entry stale: the file is read and fails.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b" more")
            .unwrap();
        assert!(cache.best_of(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unlisted_paths_are_dropped() {
        let lap = RefLap::from_samples([(0.0, 0.0), (10.0, 100.0)], 10.0).unwrap();
        let (a, b) = (PathBuf::from("a.tlr"), PathBuf::from("b.tlr"));
        let mut cache = Cache::default();
        for p in [&a, &b] {
            cache
                .files
                .insert(p.clone(), (1, None, Some(("s".into(), lap.clone()))));
            cache.stages.insert(p.clone(), (1, None, Some("s".into())));
        }
        cache.forget_unlisted(&[(a.clone(), 1, None)]);
        assert!(cache.files.contains_key(&a) && !cache.files.contains_key(&b));
        assert!(cache.stages.contains_key(&a) && !cache.stages.contains_key(&b));
    }

    #[test]
    fn cached_stage_is_used_until_the_file_changes() {
        let path =
            std::env::temp_dir().join(format!("tl-overlay-stage-{}.tlr", std::process::id()));
        std::fs::write(&path, b"not a recording").unwrap();
        let mut cache = Cache::default();
        let modified = std::fs::metadata(&path).unwrap().modified().ok();
        cache
            .stages
            .insert(path.clone(), (15, modified, Some("cached".into())));
        // Same size and time: the header is not read.
        assert_eq!(
            cache.stage_of(&path, 15, modified).as_deref(),
            Some("cached")
        );
        // A new size forces a read, which finds no stage.
        assert_eq!(cache.stage_of(&path, 20, modified), None);
        assert_eq!(cache.stages[&path].0, 20);
        let _ = std::fs::remove_file(&path);
    }
}
