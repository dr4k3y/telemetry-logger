//! Scheduling hints for the current thread.
//!
//! The writer thread runs in background mode with EcoQoS so that disk I/O and
//! compression never compete with the game. The sampler thread keeps normal
//! priority (it is never raised: the game wins any contention) and must NOT use
//! EcoQoS: Windows may coalesce its timers, which ruins polling precision.

use std::io;

use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadInformation, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
    THREAD_MODE_BACKGROUND_END, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, ThreadPowerThrottling,
};

use crate::check;

fn set_priority_raw(value: i32) -> io::Result<()> {
    // SAFETY: GetCurrentThread returns a pseudo-handle that is always valid.
    check(unsafe { SetThreadPriority(GetCurrentThread(), value) })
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
    check(unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        )
    })
}
