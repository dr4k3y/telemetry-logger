//! Helpers for time series: resampling, monotonic distance and min/max
//! decimation for plotting long recordings.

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
    let mut m = f64::NEG_INFINITY;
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

/// Points of `(xs, ys)` inside `[lo, hi]` (plus one on each side), reduced to
/// at most ~`2 * buckets` points by keeping the min and max of each bucket.
/// `xs` must be sorted. Peaks are never lost, unlike plain subsampling.
pub fn decimate(xs: &[f64], ys: &[f32], lo: f64, hi: f64, buckets: usize) -> Vec<[f64; 2]> {
    let n = xs.len().min(ys.len());
    decimate_with(xs, ys, n, lo, hi, buckets, |i, j| scan(ys, i, j))
}

/// Body shared by [`decimate`] and [`MinMaxPyramid::decimate`], so both give
/// the same points. `min_max(i, j)` gives the min and max indices of
/// `ys[i..j]` (earliest index on ties). Only the first `n` samples are used.
#[allow(clippy::too_many_arguments)]
fn decimate_with(
    xs: &[f64],
    ys: &[f32],
    n: usize,
    lo: f64,
    hi: f64,
    buckets: usize,
    min_max: impl Fn(usize, usize) -> MinMax,
) -> Vec<[f64; 2]> {
    let start = xs[..n].partition_point(|&x| x < lo).saturating_sub(1);
    let end = (xs[..n].partition_point(|&x| x <= hi) + 1).min(n);
    if start >= end {
        return Vec::new();
    }
    let len = end - start;
    let buckets = buckets.max(1);
    if len <= 2 * buckets {
        return (start..end)
            .filter(|&i| ys[i].is_finite())
            .map(|i| [xs[i], f64::from(ys[i])])
            .collect();
    }
    let per = len.div_ceil(buckets);
    let mut out = Vec::with_capacity(2 * buckets + 2);
    let mut i = start;
    while i < end {
        let j = (i + per).min(end);
        if let (Some(a), Some(b)) = min_max(i, j) {
            let (a, b) = if a <= b { (a, b) } else { (b, a) };
            out.push([xs[a], f64::from(ys[a])]);
            if b != a {
                out.push([xs[b], f64::from(ys[b])]);
            }
        }
        i = j;
    }
    // Keep both ends so the line reaches the edges of the visible range.
    let last = end - 1;
    if ys[start].is_finite() && out.first().is_none_or(|p| p[0] > xs[start]) {
        out.insert(0, [xs[start], f64::from(ys[start])]);
    }
    if ys[last].is_finite() && out.last().is_none_or(|p| p[0] < xs[last]) {
        out.push([xs[last], f64::from(ys[last])]);
    }
    out
}

/// Min and max indices of a range; `None` when it has no finite value.
type MinMax = (Option<usize>, Option<usize>);

/// Min and max indices of the finite values in `ys[i..j]`, by a plain scan.
fn scan(ys: &[f32], i: usize, j: usize) -> MinMax {
    let mut best = (None, None);
    scan_into(ys, &mut best, i, j);
    best
}

/// Scans `ys[i..j]` into `best`. Indices must come in ascending order across
/// calls, so that a tie keeps the earlier index.
fn scan_into(ys: &[f32], best: &mut MinMax, i: usize, j: usize) {
    for k in i..j {
        if ys[k].is_finite() {
            offer_min(ys, &mut best.0, k);
            offer_max(ys, &mut best.1, k);
        }
    }
}

/// Keeps `k` as the min unless it is strictly larger than the current min.
fn offer_min(ys: &[f32], best: &mut Option<usize>, k: usize) {
    if best.is_none_or(|m| ys[k] < ys[m]) {
        *best = Some(k);
    }
}

/// Keeps `k` as the max unless it is strictly smaller than the current max.
fn offer_max(ys: &[f32], best: &mut Option<usize>, k: usize) {
    if best.is_none_or(|m| ys[k] > ys[m]) {
        *best = Some(k);
    }
}

/// Samples per leaf block of a [`MinMaxPyramid`].
const LEAF: usize = 16;

/// Min and max indices of one block, as `u32` indices with `u32::MAX` for none.
#[derive(Debug, Clone, Copy)]
struct Block {
    min: u32,
    max: u32,
}

impl Block {
    const EMPTY: Block = Block {
        min: u32::MAX,
        max: u32::MAX,
    };

    fn from_range(ys: &[f32], i: usize, j: usize) -> Block {
        let (min, max) = scan(ys, i, j);
        Block {
            min: encode(min),
            max: encode(max),
        }
    }

    /// Block covering `left` followed by `right`. Left indices are lower, so
    /// the left block wins a tie.
    fn merge(ys: &[f32], left: Block, right: Block) -> Block {
        Block {
            min: encode(pick(ys, decode(left.min), decode(right.min), |l, r| l <= r)),
            max: encode(pick(ys, decode(left.max), decode(right.max), |l, r| l >= r)),
        }
    }
}

fn encode(index: Option<usize>) -> u32 {
    // Indices are below `u32::MAX` because the pyramid is only built for
    // series that fit (see `MinMaxPyramid::new`).
    index.map_or(u32::MAX, |k| k as u32)
}

fn decode(index: u32) -> Option<usize> {
    (index != u32::MAX).then_some(index as usize)
}

/// Picks the left or right index: the left one when `left_wins` says so for
/// their values.
fn pick(
    ys: &[f32],
    left: Option<usize>,
    right: Option<usize>,
    left_wins: impl Fn(f32, f32) -> bool,
) -> Option<usize> {
    match (left, right) {
        (Some(l), Some(r)) => Some(if left_wins(ys[l], ys[r]) { l } else { r }),
        (l, None) => l,
        (None, r) => r,
    }
}

/// Min and max index of blocks of raw samples, so that [`decimate`] does not
/// scan every sample of a long run on each frame.
///
/// Level 0 holds blocks of [`LEAF`] samples. Each level above merges pairs of
/// blocks of the level below, until one block is left. Indices are relative
/// to the start of the series the pyramid was built from.
#[derive(Debug)]
pub struct MinMaxPyramid {
    len: usize,
    /// False when `len` does not fit in `u32` indices. Then the pyramid has
    /// no levels and [`MinMaxPyramid::decimate`] falls back to [`decimate`].
    indexed: bool,
    levels: Vec<Vec<Block>>,
}

impl MinMaxPyramid {
    /// Builds the levels over `ys`.
    pub fn new(ys: &[f32]) -> Self {
        let len = ys.len();
        if len > u32::MAX as usize {
            return Self {
                len,
                indexed: false,
                levels: Vec::new(),
            };
        }
        let leaves: Vec<Block> = (0..len.div_ceil(LEAF))
            .map(|b| Block::from_range(ys, b * LEAF, (b * LEAF + LEAF).min(len)))
            .collect();
        let mut levels = vec![leaves];
        while let Some(prev) = levels.last().filter(|level| level.len() > 1) {
            let next: Vec<Block> = prev
                .chunks(2)
                .map(|pair| {
                    let right = pair.get(1).copied().unwrap_or(Block::EMPTY);
                    Block::merge(ys, pair[0], right)
                })
                .collect();
            levels.push(next);
        }
        Self {
            len,
            indexed: true,
            levels,
        }
    }

    /// Same points as [`decimate`] on `xs` and `ys`, where `ys` must be the
    /// series this pyramid was built from. Other lengths use plain
    /// [`decimate`].
    pub fn decimate(
        &self,
        xs: &[f64],
        ys: &[f32],
        lo: f64,
        hi: f64,
        buckets: usize,
    ) -> Vec<[f64; 2]> {
        if !self.indexed || ys.len() != self.len {
            return decimate(xs, ys, lo, hi, buckets);
        }
        let n = xs.len().min(ys.len());
        decimate_with(xs, ys, n, lo, hi, buckets, |i, j| self.min_max(ys, i, j))
    }

    /// Min and max indices of `ys[i..j]`. Uses the largest whole blocks that
    /// fit, and scans the samples at the two edges that no block covers.
    fn min_max(&self, ys: &[f32], i: usize, j: usize) -> MinMax {
        let mut best = (None, None);
        // Short ranges are scanned directly: no block would save much work.
        if j - i < 4 * LEAF {
            scan_into(ys, &mut best, i, j);
            return best;
        }
        // Raw samples up to the next block boundary.
        let head_end = i.next_multiple_of(LEAF).min(j);
        scan_into(ys, &mut best, i, head_end);
        let mut pos = head_end;
        while let Some((size, block)) = self.whole_block(pos, j) {
            if let Some(k) = decode(block.min) {
                offer_min(ys, &mut best.0, k);
            }
            if let Some(k) = decode(block.max) {
                offer_max(ys, &mut best.1, k);
            }
            pos += size;
        }
        scan_into(ys, &mut best, pos, j);
        best
    }

    /// The largest block that starts at `pos` and ends at or before `j`, with
    /// its size. `pos` must be a multiple of [`LEAF`].
    fn whole_block(&self, pos: usize, j: usize) -> Option<(usize, Block)> {
        self.levels
            .iter()
            .enumerate()
            .rev()
            .find_map(|(level, blocks)| {
                let size = LEAF << level;
                if !pos.is_multiple_of(size) || pos + size > j {
                    return None;
                }
                blocks.get(pos / size).map(|&block| (size, block))
            })
    }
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
        assert!(pts.len() <= 204);
        assert!(pts.iter().any(|p| p[1] == 9.0));
        assert!(pts.iter().any(|p| p[1] == -3.0));
        assert!(pts.windows(2).all(|w| w[0][0] <= w[1][0]));
        assert!(pts.first().unwrap()[0] <= 50_000.0 && pts.last().unwrap()[0] >= 70_000.0);
    }

    #[test]
    fn small_ranges_are_returned_unchanged() {
        let xs = [0.0, 1.0, 2.0, 3.0];
        let ys = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(decimate(&xs, &ys, 1.0, 2.0, 10).len(), 4);
        assert!(decimate(&[], &[], 0.0, 1.0, 10).is_empty());
    }

    /// Deterministic series: many ties, NaN and infinities. Long series also
    /// get a flat run, a spike and an all-NaN stretch over several blocks.
    fn test_series(n: usize) -> Vec<f32> {
        let mut seed = 12_345u32;
        let mut ys: Vec<f32> = (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 8) % 50) as f32 - 25.0
            })
            .collect();
        for k in (0..n).step_by(97) {
            ys[k] = f32::NAN;
        }
        for k in (5..n).step_by(1013) {
            ys[k] = f32::INFINITY;
        }
        for k in (7..n).step_by(2003) {
            ys[k] = f32::NEG_INFINITY;
        }
        if n >= 4000 {
            ys[1500..1800].fill(3.0);
            ys[n / 2] = 1.0e6;
            ys[3000..3500].fill(f32::NAN);
        }
        ys
    }

    /// Ranges to check on a series of `n` samples at 0.5 s steps: whole,
    /// inside, at the ends, outside, empty, and some pseudo-random ones.
    fn test_ranges(n: usize) -> Vec<(f64, f64)> {
        let top = n as f64 * 0.5;
        let mut out = vec![
            (f64::NEG_INFINITY, f64::INFINITY),
            (0.0, top),
            (-10.0, -1.0),
            (top + 1.0, top + 10.0),
            (0.0, 0.0),
            (top, top),
            (0.0, 0.5),
            (1.0, 2.0),
            (3.3, 3.4),
            (top * 0.1, top * 0.3),
            (top * 0.25, top * 0.25 + 0.5),
            (5.0, 1.0),
            (f64::NEG_INFINITY, top * 0.5),
            (top * 0.5, f64::INFINITY),
        ];
        let mut seed = 987_654_321u32;
        for _ in 0..20 {
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f64::from(seed >> 8) / f64::from(1u32 << 24)
            };
            let (a, b) = (
                next() * top * 1.2 - top * 0.1,
                next() * top * 1.2 - top * 0.1,
            );
            out.push((a.min(b), a.max(b)));
        }
        out
    }

    /// The pyramid must give the same points as `decimate` for every range
    /// and bucket count.
    fn assert_same_as_decimate(ys: &[f32]) {
        let xs: Vec<f64> = (0..ys.len()).map(|i| i as f64 * 0.5).collect();
        let pyramid = MinMaxPyramid::new(ys);
        for (lo, hi) in test_ranges(ys.len()) {
            for buckets in [1, 2, 7, 100, 1000] {
                assert_eq!(
                    pyramid.decimate(&xs, ys, lo, hi, buckets),
                    decimate(&xs, ys, lo, hi, buckets),
                    "range {lo}..{hi} with {buckets} buckets, {} samples",
                    ys.len(),
                );
            }
        }
    }

    #[test]
    fn pyramid_matches_decimate_on_long_series() {
        assert_same_as_decimate(&test_series(50_000));
    }

    #[test]
    fn pyramid_matches_decimate_on_all_nan_series() {
        assert_same_as_decimate(&[f32::NAN; 500]);
    }

    #[test]
    fn pyramid_matches_decimate_on_short_series() {
        for n in [0, 1, 15, 16, 17, 33] {
            assert_same_as_decimate(&test_series(n));
        }
    }

    #[test]
    fn pyramid_falls_back_for_another_length() {
        let ys = test_series(400);
        let xs: Vec<f64> = (0..ys.len()).map(|i| i as f64 * 0.5).collect();
        let pyramid = MinMaxPyramid::new(&ys[..100]);
        assert_eq!(
            pyramid.decimate(&xs, &ys, 10.0, 150.0, 7),
            decimate(&xs, &ys, 10.0, 150.0, 7),
        );
    }

    /// Plain scan: the earliest min and max index of the finite values.
    fn plain_min_max(ys: &[f32], i: usize, j: usize) -> MinMax {
        let (mut lo, mut hi) = (None::<usize>, None::<usize>);
        for k in i..j {
            if !ys[k].is_finite() {
                continue;
            }
            if lo.is_none_or(|m| ys[k] < ys[m]) {
                lo = Some(k);
            }
            if hi.is_none_or(|m| ys[k] > ys[m]) {
                hi = Some(k);
            }
        }
        (lo, hi)
    }

    #[test]
    fn min_max_matches_plain_scan() {
        let ys = test_series(300);
        let pyramid = MinMaxPyramid::new(&ys);
        for i in 0..=ys.len() {
            for j in i..=ys.len() {
                assert_eq!(
                    pyramid.min_max(&ys, i, j),
                    plain_min_max(&ys, i, j),
                    "{i}..{j}"
                );
            }
        }
        let ys = test_series(5_000);
        let pyramid = MinMaxPyramid::new(&ys);
        let mut seed = 42u32;
        for _ in 0..300 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let i = (seed >> 8) as usize % ys.len();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let j = i + (seed >> 8) as usize % (ys.len() - i + 1);
            assert_eq!(
                pyramid.min_max(&ys, i, j),
                plain_min_max(&ys, i, j),
                "{i}..{j}"
            );
        }
    }
}
