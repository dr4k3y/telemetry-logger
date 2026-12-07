//! Tray icons drawn at startup (no image assets): a coloured disc for the
//! state, with an orange badge when there is a warning or error.

use tray_icon::Icon;

const SIZE: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Game not running.
    Waiting,
    /// Game running, not recording.
    Attached,
    Recording,
    /// Recording, but the game is paused or in a menu: nothing is written.
    RecordingIdle,
    /// Automatic recording switched off.
    Paused,
}

impl Look {
    /// Every look, in the order `Icons` stores them.
    pub const ALL: [Look; 5] = [
        Look::Waiting,
        Look::Attached,
        Look::Recording,
        Look::RecordingIdle,
        Look::Paused,
    ];
}

// The colours match the app palette by value. tl-logger does not depend on
// tl-widgets or tl-viewer, so they are copied here.
const fn color(look: Look) -> [u8; 3] {
    match look {
        // Grey, as before.
        Look::Waiting => [0x8a, 0x8a, 0x8a],
        // `theme::WARN` in apps/tl-viewer/src/theme.rs.
        Look::Attached => [0xf0, 0xb4, 0x3c],
        // `LOSS` in crates/tl-widgets/src/palette.rs.
        Look::Recording => [0xe8, 0x4a, 0x5f],
        // About 60% of the recording red.
        Look::RecordingIdle => [0x8c, 0x2e, 0x3a],
        // `theme::ACCENT` in apps/tl-viewer/src/theme.rs.
        Look::Paused => [0x3e, 0xb8, 0xcc],
    }
}

/// Icons for every look, without and with the warning badge.
pub struct Icons {
    plain: [Icon; 5],
    warn: [Icon; 5],
}

impl Icons {
    pub fn new() -> Self {
        Self {
            plain: Look::ALL.map(|l| draw(color(l), false)),
            warn: Look::ALL.map(|l| draw(color(l), true)),
        }
    }

    pub fn get(&self, look: Look, warning: bool) -> Icon {
        let set = if warning { &self.warn } else { &self.plain };
        set[look as usize].clone()
    }
}

/// Anti-aliased disc with a dark rim, optional badge in the bottom-right corner.
fn draw(rgb: [u8; 3], badge: bool) -> Icon {
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
    let c = SIZE as f32 / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((fx - c).powi(2) + (fy - c).powi(2)).sqrt();
            let mut out = [0f32; 4];
            let disc = (c - 1.0 - d + 0.5).clamp(0.0, 1.0);
            if disc > 0.0 {
                let rim = (d - (c - 3.5)).clamp(0.0, 1.0);
                for (o, &ch) in out.iter_mut().zip(&rgb) {
                    *o = f32::from(ch) * (1.0 - 0.45 * rim);
                }
                out[3] = 255.0 * disc;
            }
            if badge {
                let (bx, by) = (SIZE as f32 - 7.5, SIZE as f32 - 7.5);
                let bd = ((fx - bx).powi(2) + (fy - by).powi(2)).sqrt();
                let a = (7.0 - bd + 0.5).clamp(0.0, 1.0);
                let ring = (bd - 5.0).clamp(0.0, 1.0);
                let badge_rgb = [255.0 * (1.0 - ring), 140.0 * (1.0 - ring), 0.0];
                for (o, b) in out.iter_mut().zip(badge_rgb) {
                    *o = *o * (1.0 - a) + b * a;
                }
                out[3] = out[3].max(255.0 * a);
            }
            let i = ((y * SIZE + x) * 4) as usize;
            for (p, v) in px[i..i + 4].iter_mut().zip(out) {
                *p = v.round() as u8;
            }
        }
    }
    Icon::from_rgba(px, SIZE, SIZE).expect("valid icon size")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_all_is_in_icon_order() {
        // `Icons::get` indexes its arrays by `look as usize`.
        for (i, look) in Look::ALL.iter().enumerate() {
            assert_eq!(*look as usize, i);
        }
    }
}
