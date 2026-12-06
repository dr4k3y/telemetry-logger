//! Turning values into text. Pure helpers shared by the builder, the
//! overlay's time delta widget and the viewer.

use tl_analysis::gear_label;

use crate::widget::{Format, FormatStyle};

/// Shown when a value is missing (no data, NaN or infinite).
pub const MISSING: &str = "\u{2013}";

/// Most fraction digits of a plain number.
const MAX_NUMBER_DECIMALS: u8 = 6;
/// Most fraction digits of times and deltas (milliseconds).
const MAX_TIME_DECIMALS: u8 = 3;
/// Fraction digits of [`FormatStyle::Time`] when `decimals` is 0.
const DEFAULT_TIME_DECIMALS: u8 = 3;
/// Fraction digits of [`FormatStyle::Delta`] when `decimals` is 0.
const DEFAULT_DELTA_DECIMALS: u8 = 3;

/// Format a time in seconds as `m:ss.fff` (`h:mm:ss.fff` from an hour).
pub fn format_time(s: f64) -> String {
    format_time_digits(s, 3)
}

/// Format a time in seconds as `m:ss` followed by `decimals` fraction digits
/// (at most 3), `h:mm:ss...` from an hour. Negative and non-finite times
/// give dashes, such as `--:--.---`.
pub fn format_time_digits(s: f64, decimals: u8) -> String {
    let d = decimals.min(MAX_TIME_DECIMALS);
    if !s.is_finite() || s < 0.0 {
        let mut out = String::from("--:--");
        if d > 0 {
            out.push('.');
            out.extend(std::iter::repeat_n('-', usize::from(d)));
        }
        return out;
    }
    let units = 10u64.pow(u32::from(d));
    let total = (s * units as f64).round() as u64;
    let (whole, frac) = (total / units, total % units);
    let (h, m, sec) = (whole / 3600, whole / 60 % 60, whole % 60);
    let mut out = if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    };
    if d > 0 {
        out.push_str(&format!(".{frac:0w$}", w = usize::from(d)));
    }
    out
}

/// `+0.42` or `−1.37` (with a real minus sign); from a minute on the size
/// is shown as a time, such as `−1:15.000`.
pub fn format_delta(d: f64) -> String {
    signed_delta(d, 2, 3)
}

/// Sign, then `decimals` fraction digits below a minute and a time with
/// `long_decimals` fraction digits from a minute on.
fn signed_delta(d: f64, decimals: u8, long_decimals: u8) -> String {
    let sign = if d < 0.0 { '\u{2212}' } else { '+' };
    let a = d.abs();
    if a >= 60.0 {
        format!("{sign}{}", format_time_digits(a, long_decimals))
    } else {
        format!("{sign}{a:.*}", usize::from(decimals))
    }
}

/// Fraction digits actually used for `f`.
///
/// For times and deltas `decimals` 0 means the style's default (3, i.e.
/// milliseconds), as whole seconds are rarely wanted there.
fn digits(f: &Format) -> u8 {
    match f.style {
        FormatStyle::Number => f.decimals.min(MAX_NUMBER_DECIMALS),
        FormatStyle::Gear => 0,
        FormatStyle::Time if f.decimals == 0 => DEFAULT_TIME_DECIMALS,
        FormatStyle::Delta if f.decimals == 0 => DEFAULT_DELTA_DECIMALS,
        FormatStyle::Time | FormatStyle::Delta => f.decimals.min(MAX_TIME_DECIMALS),
    }
}

/// `v` rounded to the precision `f` shows, or `None` when it is missing.
/// Two values with the same result give the same text.
pub fn quantise(v: Option<f32>, f: &Format) -> Option<f64> {
    let v = f64::from(v?);
    if !v.is_finite() {
        return None;
    }
    let scale = 10f64.powi(i32::from(digits(f)));
    let q = (v * scale).round() / scale;
    // No `-0.00`: a value that rounds to zero is zero.
    Some(if q == 0.0 { 0.0 } else { q })
}

/// `value` as text in the style of `f`, with its prefix and suffix. A
/// missing or non-finite value gives [`MISSING`] alone.
pub fn format_value(value: Option<f32>, f: &Format) -> String {
    let Some(q) = quantise(value, f) else {
        return MISSING.to_string();
    };
    let d = digits(f);
    let body = match f.style {
        FormatStyle::Number => format!("{q:.*}", usize::from(d)),
        FormatStyle::Gear => gear_label(q as f32),
        FormatStyle::Time if q < 0.0 => format!("-{}", format_time_digits(-q, d)),
        FormatStyle::Time => format_time_digits(q, d),
        FormatStyle::Delta => signed_delta(q, d, d),
    };
    format!("{}{body}{}", f.prefix, f.suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(style: FormatStyle, decimals: u8) -> Format {
        Format {
            decimals,
            style,
            ..Format::default()
        }
    }

    #[test]
    fn times() {
        assert_eq!(format_time(200.41), "3:20.410");
        assert_eq!(format_time(3723.5), "1:02:03.500");
        assert_eq!(format_time(f64::NAN), "--:--.---");
        assert_eq!(format_time_digits(83.456, 1), "1:23.5");
        assert_eq!(format_time_digits(83.456, 0), "1:23");
        assert_eq!(format_time_digits(-1.0, 0), "--:--");
        assert_eq!(format_time_digits(59.9996, 3), "1:00.000");
    }

    #[test]
    fn deltas() {
        assert_eq!(format_delta(0.4249), "+0.42");
        assert_eq!(format_delta(-1.371), "\u{2212}1.37");
        assert_eq!(format_delta(-75.0), "\u{2212}1:15.000");
    }

    #[test]
    fn values_in_every_style() {
        let mut f = fmt(FormatStyle::Number, 1);
        f.prefix = "v ".into();
        f.suffix = " km/h".into();
        assert_eq!(format_value(Some(123.456), &f), "v 123.5 km/h");
        assert_eq!(format_value(None, &f), MISSING);
        assert_eq!(format_value(Some(f32::NAN), &f), MISSING);
        assert_eq!(format_value(Some(f32::INFINITY), &f), MISSING);
        // No negative zero.
        assert_eq!(
            format_value(Some(-0.04), &fmt(FormatStyle::Number, 1)),
            "0.0"
        );
        assert_eq!(format_value(Some(7.6), &fmt(FormatStyle::Number, 0)), "8");
        assert_eq!(
            format_value(Some(1.0), &fmt(FormatStyle::Number, 200)),
            "1.000000"
        );

        assert_eq!(format_value(Some(-1.0), &fmt(FormatStyle::Gear, 0)), "R");
        assert_eq!(format_value(Some(0.2), &fmt(FormatStyle::Gear, 3)), "N");
        assert_eq!(format_value(Some(3.0), &fmt(FormatStyle::Gear, 0)), "3");

        assert_eq!(
            format_value(Some(83.456), &fmt(FormatStyle::Time, 0)),
            "1:23.456"
        );
        assert_eq!(
            format_value(Some(83.456), &fmt(FormatStyle::Time, 1)),
            "1:23.5"
        );
        assert_eq!(
            format_value(Some(-2.5), &fmt(FormatStyle::Time, 1)),
            "-0:02.5"
        );

        assert_eq!(
            format_value(Some(0.123), &fmt(FormatStyle::Delta, 0)),
            "+0.123"
        );
        assert_eq!(
            format_value(Some(-0.34), &fmt(FormatStyle::Delta, 0)),
            "\u{2212}0.340"
        );
        assert_eq!(
            format_value(Some(0.123), &fmt(FormatStyle::Delta, 2)),
            "+0.12"
        );
        assert_eq!(
            format_value(Some(-0.123), &fmt(FormatStyle::Delta, 3)),
            "\u{2212}0.123"
        );
        // Rounds to zero: no sign flicker around it.
        assert_eq!(
            format_value(Some(-0.0004), &fmt(FormatStyle::Delta, 0)),
            "+0.000"
        );
        assert_eq!(
            format_value(Some(-0.001), &fmt(FormatStyle::Delta, 2)),
            "+0.00"
        );
        assert_eq!(
            format_value(Some(-75.0), &fmt(FormatStyle::Delta, 0)),
            "\u{2212}1:15.000"
        );
    }

    #[test]
    fn huge_values_do_not_panic() {
        for style in [
            FormatStyle::Number,
            FormatStyle::Gear,
            FormatStyle::Time,
            FormatStyle::Delta,
        ] {
            for v in [f32::MAX, f32::MIN, f32::MIN_POSITIVE, -0.0] {
                let _ = format_value(Some(v), &fmt(style, 255));
            }
        }
    }
}
