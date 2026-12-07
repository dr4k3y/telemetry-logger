//! Helpers for time series: splitting into runs, resampling, monotonic
//! distance and min/max decimation for plotting long recordings.

use std::ops::Range;

/// Split `0..len` into consecutive ranges. A new range starts at every index
/// `i` in `1..len` for which `is_break(i)` is true.
pub fn split_at(len: usize, mut is_break: impl FnMut(usize) -> bool) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..len {
        if is_break(i) {
            out.push(start..i);
            start = i;
        }
    }
    if len > 0 {
        out.push(start..len);
    }
    out
}

/// Linearly interpolate `(src_t, src_v)` at the times `dst_t` (both sorted).
/// Across gaps longer than `max_gap` the nearest sample is used instead, so a
/// restart is not smeared over the pause before it.
pub fn interpolate(src_t: &[f64], src_v: &[f32], dst_t: &[f64], max_gap: f64) -> Vec<f32> {
    if src_t.is_empty() {
        return vec![f32::NAN; dst_t.len()];
    }
    let mut j = 0;
    dst_t
        .iter()
        .map(|&t| {
            while j + 1 < src_t.len() && src_t[j + 1] <= t {
                j += 1;
            }
            if t <= src_t[0] {
                return src_v[0];
            }
            if j + 1 >= src_t.len() {
                return src_v[j];
            }
            let (t0, t1) = (src_t[j], src_t[j + 1]);
            if t1 - t0 > max_gap {
                return if t - t0 <= t1 - t {
                    src_v[j]
                } else {
                    src_v[j + 1]
                };
            }
            let a = ((t - t0) / (t1 - t0)) as f32;
            src_v[j] + (src_v[j + 1] - src_v[j]) * a
        })
        .collect()
}

/// Running maximum, so distance never goes backwards (reversing, noise) and
/// can be used as a sorted x axis.
pub fn running_max(v: impl IntoIterator<Item = f64>) -> Vec<f64> {
    running_max_from(f64::NEG_INFINITY, v)
}

/// [`running_max`] that starts at `start` instead of minus infinity. NaN
/// values are skipped, so they never reach the output.
pub fn running_max_from(start: f64, v: impl IntoIterator<Item = f64>) -> Vec<f64> {
    let mut m = start;
    v.into_iter()
        .map(|x| {
            m = m.max(x);
            m
        })
        .collect()
}

/// Time at which a run first reached distance `d` (`x_dist` sorted, linear
/// interpolation). `None` outside the distance driven.
pub fn time_at_distance(x_dist: &[f64], x_time: &[f64], d: f64) -> Option<f64> {
    let i = x_dist.partition_point(|&v| v < d);
    if i == 0 || i >= x_dist.len() {
        return (i == 0 && x_dist.first() == Some(&d)).then(|| x_time[0]);
    }
    let (d0, d1) = (x_dist[i - 1], x_dist[i]);
    let a = if d1 > d0 { (d - d0) / (d1 - d0) } else { 0.0 };
    Some(x_time[i - 1] + (x_time[i] - x_time[i - 1]) * a)
}

/// Time difference `run - reference` along the distance, every `step` metres.
pub fn time_delta(reference: (&[f64], &[f64]), run: (&[f64], &[f64]), step: f64) -> Vec<[f64; 2]> {
    let end = reference
        .0
        .last()
        .copied()
        .unwrap_or(0.0)
        .min(run.0.last().copied().unwrap_or(0.0));
    let mut out = Vec::new();
    let mut d = step;
    while d <= end {
        if let (Some(a), Some(b)) = (
            time_at_distance(reference.0, reference.1, d),
            time_at_distance(run.0, run.1, d),
        ) {
            out.push([d, b - a]);
        }
        d += step;
    }
    out
}

/// Time difference `run - reference` along the reference run's time, every
/// `step` seconds: at reference time `t` the reference car is at distance
/// `d`, and the value is how much later (+) or earlier (-) the other run
/// reached `d`. Starts once the reference car has moved.
pub fn time_delta_over_time(
    reference: (&[f64], &[f64]),
    run: (&[f64], &[f64]),
    step: f64,
) -> Vec<[f64; 2]> {
    let (ref_dist, ref_time) = reference;
    let mut out = Vec::new();
    let (Some(&first), Some(&last)) = (ref_time.first(), ref_time.last()) else {
        return out;
    };
    let mut t = first.max(0.0);
    while t <= last {
        let i = ref_time.partition_point(|&v| v < t).min(ref_time.len() - 1);
        let d = if i == 0 {
            ref_dist[0]
        } else {
            let (t0, t1) = (ref_time[i - 1], ref_time[i]);
            let a = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
            ref_dist[i - 1] + (ref_dist[i] - ref_dist[i - 1]) * a.clamp(0.0, 1.0)
        };
        if d >= 1.0
            && let Some(tr) = time_at_distance(run.0, run.1, d)
        {
            out.push([t, tr - t]);
        }
        t += step;
    }
    out
}

/// Index of the sample closest to `x` in sorted `xs`.
pub fn nearest_index(xs: &[f64], x: f64) -> Option<usize> {
    if xs.is_empty() {
        return None;
    }
    let i = xs.partition_point(|&v| v < x);
    if i == 0 {
        return Some(0);
    }
    if i >= xs.len() {
        return Some(xs.len() - 1);
    }
    Some(if x - xs[i - 1] <= xs[i] - x { i - 1 } else { i })
}

/// Points of `(xs, ys)` inside `[lo, hi]` (plus one on each side), reduced
/// for a plot `columns` pixels wide. `xs` must be sorted.
///
/// Each pixel column keeps its first, lowest, highest and last point (M4), so
/// the line looks the same as one through every point: peaks are never lost
/// and there is no zigzag pattern of its own. Columns are cut at multiples of
/// the column width (rounded to a step of 1/8 octave), counted from x = 0 and
/// not from the left edge of the view, so panning (and playback scrolling the
/// view) picks the same points for the same data and the line does not
/// flicker. Unbounded `lo`/`hi` mean the whole data.
pub fn decimate(xs: &[f64], ys: &[f32], lo: f64, hi: f64, columns: usize) -> Vec<[f64; 2]> {
    let n = xs.len().min(ys.len());
    let start = xs[..n].partition_point(|&x| x < lo).saturating_sub(1);
    let end = (xs[..n].partition_point(|&x| x <= hi) + 1).min(n);
    if start >= end {
        return Vec::new();
    }
    let columns = columns.max(1);
    let raw = || {
        (start..end)
            .filter(|&i| ys[i].is_finite())
            .map(|i| [xs[i], f64::from(ys[i])])
            .collect()
    };
    if end - start <= 2 * columns {
        return raw();
    }
    let (a, b) = if lo.is_finite() && hi.is_finite() && hi > lo {
        (lo, hi)
    } else {
        (xs[start], xs[end - 1])
    };
    let Some(w) = column_width((b - a) / columns as f64) else {
        return raw();
    };
    let mut out = Vec::with_capacity(4 * columns + 8);
    let mut i = start;
    while i < end {
        let column = (xs[i] / w).floor();
        // First, lowest, highest and last finite point of the column.
        let mut picked: Option<[usize; 4]> = None;
        let mut j = i;
        while j < end && (xs[j] / w).floor() == column {
            if ys[j].is_finite() {
                let p = picked.get_or_insert([j; 4]);
                if ys[j] < ys[p[1]] {
                    p[1] = j;
                }
                if ys[j] > ys[p[2]] {
                    p[2] = j;
                }
                p[3] = j;
            }
            j += 1;
        }
        if let Some(mut p) = picked {
            p.sort_unstable();
            let mut last = None;
            for k in p {
                if last != Some(k) {
                    out.push([xs[k], f64::from(ys[k])]);
                    last = Some(k);
                }
            }
        }
        i = j;
    }
    out
}

/// `w` rounded to a step of 1/8 octave (about 9 %), so a view whose width
/// wobbles by rounding keeps the same columns. `None` if `w` is not a
/// positive finite width.
fn column_width(w: f64) -> Option<f64> {
    (w.is_finite() && w > 0.0)
        .then(|| (w.log2() * 8.0).round() / 8.0)
        .map(f64::exp2)
        .filter(|w| w.is_finite() && *w > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_and_holds_across_gaps() {
        let st = [0.0, 1.0, 2.0, 10.0];
        let sv = [0.0, 10.0, 20.0, 0.0];
        let v = interpolate(&st, &sv, &[-1.0, 0.5, 1.5, 3.0, 9.5, 11.0], 1.0);
        assert_eq!(v, vec![0.0, 5.0, 15.0, 20.0, 0.0, 0.0]);
    }

    #[test]
    fn running_max_is_monotonic() {
        assert_eq!(running_max([1.0, 3.0, 2.0, 4.0]), vec![1.0, 3.0, 3.0, 4.0]);
    }

    #[test]
    fn running_max_from_skips_nan_and_starts_at_the_floor() {
        let nan = f64::NAN;
        assert_eq!(
            running_max_from(0.0, [-5.0, nan, 2.0, nan, 1.0]),
            vec![0.0, 0.0, 2.0, 2.0, 2.0]
        );
        assert_eq!(running_max([nan, 1.0]), vec![f64::NEG_INFINITY, 1.0]);
    }

    #[test]
    fn splits_at_breaks() {
        assert!(split_at(0, |_| true).is_empty());
        assert_eq!(split_at(1, |_| true), vec![0..1]);
        assert_eq!(split_at(5, |_| false), vec![0..5]);
        assert_eq!(split_at(5, |i| i == 2 || i == 3), vec![0..2, 2..3, 3..5]);
    }

    #[test]
    fn delta_between_runs() {
        // Reference: 10 m/s; run: 8 m/s, so it loses 0.025 s per metre.
        let rd: Vec<f64> = (0..=100).map(|i| f64::from(i) * 10.0).collect();
        let rt: Vec<f64> = (0..=100).map(f64::from).collect();
        let xd: Vec<f64> = (0..=125).map(|i| f64::from(i) * 8.0).collect();
        let xt: Vec<f64> = (0..=125).map(f64::from).collect();
        let delta = time_delta((&rd, &rt), (&xd, &xt), 100.0);
        assert_eq!(delta.len(), 10);
        assert!((delta[3][1] - 400.0 * 0.025).abs() < 1e-9);
        assert_eq!(time_at_distance(&rd, &rt, 2000.0), None);
        assert_eq!(time_at_distance(&rd, &rt, 15.0), Some(1.5));

        // Over the reference time: at t the reference is at 10 t m, which the
        // slower run reaches at 1.25 t, so the delta is 0.25 t.
        let over_time = time_delta_over_time((&rd, &rt), (&xd, &xt), 10.0);
        assert_eq!(over_time.len(), 10);
        assert!(over_time.iter().all(|p| (p[1] - 0.25 * p[0]).abs() < 1e-9));
    }

    #[test]
    fn nearest() {
        let xs = [0.0, 1.0, 2.0];
        assert_eq!(nearest_index(&xs, -5.0), Some(0));
        assert_eq!(nearest_index(&xs, 1.4), Some(1));
        assert_eq!(nearest_index(&xs, 1.6), Some(2));
        assert_eq!(nearest_index(&xs, 9.0), Some(2));
        assert_eq!(nearest_index(&[], 1.0), None);
    }

    #[test]
    fn decimation_keeps_peaks_and_range() {
        let xs: Vec<f64> = (0..100_000).map(f64::from).collect();
        let mut ys = vec![0f32; xs.len()];
        ys[51_234] = 9.0;
        ys[60_000] = -3.0;
        let pts = decimate(&xs, &ys, 50_000.0, 70_000.0, 100);
        // Up to four points per column, at most ~9 % more columns than asked.
        assert!(pts.len() <= 4 * 112, "{}", pts.len());
        assert!(pts.iter().any(|p| p[1] == 9.0));
        assert!(pts.iter().any(|p| p[1] == -3.0));
        assert!(pts.windows(2).all(|w| w[0][0] <= w[1][0]));
        assert!(pts.first().unwrap()[0] <= 50_000.0 && pts.last().unwrap()[0] >= 70_000.0);
    }

    #[test]
    fn panning_keeps_the_points_of_the_data_in_view() {
        // A noisy signal, 50 samples per column.
        let xs: Vec<f64> = (0..100_000).map(|i| f64::from(i) * 0.01).collect();
        let ys: Vec<f32> = (0..100_000)
            .map(|i| ((i * 7919) % 1000) as f32 / 1000.0)
            .collect();
        let a = decimate(&xs, &ys, 100.0, 200.0, 200);
        // The same view width, moved by a fraction of a column.
        let b = decimate(&xs, &ys, 100.123, 200.123, 200);
        let inner = |p: &[[f64; 2]]| -> Vec<[f64; 2]> {
            p.iter()
                .copied()
                .filter(|q| q[0] > 101.0 && q[0] < 199.0)
                .collect()
        };
        assert_eq!(inner(&a), inner(&b));
        // A view width that differs only by rounding keeps the columns too.
        let c = decimate(&xs, &ys, 100.0, 200.000_001, 200);
        assert_eq!(a, c);
    }

    #[test]
    fn a_column_keeps_its_first_lowest_highest_and_last_point() {
        let xs: Vec<f64> = (0..1000).map(f64::from).collect();
        let ys: Vec<f32> = (0..1000).map(|i| ((i % 10) as f32 - 4.5).abs()).collect();
        let pts = decimate(&xs, &ys, 0.0, 999.0, 10);
        assert!(pts.windows(2).all(|w| w[0][0] < w[1][0]));
        assert!(pts.iter().any(|p| p[1] == 4.5));
        assert!(pts.iter().any(|p| p[1] == 0.5));
        assert_eq!(pts.first().unwrap()[0], 0.0);
        assert_eq!(pts.last().unwrap()[0], 999.0);
        // Unbounded view: the whole data.
        let all = decimate(&xs, &ys, f64::NEG_INFINITY, f64::INFINITY, 10);
        assert_eq!(all.first().unwrap()[0], 0.0);
        assert_eq!(all.last().unwrap()[0], 999.0);
    }

    #[test]
    fn small_ranges_are_returned_unchanged() {
        let xs = [0.0, 1.0, 2.0, 3.0];
        let ys = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(decimate(&xs, &ys, 1.0, 2.0, 10).len(), 4);
        assert!(decimate(&[], &[], 0.0, 1.0, 10).is_empty());
    }
}
