//! Small statistics helpers for the developer tools.

/// Value at fraction `p` (0.0 to 1.0) of an ascending-sorted slice. The index
/// is rounded to the nearest sample. `NaN` when the slice is empty.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// Minimum, median, 99th percentile and maximum of an ascending-sorted
/// slice, in that order. Every value is `NaN` when the slice is empty.
pub fn spread(sorted: &[f64]) -> [f64; 4] {
    [0.0, 0.5, 0.99, 1.0].map(|p| percentile(sorted, p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_is_min_median_p99_max() {
        let v: Vec<f64> = (1..=101).map(f64::from).collect();
        assert_eq!(spread(&v), [1.0, 51.0, 100.0, 101.0]);
        assert!(spread(&[]).iter().all(|x| x.is_nan()));
    }

    #[test]
    fn empty_is_nan() {
        assert!(percentile(&[], 0.5).is_nan());
    }

    #[test]
    fn one_value_is_every_percentile() {
        assert_eq!(percentile(&[7.0], 0.0), 7.0);
        assert_eq!(percentile(&[7.0], 0.99), 7.0);
    }

    #[test]
    fn min_median_max_of_five() {
        let v = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&v, 0.0), 1.0);
        assert_eq!(percentile(&v, 0.5), 3.0);
        assert_eq!(percentile(&v, 1.0), 5.0);
    }

    #[test]
    fn p99_of_1_to_101() {
        let v: Vec<f64> = (1..=101).map(f64::from).collect();
        // Index 100 * 0.99 = 99, which holds 100.
        assert_eq!(percentile(&v, 0.99), 100.0);
    }
}
