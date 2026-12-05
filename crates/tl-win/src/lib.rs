//! Thin, safe wrappers over the handful of Win32 APIs the logger needs.
//!
//! Everything here is passive: shared memory is opened read-only, and the game
//! process is only looked up by name or opened with `SYNCHRONIZE` access to
//! notice when it exits; its memory is never read.
#![cfg(windows)]

use std::io;

use windows_sys::Win32::Foundation::BOOL;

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

/// Decode a UTF-16 buffer from Win32 up to its first NUL (or the whole
/// buffer if there is none).
pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Turn a Win32 `BOOL` result into `io::Result`, taking the last OS error on failure.
/// Call it straight after the API call, before any other call can change the error.
fn check(ok: BOOL) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_wide_stops_at_the_first_nul() {
        assert_eq!(from_wide(&wide("acr.exe")), "acr.exe");
        assert_eq!(from_wide(&[0x41, 0x00, 0x42, 0x00]), "A");
        assert_eq!(from_wide(&[0x41, 0x42]), "AB", "no NUL: whole buffer");
        assert_eq!(from_wide(&[]), "");
        assert_eq!(from_wide(&wide("héllo")), "héllo");
    }
}
