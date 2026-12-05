/// A batch of consecutive frames of one page; becomes one chunk on disk.
///
/// Blocks are allocated once and recycled, so pushing frames never allocates.
#[derive(Debug)]
pub struct FrameBlock {
    pub page: u16,
    pub page_size: usize,
    pub timestamps: Vec<i64>,
    pub data: Vec<u8>,
}

/// Bytes of frame data per block (≈ 2 s of ACR physics at about 320 Hz, see `native_hz` in tl-games).
pub const BLOCK_BYTES: usize = 512 * 1024;
/// Maximum frames per block.
pub const BLOCK_FRAMES: usize = 2048;

impl FrameBlock {
    pub fn new() -> Self {
        Self {
            page: 0,
            page_size: 0,
            timestamps: Vec::with_capacity(BLOCK_FRAMES),
            data: Vec::with_capacity(BLOCK_BYTES),
        }
    }

    /// Empty the block and assign it to `page`.
    pub fn reset(&mut self, page: u16, page_size: usize) {
        assert!(
            page_size > 0 && page_size <= BLOCK_BYTES,
            "page too large for a block"
        );
        self.page = page;
        self.page_size = page_size;
        self.timestamps.clear();
        self.data.clear();
    }

    pub fn len(&self) -> usize {
        self.timestamps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.timestamps.is_empty()
    }

    /// Timestamp of the first frame.
    pub fn first_ts(&self) -> Option<i64> {
        self.timestamps.first().copied()
    }

    /// Whether another frame fits without reallocating.
    pub fn has_room(&self) -> bool {
        self.timestamps.len() < self.timestamps.capacity()
            && self.data.len() + self.page_size <= self.data.capacity()
    }

    /// Append a frame filled in place by `fill`; if `fill` returns false the
    /// frame is discarded. Returns whether a frame was added.
    ///
    /// # Panics
    /// If there is no room (check [`FrameBlock::has_room`] first).
    pub fn push_with(&mut self, ts: i64, fill: impl FnOnce(&mut [u8]) -> bool) -> bool {
        assert!(self.has_room(), "block is full");
        let start = self.data.len();
        self.data.resize(start + self.page_size, 0);
        if fill(&mut self.data[start..]) {
            self.timestamps.push(ts);
            true
        } else {
            self.data.truncate(start);
            false
        }
    }
}

impl Default for FrameBlock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_and_discard() {
        let mut b = FrameBlock::new();
        b.reset(3, 4);
        assert!(b.push_with(10, |buf| {
            buf.copy_from_slice(&[1, 2, 3, 4]);
            true
        }));
        assert!(!b.push_with(11, |_| false));
        assert_eq!(b.timestamps, [10]);
        assert_eq!(b.data, [1, 2, 3, 4]);
    }

    #[test]
    fn never_reallocates() {
        let mut b = FrameBlock::new();
        b.reset(0, 800);
        let (ts_ptr, data_ptr) = (b.timestamps.as_ptr(), b.data.as_ptr());
        let mut n = 0;
        while b.has_room() {
            b.push_with(n, |_| true);
            n += 1;
        }
        assert_eq!(n as usize, BLOCK_BYTES / 800);
        assert_eq!((b.timestamps.as_ptr(), b.data.as_ptr()), (ts_ptr, data_ptr));
    }
}
