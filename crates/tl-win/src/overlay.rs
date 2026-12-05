//! Overlay windows for showing values over a game: a topmost, layered popup
//! that never takes the focus and lets mouse clicks through, drawn with GDI
//! into a memory bitmap ([`Canvas`]) and shown with per-pixel alpha.
//!
//! Works over games in windowed or borderless mode; nothing is injected
//! into the game, so exclusive fullscreen hides it. An edit mode
//! ([`OverlayWindow::set_interactive`]) makes the window draggable so the
//! user can place it anywhere.

use std::cell::{Cell, RefCell};
use std::io;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{
    BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW,
    EnumDisplayMonitors, FF_SWISS, FW_BOLD, FW_NORMAL, FillRect, GdiFlush, GetMonitorInfoW,
    HBITMAP, HDC, HFONT, HGDIOBJ, HMONITOR, MONITORINFO, OUT_DEFAULT_PRECIS, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetWindowLongPtrW,
    GetWindowRect, HTCAPTION, HWND_TOPMOST, MA_NOACTIVATE, MONITORINFOF_PRIMARY, RegisterClassExW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_EXITSIZEMOVE,
    WM_KEYDOWN, WM_MOUSEACTIVATE, WM_MOUSEWHEEL, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::wide;

const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const MK_CONTROL: usize = 0x0008;

/// An RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    fn colorref(self) -> COLORREF {
        u32::from(self.0) | (u32::from(self.1) << 8) | (u32::from(self.2) << 16)
    }
}

/// A rectangle in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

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

/// Something the user did with an overlay window in edit mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowEvent {
    /// The window was dragged; its new top-left corner.
    Moved { x: i32, y: i32 },
    /// Ctrl + mouse wheel: +1 bigger, -1 smaller.
    Scale(i32),
    /// Enter or Esc: editing is finished.
    Done,
}

/// State shared with the window procedure (same thread only).
#[derive(Default)]
struct Shared {
    interactive: Cell<bool>,
    events: RefCell<Vec<WindowEvent>>,
}

static CLASS: OnceLock<u16> = OnceLock::new();

fn class_name() -> Vec<u16> {
    wide("tl_overlay_window")
}

fn register_class() -> io::Result<()> {
    let atom = *CLASS.get_or_init(|| {
        let name = class_name();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            // SAFETY: null = the module of this executable.
            hInstance: unsafe { GetModuleHandleW(null()) },
            lpszClassName: name.as_ptr(),
            // SAFETY: the rest of WNDCLASSEXW may be zero.
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: `class` is fully initialised; the name outlives the call
        // (the system copies it).
        unsafe { RegisterClassExW(&class) }
    });
    if atom == 0 {
        return Err(io::Error::other("cannot register the overlay window class"));
    }
    Ok(())
}

/// # Safety
/// Window procedure of the overlay class. Only the system calls it, with a
/// window of this class; `GWLP_USERDATA` is 0 or a live `Shared`.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA is 0 or the `Shared` owned by the OverlayWindow
    // of this hwnd, cleared before it is freed.
    let shared = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    // SAFETY: see above; only used on the window's own thread.
    if let Some(s) = unsafe { shared.as_ref() } {
        let push = |e| s.events.borrow_mut().push(e);
        match msg {
            WM_NCHITTEST if s.interactive.get() => return HTCAPTION as LRESULT,
            WM_MOUSEACTIVATE if !s.interactive.get() => return MA_NOACTIVATE as LRESULT,
            WM_EXITSIZEMOVE => {
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                // SAFETY: valid window and out pointer.
                if unsafe { GetWindowRect(hwnd, &mut r) } != 0 {
                    push(WindowEvent::Moved {
                        x: r.left,
                        y: r.top,
                    });
                }
            }
            WM_KEYDOWN if s.interactive.get() && (wp == VK_RETURN || wp == VK_ESCAPE) => {
                push(WindowEvent::Done);
                return 0;
            }
            WM_MOUSEWHEEL if s.interactive.get() && wp & MK_CONTROL != 0 => {
                let delta = ((wp >> 16) & 0xffff) as u16 as i16;
                push(WindowEvent::Scale(i32::from(delta.signum())));
                return 0;
            }
            _ => {}
        }
    }
    // SAFETY: default processing of a message of our window.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A topmost, click-through overlay window. Not `Send`: use it on the
/// thread that created it and runs its message loop.
pub struct OverlayWindow {
    hwnd: HWND,
    shared: Box<Shared>,
    visible: bool,
}

const BASE_EX_STYLE: u32 = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
const PASSIVE_EX_STYLE: u32 = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;

impl OverlayWindow {
    /// Create a hidden overlay window.
    pub fn new(title: &str) -> io::Result<Self> {
        register_class()?;
        let (class, title) = (class_name(), wide(title));
        // SAFETY: registered class, NUL-terminated strings, no parent or menu.
        let hwnd = unsafe {
            CreateWindowExW(
                BASE_EX_STYLE | PASSIVE_EX_STYLE,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let shared = Box::<Shared>::default();
        // SAFETY: valid window; the pointer stays valid until Drop clears it.
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                std::ptr::from_ref::<Shared>(&shared) as isize,
            )
        };
        Ok(Self {
            hwnd,
            shared,
            visible: false,
        })
    }

    /// Show `canvas` at screen position `(x, y)` (also shows the window).
    pub fn present(&mut self, canvas: &Canvas, x: i32, y: i32) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let pos = POINT { x, y };
        let size = SIZE {
            cx: canvas.width,
            cy: canvas.height,
        };
        let src = POINT { x: 0, y: 0 };
        // SAFETY: valid window and memory DC; all pointers are to locals.
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &pos,
                &size,
                canvas.dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            )
        };
        if !self.visible {
            // SAFETY: valid window.
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            self.visible = true;
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            // SAFETY: valid window.
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.visible = false;
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Put the window on top again (a game may have raised its own window).
    pub fn reassert_topmost(&self) {
        if self.visible {
            // SAFETY: valid window; position and size unchanged.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
    }

    /// Edit mode: the window takes clicks, can be dragged and reports
    /// [`WindowEvent`]s. Otherwise it is click-through and never activated.
    pub fn set_interactive(&mut self, on: bool) {
        if self.shared.interactive.replace(on) == on {
            return;
        }
        let style = BASE_EX_STYLE | if on { 0 } else { PASSIVE_EX_STYLE };
        // SAFETY: valid window; only the extended style changes. SetForegroundWindow
        // is called only when the window becomes interactive; it may fail, which is harmless.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style as isize);
            if on {
                SetForegroundWindow(self.hwnd);
            }
        }
    }

    pub fn is_interactive(&self) -> bool {
        self.shared.interactive.get()
    }

    /// Events since the last call.
    pub fn take_events(&self) -> Vec<WindowEvent> {
        std::mem::take(&mut *self.shared.events.borrow_mut())
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        // SAFETY: valid window owned by this value; the user data is cleared
        // before `shared` is freed.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
        }
    }
}

/// Horizontal text alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A 32-bit memory bitmap drawn with GDI, with alpha set by [`Canvas::finish`].
pub struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
    /// Created fonts by (pixel height, bold).
    fonts: Vec<((i32, bool), HFONT)>,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> io::Result<Self> {
        let (width, height) = (width.max(1), height.max(1));
        // SAFETY: a memory DC compatible with the screen.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                // SAFETY: the remaining fields may be zero.
                ..unsafe { std::mem::zeroed() }
            },
            // SAFETY: no colour table for 32-bit bitmaps.
            ..unsafe { std::mem::zeroed() }
        };
        let mut bits = null_mut();
        // SAFETY: valid DC and header; `bits` receives the pixel pointer.
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if bitmap.is_null() || bits.is_null() {
            let e = io::Error::last_os_error();
            // SAFETY: DC created above.
            unsafe { DeleteDC(dc) };
            return Err(e);
        }
        // SAFETY: valid DC and bitmap.
        let old = unsafe { SelectObject(dc, bitmap) };
        // SAFETY: valid DC.
        unsafe { SetBkMode(dc, TRANSPARENT as i32) };
        Ok(Self {
            dc,
            bitmap,
            old,
            bits: bits.cast(),
            width,
            height,
            fonts: Vec::new(),
        })
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
        let r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        // SAFETY: valid DC; the brush is deleted right after use.
        unsafe {
            let brush = CreateSolidBrush(color.colorref());
            if brush.is_null() {
                return;
            }
            FillRect(self.dc, &r, brush);
            DeleteObject(brush);
        }
    }

    /// One line of text inside the box `x, y, w, h`, vertically centred.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        text: &str,
        px: i32,
        bold: bool,
        color: Rgb,
        align: Align,
    ) {
        if text.is_empty() {
            return;
        }
        let Some(font) = self.font(px, bold) else {
            return;
        };
        let mut r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        let align = match align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        // SAFETY: valid DC and font; the text buffer is not empty (DrawTextW
        // reads the first character even when the count is 0, and an empty
        // Vec has a dangling pointer) and outlives the call.
        unsafe {
            let prev = SelectObject(self.dc, font);
            SetTextColor(self.dc, color.colorref());
            DrawTextW(
                self.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | align,
            );
            SelectObject(self.dc, prev);
        }
    }

    /// `None` if Windows could not create the font; it is not cached, so the
    /// caller skips the text.
    fn font(&mut self, px: i32, bold: bool) -> Option<HFONT> {
        if let Some((_, f)) = self.fonts.iter().find(|(k, _)| *k == (px, bold)) {
            return Some(*f);
        }
        let face = wide("Segoe UI");
        // SAFETY: NUL-terminated face name; plain font parameters.
        let f = unsafe {
            CreateFontW(
                -px.max(1),
                0,
                0,
                0,
                (if bold { FW_BOLD } else { FW_NORMAL }) as i32,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_DEFAULT_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                u32::from(CLEARTYPE_QUALITY),
                u32::from(DEFAULT_PITCH | FF_SWISS),
                face.as_ptr(),
            )
        };
        if f.is_null() {
            return None;
        }
        self.fonts.push(((px, bold), f));
        Some(f)
    }

    /// Make the drawing translucent: every pixel gets `opacity` (0..1),
    /// pixels outside the rounded corners of `radius` become transparent.
    pub fn finish(&mut self, opacity: f32, radius: i32) {
        // SAFETY: flush pending GDI drawing before touching the bits.
        unsafe { GdiFlush() };
        let (w, h) = (self.width as usize, self.height as usize);
        // SAFETY: the DIB section holds w * h 32-bit pixels and lives as long as `self`.
        let px = unsafe { std::slice::from_raw_parts_mut(self.bits, w * h * 4) };
        let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let r = radius.max(0) as f32;
        for y in 0..h {
            for x in 0..w {
                let inside = corner_coverage(x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32, r);
                let alpha = (a as f32 * inside).round() as u32;
                let p = &mut px[(y * w + x) * 4..(y * w + x) * 4 + 4];
                // BGRA, premultiplied.
                for c in &mut p[..3] {
                    *c = (u32::from(*c) * alpha / 255) as u8;
                }
                p[3] = alpha as u8;
            }
        }
    }
}

/// How much of the pixel centred at `(x, y)` lies inside a `w` x `h`
/// rectangle with corners rounded by `r` (anti-aliased, 0..1).
fn corner_coverage(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    if r <= 0.0 {
        return 1.0;
    }
    let cx = if x < r {
        r
    } else if x > w - r {
        w - r
    } else {
        return 1.0;
    };
    let cy = if y < r {
        r
    } else if y > h - r {
        h - r
    } else {
        return 1.0;
    };
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    (r - d + 0.5).clamp(0.0, 1.0)
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: objects created by this canvas, released once.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            for (_, f) in &self.fonts {
                DeleteObject(*f);
            }
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_corners() {
        assert_eq!(corner_coverage(0.5, 0.5, 100.0, 50.0, 0.0), 1.0);
        assert_eq!(corner_coverage(0.5, 0.5, 100.0, 50.0, 8.0), 0.0);
        assert_eq!(corner_coverage(50.0, 25.0, 100.0, 50.0, 8.0), 1.0);
        assert_eq!(corner_coverage(8.0, 0.5, 100.0, 50.0, 8.0), 1.0);
    }

    #[test]
    fn draws_into_the_canvas() {
        let mut c = Canvas::new(40, 20).unwrap();
        c.fill_rect(0, 0, 40, 20, Rgb(200, 100, 50));
        c.text(
            0,
            0,
            40,
            20,
            "+0.42",
            14,
            true,
            Rgb(255, 255, 255),
            Align::Center,
        );
        c.finish(0.5, 4);
        // SAFETY: 40 * 20 pixels.
        let px = unsafe { std::slice::from_raw_parts(c.bits, 40 * 20 * 4) };
        assert_eq!(px[3], 0, "corner is transparent");
        let mid = (10 * 40 + 2) * 4;
        assert_eq!(px[mid + 3], 128);
        assert!(monitors().iter().filter(|m| m.primary).count() <= 1);
    }

    #[test]
    fn empty_text_draws_nothing() {
        let mut c = Canvas::new(40, 20).unwrap();
        c.fill_rect(0, 0, 40, 20, Rgb(200, 100, 50));
        // SAFETY: flush GDI before reading the 40 * 20 pixels.
        let before = unsafe {
            GdiFlush();
            std::slice::from_raw_parts(c.bits, 40 * 20 * 4).to_vec()
        };
        // Crashed inside DrawTextW before empty text was skipped.
        c.text(0, 0, 40, 20, "", 14, false, Rgb(255, 255, 255), Align::Left);
        // SAFETY: as above.
        let after = unsafe {
            GdiFlush();
            std::slice::from_raw_parts(c.bits, 40 * 20 * 4).to_vec()
        };
        assert_eq!(before, after);
    }
}
