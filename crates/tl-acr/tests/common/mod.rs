//! Helpers shared by the integration tests.

use tl_acr::{Graphics, Page};

/// Writes `s` seconds into the lap-time text of a graphics frame (`MM:SS.mmm`).
pub fn set_clock(g: &mut Graphics, s: f32) {
    let text = format!("{:02}:{:06.3}", (s / 60.0) as u32, s % 60.0);
    for (dst, c) in g.current_time.iter_mut().zip(text.encode_utf16()) {
        *dst = c;
    }
}

/// The pages of an ACR recording as `(id, name, size)`, in `Page::ALL` order.
pub fn page_specs() -> Vec<(u16, &'static str, u32)> {
    Page::ALL
        .iter()
        .enumerate()
        .map(|(i, p)| (i as u16, p.name(), p.size() as u32))
        .collect()
}
