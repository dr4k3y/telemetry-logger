//! Minimal Win32 UI plumbing for the tray app: a thread message loop that can
//! be woken from other threads, thread timers, message boxes and a
//! single-instance guard.

use std::io;
use std::ops::ControlFlow;
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, KillTimer, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING,
    MB_OK, MB_SETFOREGROUND, MSG, MessageBoxW, PostThreadMessageW, SetTimer, TranslateMessage,
    WM_APP, WM_TIMER,
};

use crate::wide;

const WM_WAKE: u32 = WM_APP + 1;

/// What woke the message loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopEvent {
    /// [`Waker::wake`] was called.
    Wake,
    /// A [`ThreadTimer`] fired.
    Timer,
    /// A window message was dispatched (tray icon, menu, ...).
    Dispatched,
}

/// Wakes the message loop of the thread that created it. Cheap to clone;
/// repeated wakes before the loop runs are coalesced into one message.
#[derive(Clone)]
pub struct Waker {
    thread_id: u32,
    pending: Arc<AtomicBool>,
}

impl Waker {
    /// Waker for the calling thread's message loop.
    pub fn for_current_thread() -> Self {
        Self {
            // SAFETY: no preconditions.
            thread_id: unsafe { GetCurrentThreadId() },
            pending: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn wake(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            // SAFETY: posting a message without pointers to a thread id; a
            // failure (thread gone, queue full) only loses a wake-up.
            unsafe { PostThreadMessageW(self.thread_id, WM_WAKE, 0, 0) };
        }
    }
}

/// Run the calling thread's message loop until `f` returns `Break` or
/// `WM_QUIT` arrives.
pub fn run_message_loop(waker: &Waker, mut f: impl FnMut(LoopEvent) -> ControlFlow<()>) {
    // SAFETY: MSG is plain data; all-zero is a valid value.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: `msg` is a valid out pointer; null hwnd = all messages of this thread.
        let r = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if r == 0 || r == -1 {
            return;
        }
        let event = if msg.hwnd.is_null() && msg.message == WM_WAKE {
            waker.pending.store(false, Ordering::Release);
            LoopEvent::Wake
        } else if msg.hwnd.is_null() && msg.message == WM_TIMER {
            LoopEvent::Timer
        } else {
            // SAFETY: `msg` was filled by GetMessageW.
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            LoopEvent::Dispatched
        };
        if f(event).is_break() {
            return;
        }
    }
}

/// Periodic `WM_TIMER` for the calling thread's message loop. Stopped on drop.
pub struct ThreadTimer(usize);

impl ThreadTimer {
    pub fn start(period_ms: u32) -> io::Result<Self> {
        // SAFETY: thread timer (null hwnd, no callback): WM_TIMER is posted to this thread.
        let id = unsafe { SetTimer(null_mut(), 0, period_ms, None) };
        if id == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(id))
    }
}

impl Drop for ThreadTimer {
    fn drop(&mut self) {
        // SAFETY: `self.0` was returned by SetTimer for a thread timer.
        unsafe { KillTimer(null_mut(), self.0) };
    }
}

#[derive(Debug, Clone, Copy)]
pub enum MessageKind {
    Info,
    Warning,
    Error,
}

/// Modal message box (blocks the calling thread until closed).
pub fn message_box(title: &str, text: &str, kind: MessageKind) {
    let icon = match kind {
        MessageKind::Info => MB_ICONINFORMATION,
        MessageKind::Warning => MB_ICONWARNING,
        MessageKind::Error => MB_ICONERROR,
    };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | icon | MB_SETFOREGROUND,
        )
    };
}

/// Named mutex held for the lifetime of the process; a second instance sees
/// that it already exists.
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// `Ok(None)` if another instance holds `name`.
    pub fn acquire(name: &str) -> io::Result<Option<Self>> {
        let name = wide(name);
        // SAFETY: default security, not initially owned, NUL-terminated name.
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: no preconditions; read right after CreateMutexW.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: `h` is a valid handle we own.
            unsafe { CloseHandle(h) };
            return Ok(None);
        }
        Ok(Some(Self(h)))
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: valid handle owned by this guard.
        unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: a mutex handle may be used and closed from any thread.
unsafe impl Send for SingleInstance {}
