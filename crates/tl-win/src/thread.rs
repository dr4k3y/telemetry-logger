//! Scheduling hints for the current thread.
//!
//! The writer thread runs in background mode with EcoQoS so that disk I/O and
//! compression never compete with the game. The sampler thread must NOT use
//! EcoQoS: Windows may coalesce its timers, which ruins polling precision.

use std::io;

use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadInformation, SetThreadPriority, THREAD_POWER_THROTTLING_STATE,
    ThreadPowerThrottling,
};

const THREAD_MODE_BACKGROUND_BEGIN: i32 = 0x0001_0000;
const THREAD_MODE_BACKGROUND_END: i32 = 0x0002_0000;
const THREAD_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
const THREAD_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;

/// Thread priority levels (subset of the Win32 values).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Lowest,
    BelowNormal,
    Normal,
    AboveNormal,
}

impl Priority {
    fn value(self) -> i32 {
        match self {
            Priority::Lowest => -2,
            Priority::BelowNormal => -1,
            Priority::Normal => 0,
            Priority::AboveNormal => 1,
        }
    }
}

fn set_priority_raw(value: i32) -> io::Result<()> {
    // SAFETY: GetCurrentThread returns a pseudo-handle that is always valid.
    let ok = unsafe { SetThreadPriority(GetCurrentThread(), value) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Set the scheduling priority of the current thread.
pub fn set_priority(p: Priority) -> io::Result<()> {
    set_priority_raw(p.value())
}

/// Enter or leave background processing mode: lowers the CPU, I/O and memory
/// priority of the current thread.
pub fn set_background_mode(on: bool) -> io::Result<()> {
    set_priority_raw(if on {
        THREAD_MODE_BACKGROUND_BEGIN
    } else {
        THREAD_MODE_BACKGROUND_END
    })
}

/// Opt the current thread into (or out of) EcoQoS: Windows may run it on
/// efficiency cores and at lower clock speeds.
pub fn set_eco_qos(on: bool) -> io::Result<()> {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on {
            THREAD_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    // SAFETY: `state` is a valid THREAD_POWER_THROTTLING_STATE of the given size.
    let ok = unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
