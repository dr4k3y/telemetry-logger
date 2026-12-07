use std::fs::File;
use std::io::BufWriter;
use std::sync::mpsc::Receiver;

use tl_format::{Header, PageInfo, Writer};

use super::*;
use crate::tests::util;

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
        ..util::summary("acr", "Stage", car, class, 1_700_000_000_123, &[])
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
