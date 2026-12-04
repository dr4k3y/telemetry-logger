use std::io;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

/// Bytes available to the current user on the volume containing `dir`.
pub fn free_space(dir: &Path) -> io::Result<u64> {
    let wdir = crate::wide(&dir.to_string_lossy());
    let mut available = 0u64;
    // SAFETY: valid NUL-terminated path; optional out-pointers may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wdir.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(available)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_dir_has_free_space() {
        assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
        assert!(free_space(Path::new(r"Q:\definitely\missing\dir")).is_err());
    }
}
