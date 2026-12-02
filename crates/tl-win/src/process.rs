use std::io;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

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
