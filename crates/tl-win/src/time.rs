use std::sync::OnceLock;

use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// Current value of the high-resolution performance counter (QPC ticks).
#[inline]
pub fn qpc_now() -> i64 {
    let mut t = 0i64;
    // SAFETY: valid out-pointer; QPC cannot fail on Windows XP and later.
    unsafe { QueryPerformanceCounter(&mut t) };
    t
}

/// QPC ticks per second (fixed at boot, cached after the first call).
pub fn qpc_frequency() -> i64 {
    static FREQ: OnceLock<i64> = OnceLock::new();
    *FREQ.get_or_init(|| {
        let mut f = 0i64;
        // SAFETY: valid out-pointer; cannot fail on Windows XP and later.
        unsafe { QueryPerformanceFrequency(&mut f) };
        f
    })
}

/// Convert a QPC tick delta to microseconds.
#[inline]
pub fn qpc_to_us(ticks: i64) -> f64 {
    ticks as f64 * 1_000_000.0 / qpc_frequency() as f64
}

/// Convert a duration to QPC ticks.
#[inline]
pub fn duration_to_qpc(d: std::time::Duration) -> i64 {
    (d.as_nanos() * qpc_frequency() as u128 / 1_000_000_000) as i64
}

/// Local wall-clock date and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

/// Current local date and time (time zone and DST applied by Windows).
pub fn local_time() -> LocalTime {
    let mut st = windows_sys::Win32::Foundation::SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    // SAFETY: valid out-pointer.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
    LocalTime {
        year: st.wYear,
        month: st.wMonth,
        day: st.wDay,
        hour: st.wHour,
        minute: st.wMinute,
        second: st.wSecond,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn qpc_conversions() {
        let f = qpc_frequency();
        assert!(f > 0);
        assert_eq!(duration_to_qpc(Duration::from_secs(1)), f);
        assert_eq!(duration_to_qpc(Duration::ZERO), 0);
        assert!((qpc_to_us(f) - 1_000_000.0).abs() < 1e-6);
        let a = qpc_now();
        assert!(qpc_now() >= a);
        let t = local_time();
        assert!((1..=12).contains(&t.month) && (1..=31).contains(&t.day));
    }
}
