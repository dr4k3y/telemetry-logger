//! Thin, safe wrappers over the handful of Win32 APIs the logger needs.
//!
//! Everything here is passive: shared memory is opened read-only, and the game
//! process is only looked up by name or opened with `SYNCHRONIZE` access to
//! notice when it exits; its memory is never read.
#![cfg(windows)]

pub mod disk;
pub mod mapping;
pub mod overlay;
pub mod process;
pub mod registry;
pub mod thread;
pub mod time;
pub mod timer;
pub mod ui;

pub use mapping::{CopyOutcome, OwnedMapping, SharedMapping};
pub use process::{ProcessWatch, find_process};
pub use time::{qpc_frequency, qpc_now};
pub use timer::HiResTimer;

/// Encode `s` as a NUL-terminated UTF-16 string for `*W` Win32 functions.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
