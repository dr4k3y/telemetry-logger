//! Displays: their area, DPI and the order used for placing overlays.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use super::Rect;

/// A display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitor {
    /// Whole monitor area (a game in borderless mode covers it all).
    pub rect: Rect,
    /// Effective DPI (96 = 100 %).
    pub dpi: u32,
    pub primary: bool,
}

/// Use physical pixels on every monitor in windows created by this thread.
/// Call before creating overlay windows.
pub fn use_per_monitor_dpi() {
    // SAFETY: plain call with a predefined context; failure (old Windows)
    // only leaves the thread DPI-unaware.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Monitors, the primary one first, the others from left to right.
pub fn monitors() -> Vec<Monitor> {
    /// # Safety
    /// Only called by `EnumDisplayMonitors` with `data` set to the `Vec<Monitor>`
    /// passed below.
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut Vec<Monitor>` passed below, alive for the call.
        let out = unsafe { &mut *(data as *mut Vec<Monitor>) };
        // SAFETY: MONITORINFO is plain data; cbSize is set before the call.
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<MONITORINFO>() as u32;
        // SAFETY: valid monitor handle from the enumeration and a valid out pointer.
        if unsafe { GetMonitorInfoW(m, &mut info) } != 0 {
            let (mut x, mut y) = (96, 96);
            // SAFETY: valid monitor handle and out pointers.
            unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
            out.push(Monitor {
                rect: info.rcMonitor.into(),
                dpi: x.max(48),
                primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        1
    }
    let mut out: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only runs during this call and gets a pointer to `out`.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(add),
            std::ptr::from_mut(&mut out) as LPARAM,
        )
    };
    out.sort_by_key(|m| (!m.primary, m.rect.left, m.rect.top));
    out
}
