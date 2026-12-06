//! Minimal Win32 UI plumbing for the tray app: a thread message loop that can
//! be woken from other threads, thread timers, message boxes and a
//! single-instance guard.

use std::io;
use std::ops::ControlFlow;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, GetCurrentThreadId, INFINITE, OpenEventW,
    SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, KillTimer, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING,
    MB_OK, MB_SETFOREGROUND, MSG, MessageBoxW, PostThreadMessageW, SetTimer, TranslateMessage,
    WM_APP, WM_TIMER,
};

use crate::{check, wide};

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
            // SAFETY: posting a message without pointers to a thread id.
            let posted = unsafe { PostThreadMessageW(self.thread_id, WM_WAKE, 0, 0) } != 0;
            if !posted {
                // Thread gone or queue full: this wake-up is lost. Clear the
                // flag so that a later wake can post again.
                self.pending.store(false, Ordering::Release);
            }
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
            // A wake posted during a modal loop (e.g. dragging a window) is
            // lost; allow the next one to be posted. Timer ticks still run.
            waker.pending.store(false, Ordering::Release);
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
pub struct SingleInstance {
    // Kept only so the mutex stays open until the guard is dropped.
    _handle: OwnedHandle,
}

impl SingleInstance {
    /// `Ok(None)` if another instance holds `name`.
    pub fn acquire(name: &str) -> io::Result<Option<Self>> {
        let name = wide(name);
        // SAFETY: default security, not initially owned, NUL-terminated name.
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `h` was just created and checked, and nothing else owns it.
        let owned = unsafe { OwnedHandle::from_raw_handle(h) };
        // SAFETY: no preconditions; read right after CreateMutexW.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // `owned` is dropped here, which closes the handle.
            return Ok(None);
        }
        Ok(Some(Self { _handle: owned }))
    }
}

/// Named auto-reset event: one process waits, others signal it (e.g. "settings
/// changed"). Lets another program notify the logger without polling.
pub struct NamedEvent(OwnedHandle);

impl NamedEvent {
    /// Create (or open, if it exists) the event for waiting.
    pub fn create(name: &str) -> io::Result<Self> {
        let name = wide(name);
        // SAFETY: default security, auto-reset, initially not signalled, NUL-terminated name.
        let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `h` was just created and checked, and nothing else owns it.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(h) }))
    }

    /// Signal an existing event. `Ok(false)` if nobody created it (the
    /// waiting program is not running).
    pub fn signal(name: &str) -> io::Result<bool> {
        let name = wide(name);
        // SAFETY: NUL-terminated name; only the right to set the event is requested.
        let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if h.is_null() {
            let e = io::Error::last_os_error();
            return if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) {
                Ok(false)
            } else {
                Err(e)
            };
        }
        // SAFETY: `h` is a valid event handle opened above and closed right after.
        // The error is read before CloseHandle runs.
        let set = check(unsafe { SetEvent(h) });
        // SAFETY: as above.
        unsafe { CloseHandle(h) };
        set.map(|()| true)
    }

    /// Block until the event is signalled.
    pub fn wait(&self) {
        // SAFETY: valid event handle owned by `self`.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) };
    }

    /// Create the event and a thread blocked on it (costs nothing): every
    /// time it is signalled, `flag` is set and `waker` wakes the message
    /// loop. The thread ends with the process.
    pub fn watch(name: &str, flag: Arc<AtomicBool>, waker: Waker) -> io::Result<()> {
        let event = Self::create(name)?;
        std::thread::Builder::new()
            .name("tl-event-watch".into())
            .spawn(move || {
                loop {
                    event.wait();
                    flag.store(true, Ordering::Release);
                    waker.wake();
                }
            })?;
        Ok(())
    }
}

/// `EVENT_QUERY_STATE`: query only; no right to wait on or change the event.
const EVENT_QUERY_STATE: u32 = 0x0001;

#[repr(C)]
struct EventBasicInformation {
    event_type: u32,
    event_state: i32,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryEvent(
        handle: HANDLE,
        class: u32,
        info: *mut EventBasicInformation,
        len: u32,
        ret_len: *mut u32,
    ) -> i32;
}

/// Named event opened to query its type and state (`NtQueryEvent`). Querying
/// never waits, and it takes no wake-up from other programs.
pub struct QueryEvent(OwnedHandle);

impl QueryEvent {
    /// Open an existing event for querying. `None` if it does not exist.
    pub fn open(name: &str) -> Option<Self> {
        let name = wide(name);
        // SAFETY: NUL-terminated name; query access only.
        let h = unsafe { OpenEventW(EVENT_QUERY_STATE, 0, name.as_ptr()) };
        if h.is_null() {
            return None;
        }
        // SAFETY: `h` was just opened and checked, and nothing else owns it.
        Some(Self(unsafe { OwnedHandle::from_raw_handle(h) }))
    }

    /// (manual reset, signalled)
    pub fn query(&self) -> Option<(bool, bool)> {
        let mut info = EventBasicInformation {
            event_type: 0,
            event_state: 0,
        };
        let mut len = 0;
        // SAFETY: valid handle with EVENT_QUERY_STATE; `info` matches
        // EventBasicInformation (class 0).
        let status = unsafe {
            NtQueryEvent(
                self.0.as_raw_handle(),
                0,
                &mut info,
                size_of::<EventBasicInformation>() as u32,
                &mut len,
            )
        };
        // NotificationEvent (0) = manual reset, SynchronizationEvent (1) = auto reset.
        (status >= 0).then_some((info.event_type == 0, info.event_state != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_event_sees_type_and_state() {
        let name = format!("Local\\tl_win_test_query_{}", std::process::id());
        let ev = NamedEvent::create(&name).unwrap();
        let q = QueryEvent::open(&name).expect("open for query");
        assert_eq!(q.query(), Some((false, false)), "auto reset, not signalled");
        assert!(NamedEvent::signal(&name).unwrap());
        assert_eq!(q.query(), Some((false, true)), "signalled");
        drop(ev);
    }

    #[test]
    fn instance_guard_releases_its_mutex_on_drop() {
        let name = format!("Local\\tl_win_test_instance_{}", std::process::id());
        let first = SingleInstance::acquire(&name)
            .unwrap()
            .expect("first instance");
        assert!(
            SingleInstance::acquire(&name).unwrap().is_none(),
            "second is refused"
        );
        drop(first);
        assert!(
            SingleInstance::acquire(&name).unwrap().is_some(),
            "free after drop"
        );
    }

    #[test]
    fn named_event_wakes_the_waiter() {
        let name = format!("Local\\tl_win_test_event_{}", std::process::id());
        assert!(!NamedEvent::signal(&name).unwrap(), "nobody created it yet");
        let ev = NamedEvent::create(&name).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            ev.wait();
            tx.send(()).unwrap();
        });
        assert!(NamedEvent::signal(&name).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("waiter woken");
        waiter.join().unwrap();
    }
}
