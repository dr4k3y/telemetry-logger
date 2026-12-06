//! The overlay window: a layered popup with its message loop and edit-mode events.

use std::cell::{Cell, RefCell};
use std::io;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetWindowLongPtrW,
    GetWindowRect, HTCAPTION, HWND_TOPMOST, MA_NOACTIVATE, RegisterClassExW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_EXITSIZEMOVE,
    WM_KEYDOWN, WM_MOUSEACTIVATE, WM_MOUSEWHEEL, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::Canvas;
use crate::wide;

const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const MK_CONTROL: usize = 0x0008;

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

/// The atom of the registered window class; 0 until a registration succeeds.
/// A failed registration is not kept, so a later call tries again.
static CLASS: Mutex<u16> = Mutex::new(0);

fn class_name() -> Vec<u16> {
    wide("tl_overlay_window")
}

fn register_class() -> io::Result<()> {
    let mut atom = CLASS.lock().unwrap_or_else(PoisonError::into_inner);
    if *atom != 0 {
        return Ok(());
    }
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
    let registered = unsafe { RegisterClassExW(&class) };
    if registered == 0 {
        return Err(io::Error::other("cannot register the overlay window class"));
    }
    *atom = registered;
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
