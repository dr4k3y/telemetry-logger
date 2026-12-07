//! Names and labels of runs, files and channels.

use std::path::Path;

use tl_analysis::{Channel, Run, fastest_finished};

use crate::loading::Open;

/// Recording and run index of the fastest finished run of all open recordings.
pub(crate) fn fastest_run(opens: &[Open]) -> Option<(usize, usize)> {
    let runs = opens.iter().enumerate().flat_map(|(fi, o)| {
        o.rec
            .runs
            .iter()
            .enumerate()
            .map(move |(i, r)| ((fi, i), r))
    });
    fastest_finished(runs, |x| x.1).map(|(k, _)| k)
}

pub(crate) fn run_label(name: &str, run: &Run) -> String {
    match run.clock_zero {
        Some(_) => format!(
            "{name}: {}  {:.2} km",
            format_clock(run.stage_time),
            run.length / 1000.0
        ),
        None => format!("{name}: not started"),
    }
}

/// "Run 2" with one recording open, "B2" (recording B, run 2) when comparing.
pub(crate) fn run_name(noun: &str, file: usize, run: usize, multi: bool) -> String {
    if multi {
        format!("{}{}", file_letter(file), run + 1)
    } else {
        format!("{noun} {}", run + 1)
    }
}

pub(crate) fn file_letter(i: usize) -> char {
    char::from(b'A' + (i % 26) as u8)
}

pub(crate) fn format_clock(s: f32) -> String {
    let m = (s / 60.0).floor();
    format!("{}:{:06.3}", m as u32, s - m * 60.0)
}

/// Gap to the leader as "+1.234".
pub(crate) fn format_gap(s: f32) -> String {
    format!("+{s:.3}")
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date (year, month, day) of a day count since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// "YYYY-MM-DD HH:MM" of a Unix time in milliseconds, shifted by the local
/// UTC offset `offset_s`.
pub(crate) fn format_date(unix_ms: i64, offset_s: i64) -> String {
    let secs = unix_ms.div_euclid(1000) + offset_s;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// "YYYY-MM-DD" of a Unix time in milliseconds: [`format_date`] without the
/// time of day.
pub(crate) fn format_day(unix_ms: i64, offset_s: i64) -> String {
    let mut day = format_date(unix_ms, offset_s);
    day.truncate(day.find(' ').unwrap_or(day.len()));
    day
}

/// UTC offset in seconds from the local clock `local` and the Unix time
/// `now_unix_s`, rounded to 15 minutes.
fn offset_from(local: &tl_win::time::LocalTime, now_unix_s: i64) -> i64 {
    let days = days_from_civil(
        i64::from(local.year),
        i64::from(local.month),
        i64::from(local.day),
    );
    let local_s = days * 86_400
        + i64::from(local.hour) * 3600
        + i64::from(local.minute) * 60
        + i64::from(local.second);
    let diff = local_s - now_unix_s;
    (diff as f64 / 900.0).round() as i64 * 900
}

/// Local UTC offset in seconds (0 when the clock is unavailable).
pub(crate) fn local_offset_s() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    offset_from(&tl_win::time::local_time(), now)
}

pub(crate) fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// `name [unit]`, or just the name for unitless channels.
pub(crate) fn channel_label(ch: &Channel) -> String {
    if ch.unit.is_empty() {
        ch.name.clone()
    } else {
        format!("{} [{}]", ch.name, ch.unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use tl_analysis::ValueKind;

    use crate::tests::util::run;

    #[test]
    fn dates() {
        assert_eq!(format_date(0, 0), "1970-01-01 00:00");
        // 2024-02-29 12:34:56 UTC.
        assert_eq!(format_date(1_709_210_096_000, 0), "2024-02-29 12:34");
        assert_eq!(format_date(1_709_210_096_000, 2 * 3600), "2024-02-29 14:34");
        assert_eq!(format_date(86_399_000, 3600), "1970-01-02 00:59");
        assert_eq!(format_date(0, -19_800), "1969-12-31 18:30");
    }

    #[test]
    fn civil_round_trip() {
        for z in [-800_000, -1, 0, 19_782, 2_932_896] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
    }

    #[test]
    fn offset_is_rounded_to_a_quarter_hour() {
        let local = tl_win::time::LocalTime {
            year: 1970,
            month: 1,
            day: 1,
            hour: 2,
            minute: 0,
            second: 7,
        };
        // Local clock 02:00:07 while UTC is 0 s or 10 s into the day.
        assert_eq!(offset_from(&local, 0), 7200);
        assert_eq!(offset_from(&local, 10), 7200);
        assert_eq!(local_offset_s() % 900, 0);
    }

    #[test]
    fn gaps() {
        assert_eq!(format_gap(1.2341), "+1.234");
        assert_eq!(format_gap(0.0), "+0.000");
    }

    #[test]
    fn labels() {
        assert_eq!(format_clock(0.0), "0:00.000");
        assert_eq!(format_clock(83.25), "1:23.250");
        assert_eq!(run_name("Lap", 0, 2, false), "Lap 3");
        assert_eq!(run_name("Lap", 1, 0, true), "B1");
        assert_eq!(file_letter(27), 'B');
        assert_eq!(file_name(&PathBuf::from(r"C:\x\a.tlr")), "a.tlr");
        let r = run(0, 0..3, true, 61.5);
        assert_eq!(run_label("Run 1", &r), "Run 1: 1:01.500  1.23 km");
        let mut ch = Channel {
            page: "p",
            group: "g",
            name: "speed".into(),
            offset: 0,
            kind: ValueKind::F32,
            unit: "km/h",
            scale: 1.0,
            add: 0.0,
        };
        assert_eq!(channel_label(&ch), "speed [km/h]");
        ch.unit = "";
        assert_eq!(channel_label(&ch), "speed");
    }
}
