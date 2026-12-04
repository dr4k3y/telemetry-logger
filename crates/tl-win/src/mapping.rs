use std::io;
use std::ptr::NonNull;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
    MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};

/// Read-only view of a named file mapping owned by another process (the game).
///
/// The game writes into this memory concurrently and without any lock, so all
/// reads are volatile and a copy may be torn. Callers detect tearing by
/// comparing a packet counter before and after the copy.
pub struct SharedMapping {
    handle: HANDLE,
    view: NonNull<u8>,
    len: usize,
}

// SAFETY: the view is only ever read through volatile loads, and both the
// mapping handle and the view address stay valid on any thread until `Drop`.
unsafe impl Send for SharedMapping {}

impl SharedMapping {
    /// Open an existing named mapping (e.g. `Local\acpmf_physics`) and map the
    /// first `len` bytes read-only.
    ///
    /// Returns an error of kind [`io::ErrorKind::NotFound`] when the mapping
    /// does not exist, i.e. the game is not running or has not created it yet.
    pub fn open_read(name: &str, len: usize) -> io::Result<Self> {
        let wname = crate::wide(name);
        // SAFETY: `wname` is a valid NUL-terminated UTF-16 string that outlives the call.
        let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, wname.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `handle` is a valid file-mapping handle opened with FILE_MAP_READ.
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, len) };
        let Some(view) = NonNull::new(view.Value.cast::<u8>()) else {
            let err = io::Error::last_os_error();
            // SAFETY: `handle` is valid and owned by us; it is not used afterwards.
            unsafe { CloseHandle(handle) };
            return Err(err);
        };
        Ok(Self { handle, view, len })
    }

    /// Number of mapped bytes.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Always false: a mapping is never opened with zero length.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Volatile read of an `i32` at `offset` (used for packet counters).
    ///
    /// # Panics
    /// If the read would go past the mapped length or `offset` is not 4-aligned.
    pub fn read_i32(&self, offset: usize) -> i32 {
        assert!(
            offset.is_multiple_of(4) && in_bounds(offset, 4, self.len),
            "bad i32 offset {offset}"
        );
        // SAFETY: bounds and alignment checked above (the view base is page-aligned).
        unsafe { self.view.as_ptr().add(offset).cast::<i32>().read_volatile() }
    }

    /// Volatile read of a `u32` at a 4-aligned `offset`.
    ///
    /// # Panics
    /// If the read would go past the mapped length or `offset` is not 4-aligned.
    pub fn read_u32(&self, offset: usize) -> u32 {
        self.read_i32(offset) as u32
    }

    /// Volatile read of 8 bytes at a 4-aligned `offset` as two 32-bit loads
    /// (not atomic; fine for detecting changes).
    pub fn read_u64(&self, offset: usize) -> u64 {
        u64::from(self.read_u32(offset)) | (u64::from(self.read_u32(offset + 4)) << 32)
    }

    /// Copy `dst.len()` bytes starting at the 4-aligned `offset` using
    /// volatile 32-bit loads. Not atomic with respect to the game's writes.
    ///
    /// # Panics
    /// If the range goes past the mapped length or `offset` is not 4-aligned.
    pub fn copy_range_to(&self, offset: usize, dst: &mut [u8]) {
        assert!(
            offset.is_multiple_of(4) && in_bounds(offset, dst.len(), self.len),
            "bad range {offset}+{}",
            dst.len()
        );
        // SAFETY: bounds checked above; the page-aligned base plus a 4-aligned
        // offset keeps the u32 loads aligned.
        let base = unsafe { self.view.as_ptr().add(offset) };
        let words = dst.len() / 4;
        for i in 0..words {
            // SAFETY: `offset + i * 4 + 4 <= len`.
            let w = unsafe { base.add(i * 4).cast::<u32>().read_volatile() };
            dst[i * 4..i * 4 + 4].copy_from_slice(&w.to_ne_bytes());
        }
        for (i, byte) in dst.iter_mut().enumerate().skip(words * 4) {
            // SAFETY: `offset + i < offset + dst.len() <= len`.
            *byte = unsafe { base.add(i).read_volatile() };
        }
    }

    /// Copy the whole view into `dst` using volatile 32-bit loads.
    ///
    /// The copy is not atomic with respect to the game's writes.
    ///
    /// # Panics
    /// If `dst.len() != self.len()`.
    pub fn copy_to(&self, dst: &mut [u8]) {
        assert_eq!(dst.len(), self.len, "destination size mismatch");
        let base = self.view.as_ptr();
        let words = self.len / 4;
        for i in 0..words {
            // SAFETY: `i * 4 + 4 <= len`, and the page-aligned base keeps u32 loads aligned.
            let w = unsafe { base.add(i * 4).cast::<u32>().read_volatile() };
            dst[i * 4..i * 4 + 4].copy_from_slice(&w.to_ne_bytes());
        }
        for (i, byte) in dst.iter_mut().enumerate().skip(words * 4) {
            // SAFETY: `i < dst.len() == len`.
            *byte = unsafe { base.add(i).read_volatile() };
        }
    }

    /// Copy the view into `dst`, retrying up to `max_retries` times while the
    /// `i32` counter at `counter_offset` changes during the copy (which means
    /// the game was writing and the copy may mix two updates).
    pub fn copy_consistent(
        &self,
        counter_offset: usize,
        dst: &mut [u8],
        max_retries: u32,
    ) -> CopyOutcome {
        let mut torn = 0;
        loop {
            let before = self.read_i32(counter_offset);
            self.copy_to(dst);
            if self.read_i32(counter_offset) == before {
                return CopyOutcome { torn, clean: true };
            }
            torn += 1;
            if torn > max_retries {
                return CopyOutcome { torn, clean: false };
            }
        }
    }
}

/// `offset..offset + len` lies within `0..total` (without overflowing).
fn in_bounds(offset: usize, len: usize, total: usize) -> bool {
    offset.checked_add(len).is_some_and(|end| end <= total)
}

/// Result of [`SharedMapping::copy_consistent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyOutcome {
    /// Number of copies during which the counter changed.
    pub torn: u32,
    /// Whether the final copy was consistent.
    pub clean: bool,
}

impl Drop for SharedMapping {
    fn drop(&mut self) {
        // SAFETY: the view and handle were created in `open_read` and are released exactly once.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view.as_ptr().cast(),
            });
            CloseHandle(self.handle);
        }
    }
}

/// A named mapping created and owned by this process, writable.
///
/// Used by the game simulator in `tl-dev` to stand in for the real game in
/// tests; the logger itself never creates or writes mappings.
pub struct OwnedMapping {
    handle: HANDLE,
    view: NonNull<u8>,
    len: usize,
}

// SAFETY: as for `SharedMapping`; writes go through `&mut self`.
unsafe impl Send for OwnedMapping {}

impl OwnedMapping {
    /// Create a page-file backed mapping named `name` of `len` bytes (zeroed).
    ///
    /// Fails with [`io::ErrorKind::AlreadyExists`] if another process already
    /// created a mapping with this name (e.g. the real game is running).
    pub fn create(name: &str, len: usize) -> io::Result<Self> {
        let wname = crate::wide(name);
        // SAFETY: valid NUL-terminated name; INVALID_HANDLE_VALUE selects the page file.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                (len as u64 >> 32) as u32,
                len as u32,
                wname.as_ptr(),
            )
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: plain FFI call, read immediately after CreateFileMappingW.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: handle is valid and not used afterwards.
            unsafe { CloseHandle(handle) };
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("mapping {name} already exists"),
            ));
        }
        // SAFETY: valid mapping handle of at least `len` bytes.
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
        let Some(view) = NonNull::new(view.Value.cast::<u8>()) else {
            let err = io::Error::last_os_error();
            // SAFETY: handle is valid and not used afterwards.
            unsafe { CloseHandle(handle) };
            return Err(err);
        };
        Ok(Self { handle, view, len })
    }

    /// Copy `src` into the mapping at `offset`.
    ///
    /// # Panics
    /// If the write would go past the end of the mapping.
    pub fn write(&mut self, offset: usize, src: &[u8]) {
        assert!(
            in_bounds(offset, src.len(), self.len),
            "write out of bounds"
        );
        // SAFETY: bounds checked; `src` cannot overlap our private view.
        unsafe {
            std::ptr::copy_nonoverlapping(src.as_ptr(), self.view.as_ptr().add(offset), src.len())
        };
    }

    /// Volatile write of an `i32` (e.g. a packet counter, written last).
    ///
    /// # Panics
    /// If out of bounds or not 4-aligned.
    pub fn write_i32(&mut self, offset: usize, v: i32) {
        assert!(
            offset.is_multiple_of(4) && in_bounds(offset, 4, self.len),
            "bad i32 offset {offset}"
        );
        // SAFETY: bounds and alignment checked (page-aligned base).
        unsafe {
            self.view
                .as_ptr()
                .add(offset)
                .cast::<i32>()
                .write_volatile(v)
        };
    }
}

impl Drop for OwnedMapping {
    fn drop(&mut self) {
        // SAFETY: created in `create` and released exactly once.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view.as_ptr().cast(),
            });
            CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(tag: &str, len: usize) -> (OwnedMapping, SharedMapping) {
        let name = format!("Local\tl_win_test_{tag}_{}", std::process::id());
        let owned = OwnedMapping::create(&name, len).unwrap();
        let shared = SharedMapping::open_read(&name, len).unwrap();
        (owned, shared)
    }

    #[test]
    fn reads_what_the_owner_writes() {
        let (mut w, r) = pair("rw", 64);
        assert_eq!(r.len(), 64);
        w.write(8, &[1, 2, 3, 4, 5, 6, 7]);
        w.write_i32(0, -5);
        w.write_i32(60, 0x0102_0304);
        assert_eq!(r.read_i32(0), -5);
        assert_eq!(r.read_u32(60), 0x0102_0304);
        assert_eq!(r.read_u64(8), u64::from_le_bytes([1, 2, 3, 4, 5, 6, 7, 0]));

        let mut part = [0u8; 7];
        r.copy_range_to(8, &mut part);
        assert_eq!(part, [1, 2, 3, 4, 5, 6, 7]);

        let mut all = vec![0u8; 64];
        let outcome = r.copy_consistent(0, &mut all, 2);
        assert_eq!(
            outcome,
            CopyOutcome {
                torn: 0,
                clean: true
            }
        );
        assert_eq!(&all[8..15], &part);
    }

    #[test]
    fn second_owner_and_missing_mapping_are_errors() {
        let (_w, _r) = pair("dup", 16);
        let name = format!("Local\tl_win_test_dup_{}", std::process::id());
        let e = OwnedMapping::create(&name, 16).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        let missing = format!("Local\tl_win_test_missing_{}", std::process::id());
        let e = SharedMapping::open_read(&missing, 16).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    #[should_panic(expected = "bad i32 offset")]
    fn read_past_the_end_panics() {
        let (_w, r) = pair("end", 16);
        r.read_i32(16);
    }

    #[test]
    #[should_panic(expected = "bad i32 offset")]
    fn overflowing_offset_panics() {
        let (_w, r) = pair("overflow", 16);
        r.read_i32(usize::MAX - 3);
    }

    #[test]
    #[should_panic(expected = "bad range")]
    fn overflowing_range_panics() {
        let (_w, r) = pair("range", 16);
        r.copy_range_to(usize::MAX - 3, &mut [0u8; 8]);
    }

    #[test]
    #[should_panic(expected = "write out of bounds")]
    fn overflowing_write_panics() {
        let (mut w, _r) = pair("write", 16);
        w.write(usize::MAX, &[1, 2]);
    }

    #[test]
    fn bounds() {
        assert!(in_bounds(0, 16, 16));
        assert!(!in_bounds(1, 16, 16));
        assert!(!in_bounds(usize::MAX, 1, usize::MAX));
    }
}
