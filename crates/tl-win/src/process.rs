use std::io;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{INFINITE, OpenProcess, WaitForSingleObject};

/// Find a running process by executable name (case-insensitive, e.g. `acr.exe`).
///
/// Returns the PID of the first match. Only enumerates the process list; the
/// process itself is never opened.
pub fn find_process(exe_name: &str) -> io::Result<Option<u32>> {
    // SAFETY: plain FFI call; the returned handle is checked and closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }

    // SAFETY: PROCESSENTRY32W is plain old data; all-zero is a valid value.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    let mut found = None;
    // SAFETY: `snap` is a valid snapshot handle and `entry.dwSize` is initialised.
    let mut ok = unsafe { Process32FirstW(snap, &mut entry) } != 0;
    while ok {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        if name.eq_ignore_ascii_case(exe_name) {
            found = Some(entry.th32ProcessID);
            break;
        }
        // SAFETY: same as above.
        ok = unsafe { Process32NextW(snap, &mut entry) } != 0;
    }

    // SAFETY: `snap` is valid and not used afterwards.
    unsafe { CloseHandle(snap) };
    Ok(found)
}

/// Handle to another process opened with `SYNCHRONIZE` access only: it can
/// wait for the process to exit, nothing else (no memory or query access).
pub struct ProcessWatch {
    handle: HANDLE,
}

// SAFETY: a process handle may be used from any thread.
unsafe impl Send for ProcessWatch {}

const SYNCHRONIZE: u32 = 0x0010_0000;

impl ProcessWatch {
    pub fn open(pid: u32) -> io::Result<Self> {
        // SAFETY: plain FFI call; the handle is checked below.
        let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle })
    }

    /// Whether the process has exited (non-blocking, costs one system call).
    pub fn has_exited(&self) -> bool {
        // SAFETY: valid handle with SYNCHRONIZE access.
        unsafe { WaitForSingleObject(self.handle, 0) == WAIT_OBJECT_0 }
    }

    /// Block until the process has exited.
    pub fn wait(&self) {
        // SAFETY: valid handle with SYNCHRONIZE access.
        unsafe { WaitForSingleObject(self.handle, INFINITE) };
    }
}

impl Drop for ProcessWatch {
    fn drop(&mut self) {
        // SAFETY: handle opened in `open`, closed exactly once.
        unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own_exe_name() -> String {
        std::env::current_exe()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn finds_the_current_process() {
        let pid = find_process(&own_exe_name().to_uppercase()).unwrap();
        assert!(pid.is_some(), "case-insensitive lookup of our own exe");
        assert_eq!(find_process("no-such-process-tl.exe").unwrap(), None);
    }

    #[test]
    fn watch_sees_a_running_and_an_exited_process() {
        let me = ProcessWatch::open(std::process::id()).unwrap();
        assert!(!me.has_exited());

        let mut child = std::process::Command::new("cmd.exe")
            .args(["/C", "exit 0"])
            .spawn()
            .unwrap();
        let watch = ProcessWatch::open(child.id()).unwrap();
        child.wait().unwrap();
        assert!(watch.has_exited());
    }

    #[test]
    fn wait_returns_when_the_process_exits() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/C", "exit 0"])
            .spawn()
            .unwrap();
        let watch = ProcessWatch::open(child.id()).unwrap();
        watch.wait();
        assert!(watch.has_exited());
        child.wait().unwrap();
    }
}
