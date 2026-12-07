//! Models of the recordings panel: the leaderboard of a stage and the rows of
//! the session list. Pure functions, no UI.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tl_analysis::stage_key_of;
use tl_games::RecordingSummary;
use tl_widgets::MISSING;

use crate::labels::{format_clock, format_date};
use crate::loading::RunPick;

/// Which cars a leaderboard shows.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub(crate) enum CarFilter {
    #[default]
    All,
    Class(String),
    Car(String),
}

/// The stage and car filter chosen for one game.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub(crate) struct BoardChoice {
    pub track: Option<String>,
    pub filter: CarFilter,
}

/// One leaderboard line: the best run of one car.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub car: String,
    pub class: Option<String>,
    pub time: f32,
    /// Seconds behind the first row.
    pub gap: f32,
    pub path: PathBuf,
    pub run: RunPick,
    pub start_unix_ms: i64,
}

/// Tracks of `game` with their recording counts, from file headers.
/// `files` yields `(game, track)` pairs. Empty tracks are skipped; the result
/// is sorted by name, ignoring case.
pub(crate) fn tracks<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    game: &str,
) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (g, track) in files {
        let track = track.trim();
        if g == game && !track.is_empty() {
            *counts.entry(track.to_string()).or_default() += 1;
        }
    }
    let mut out: Vec<_> = counts.into_iter().collect();
    out.sort_by_cached_key(|(t, _)| (t.to_lowercase(), t.clone()));
    out
}

/// Whether `s` was recorded on `track` of `game`.
fn on_stage(s: &RecordingSummary, game: &str, track: &str) -> bool {
    s.game == game && s.stage().is_some() && s.stage() == stage_key_of(game, track)
}

/// Cars with a recording on the stage, sorted by name, without duplicates.
pub(crate) fn cars<'a>(
    s: impl IntoIterator<Item = &'a RecordingSummary>,
    game: &str,
    track: &str,
) -> Vec<String> {
    let mut out: Vec<String> = s
        .into_iter()
        .filter(|s| on_stage(s, game, track) && !s.car.is_empty())
        .map(|s| s.car.clone())
        .collect();
    out.sort_by_cached_key(|c| (c.to_lowercase(), c.clone()));
    out.dedup();
    out
}

fn passes(s: &RecordingSummary, filter: &CarFilter) -> bool {
    match filter {
        CarFilter::All => true,
        CarFilter::Class(c) => s.class.as_deref() == Some(c),
        CarFilter::Car(c) => &s.car == c,
    }
}

/// The leaderboard of a stage: one row per car with its best finished run
/// over all files, fastest first. A tie goes to the earlier recording.
pub(crate) fn rows<'a>(
    s: impl IntoIterator<Item = (&'a Path, &'a RecordingSummary)>,
    game: &str,
    track: &str,
    filter: &CarFilter,
) -> Vec<Row> {
    let mut best: HashMap<&str, Row> = HashMap::new();
    for (path, s) in s {
        if !on_stage(s, game, track) || !passes(s, filter) {
            continue;
        }
        let Some(run) = s.best() else { continue };
        let row = Row {
            car: s.car.clone(),
            class: s.class.clone(),
            time: run.time,
            gap: 0.0,
            path: path.to_path_buf(),
            run: RunPick {
                index: run.index,
                time: run.time,
            },
            start_unix_ms: s.start_unix_ms,
        };
        match best.get_mut(s.car.as_str()) {
            Some(old) if beats(&row, old) => *old = row,
            Some(_) => {}
            None => {
                best.insert(&s.car, row);
            }
        }
    }
    let mut out: Vec<Row> = best.into_values().collect();
    out.sort_by(|a, b| {
        a.time
            .total_cmp(&b.time)
            .then(a.start_unix_ms.cmp(&b.start_unix_ms))
            .then_with(|| a.car.cmp(&b.car))
    });
    if let Some(first) = out.first().map(|r| r.time) {
        for r in &mut out {
            r.gap = r.time - first;
        }
    }
    out
}

/// Whether `a` is a better result than `b` (faster, or equal and earlier).
fn beats(a: &Row, b: &Row) -> bool {
    a.time < b.time || (a.time == b.time && a.start_unix_ms < b.start_unix_ms)
}

/// The texts of one line of the session list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionRow {
    pub stage: String,
    pub car: String,
    pub class: String,
    pub date: String,
    pub best: String,
}

/// The line for one recording. `track`, `car` and `start_unix_ms` come from
/// the file header, `summary` from the worker (`None`: not computed yet).
/// Class and best show "…" while waiting, "?" for an unknown class and MISSING
/// for no finished run or a failed summary.
pub(crate) fn session_row(
    track: Option<&str>,
    car: Option<&str>,
    start_unix_ms: Option<i64>,
    summary: Option<&Result<RecordingSummary, String>>,
    offset_s: i64,
) -> SessionRow {
    let text = |v: Option<&str>| match v.map(str::trim) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => MISSING.to_string(),
    };
    let (class, best) = match summary {
        None => ("…".to_string(), "…".to_string()),
        Some(Err(_)) => ("?".to_string(), MISSING.to_string()),
        Some(Ok(s)) => (
            s.class.clone().unwrap_or_else(|| "?".to_string()),
            s.best()
                .map_or_else(|| MISSING.to_string(), |r| format_clock(r.time)),
        ),
    };
    SessionRow {
        stage: text(track),
        car: text(car),
        class,
        date: start_unix_ms
            .filter(|ms| *ms > 0)
            .map_or_else(|| MISSING.to_string(), |ms| format_date(ms, offset_s)),
        best,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tl_games::RunTime;

    fn summary(car: &str, class: Option<&str>, start: i64, times: &[f32]) -> RecordingSummary {
        RecordingSummary {
            game: "acr".into(),
            car: car.into(),
            track: "Monza".into(),
            class: class.map(str::to_string),
            start_unix_ms: start,
            run_count: times.len(),
            finished: times
                .iter()
                .enumerate()
                .map(|(index, &time)| RunTime { index, time })
                .collect(),
        }
    }

    fn board(items: &[(&str, RecordingSummary)], filter: &CarFilter) -> Vec<Row> {
        rows(
            items.iter().map(|(p, s)| (Path::new(p), s)),
            "acr",
            "Monza",
            filter,
        )
    }

    #[test]
    fn tracks_are_counted_per_game() {
        let files = [
            ("acr", "Monza"),
            ("acr", "monza ring"),
            ("acr", "Monza"),
            ("lmu", "Monza"),
            ("acr", " "),
        ];
        assert_eq!(
            tracks(files, "acr"),
            vec![("Monza".to_string(), 2), ("monza ring".to_string(), 1)]
        );
        assert_eq!(tracks(files, "lmu"), vec![("Monza".to_string(), 1)]);
    }

    #[test]
    fn best_per_car_across_files() {
        let items = [
            ("a", summary("Lancia", Some("H1"), 10, &[130.0, 125.5])),
            ("b", summary("Lancia", Some("H1"), 20, &[126.0])),
            ("c", summary("Audi", Some("S"), 30, &[120.0, 121.0])),
        ];
        let r = board(&items, &CarFilter::All);
        assert_eq!(r.len(), 2);
        assert_eq!(
            (r[0].car.as_str(), r[0].time, r[0].gap),
            ("Audi", 120.0, 0.0)
        );
        assert_eq!(r[1].car, "Lancia");
        assert_eq!(r[1].path, Path::new("a"));
        let pick = RunPick {
            index: 1,
            time: 125.5,
        };
        assert_eq!(r[1].run, pick);
        assert!((r[1].gap - 5.5).abs() < 1e-4);
    }

    #[test]
    fn unfinished_and_other_stages_are_ignored() {
        let mut other = summary("Audi", None, 1, &[100.0]);
        other.track = "Imola".into();
        let items = [("a", summary("Lancia", None, 1, &[])), ("b", other)];
        assert!(board(&items, &CarFilter::All).is_empty());
    }

    #[test]
    fn filters() {
        let items = [
            ("a", summary("Lancia", Some("H1"), 1, &[130.0])),
            ("b", summary("Audi", Some("S"), 2, &[120.0])),
            ("c", summary("Mystery", None, 3, &[110.0])),
        ];
        assert_eq!(board(&items, &CarFilter::All).len(), 3);
        let r = board(&items, &CarFilter::Class("H1".into()));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].car, "Lancia");
        assert!(board(&items, &CarFilter::Class("B1".into())).is_empty());
        let r = board(&items, &CarFilter::Car("Mystery".into()));
        assert_eq!((r.len(), r[0].class.clone()), (1, None));
    }

    #[test]
    fn a_tie_goes_to_the_earlier_date() {
        let items = [
            ("late", summary("Lancia", None, 20, &[100.0])),
            ("early", summary("Lancia", None, 10, &[100.0])),
            ("other", summary("Audi", None, 5, &[100.0])),
        ];
        let r = board(&items, &CarFilter::All);
        assert_eq!(r[0].car, "Audi");
        assert_eq!(r[1].path, Path::new("early"));
    }

    #[test]
    fn car_list() {
        let a = summary("Lancia", None, 1, &[]);
        let b = summary("audi", None, 2, &[]);
        let c = summary("Lancia", None, 3, &[]);
        let mut d = summary("Other", None, 4, &[]);
        d.track = "Imola".into();
        assert_eq!(cars([&a, &b, &c, &d], "acr", "Monza"), ["audi", "Lancia"]);
    }

    #[test]
    fn session_row_states() {
        let ok = Ok(summary("Lancia", Some("H1"), 0, &[125.5, 130.0]));
        let r = session_row(Some("Monza"), Some("Lancia"), Some(1), Some(&ok), 3600);
        assert_eq!(
            r,
            SessionRow {
                stage: "Monza".into(),
                car: "Lancia".into(),
                class: "H1".into(),
                date: "1970-01-01 01:00".into(),
                best: "2:05.500".into(),
            }
        );
        let waiting = session_row(Some("Monza"), None, None, None, 0);
        assert_eq!((waiting.class.as_str(), waiting.best.as_str()), ("…", "…"));
        assert_eq!(
            (waiting.car.as_str(), waiting.date.as_str()),
            (MISSING, MISSING)
        );
        let unknown = Ok(summary("X", None, 0, &[]));
        let r = session_row(None, Some("X"), Some(1), Some(&unknown), 0);
        assert_eq!(
            (r.stage.as_str(), r.class.as_str(), r.best.as_str()),
            (MISSING, "?", MISSING)
        );
        let failed = Err("bad".to_string());
        let r = session_row(None, None, None, Some(&failed), 0);
        assert_eq!((r.class.as_str(), r.best.as_str()), ("?", MISSING));
    }
}
