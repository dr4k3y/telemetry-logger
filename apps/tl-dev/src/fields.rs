//! Helpers for filling fixed-size text fields of the simulated shared memory.

/// Clear `dst`, then copy `src` into it. The last element is always left as
/// the zero terminator, so long values are cut short.
pub fn set_nul_terminated<T: Copy + Default>(dst: &mut [T], src: impl IntoIterator<Item = T>) {
    dst.fill(T::default());
    let max = dst.len() - 1;
    for (d, v) in dst.iter_mut().take(max).zip(src) {
        *d = v;
    }
}
