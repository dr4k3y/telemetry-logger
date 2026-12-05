use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
    TIMER_ALL_ACCESS, WaitForSingleObject,
};

use crate::check;

/// Sleep timer with sub-millisecond precision that does not change the
/// system-wide timer resolution (no `timeBeginPeriod`).
///
/// Uses `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` (Windows 10 1803+) and falls
/// back to a regular waitable timer (~1-15.6 ms precision) on older systems.
pub struct HiResTimer {
    handle: OwnedHandle,
    high_resolution: bool,
}

impl HiResTimer {
    pub fn new() -> io::Result<Self> {
        // SAFETY: null attributes and name are allowed; the handle is checked below.
        let handle = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        if !handle.is_null() {
            // SAFETY: `handle` was just created and checked, and nothing else owns it.
            let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
            return Ok(Self {
                handle,
                high_resolution: true,
            });
        }
        // SAFETY: as above.
        let handle = unsafe {
            CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 0, TIMER_ALL_ACCESS)
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `handle` was just created and checked, and nothing else owns it.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        Ok(Self {
            handle,
            high_resolution: false,
        })
    }

    /// Whether the precise (high resolution) timer is in use.
    pub fn is_high_resolution(&self) -> bool {
        self.high_resolution
    }

    /// Block the current thread for `dur`.
    pub fn sleep(&self, dur: Duration) -> io::Result<()> {
        // Negative due time = relative, in 100 ns units (at least one unit;
        // clamped so a huge duration cannot wrap into an absolute time).
        let units = (dur.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64;
        let due = -units;
        // SAFETY: `self.handle` is a valid timer handle; no completion routine.
        check(unsafe {
            SetWaitableTimer(
                self.handle.as_raw_handle(),
                &due,
                0,
                None,
                std::ptr::null(),
                0,
            )
        })?;
        // SAFETY: valid handle.
        let r = unsafe { WaitForSingleObject(self.handle.as_raw_handle(), INFINITE) };
        if r != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn sleeps_at_least_the_requested_time() {
        let t = HiResTimer::new().unwrap();
        for d in [
            Duration::ZERO,
            Duration::from_micros(500),
            Duration::from_millis(5),
        ] {
            let start = Instant::now();
            t.sleep(d).unwrap();
            // Waitable timers may fire up to one timer tick early on old systems.
            let slack = if t.is_high_resolution() {
                Duration::from_micros(100)
            } else {
                Duration::from_millis(16)
            };
            assert!(start.elapsed() + slack >= d, "{d:?}");
        }
    }
}
