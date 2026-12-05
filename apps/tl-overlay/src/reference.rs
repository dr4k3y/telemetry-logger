//! Loading the reference from recordings, on a background thread (lowered
//! priority: never competes with the game).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use anyhow::{Context, Result};
use tl_live::{RefLap, RefSource, SavedRef, best_finished_run};
use tl_win::ui::Waker;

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
    /// Start the thread; `waker` wakes the message loop when a result is ready.
    pub fn start(waker: Waker) -> std::io::Result<Self> {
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
                    waker.wake();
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

    fn fastest_in(&mut self, dir: &Path, stage: &str) -> Loaded {
        let mut files = Vec::new();
        collect(dir, 1, &mut files);
        let mut best: Option<(PathBuf, RefLap)> = None;
        let mut read = 0;
        for path in files {
            // The header is cheap: open only recordings of the stage.
            let same =
                tl_analysis::read_info(&path).is_some_and(|i| i.stage.as_deref() == Some(stage));
            if !same {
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

/// `.tlr` files in `dir` and down to `depth` levels of subfolders.
fn collect(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                collect(&p, depth - 1, out);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("tlr")) {
            out.push(p);
        }
    }
}
