//! One click-through window per shown widget ([`Slot`]), drawing only when
//! what it shows changed, and keeping the list of windows in step with the
//! settings ([`reconcile`]).

use std::io;

use tl_settings::overlay_config::WidgetId;
use tl_widgets::DisplayList;
use tl_win::overlay::{Canvas, OverlayWindow, Rgb};

use crate::widgets;

/// The window of one widget and what it shows.
pub struct Slot {
    pub id: WidgetId,
    pub window: OverlayWindow,
    canvas: Option<Canvas>,
    /// What the window shows and where, `None` when hidden or when the next
    /// [`Slot::present`] must draw.
    pub shown: Option<(DisplayList, i32, i32)>,
    /// The list being built for this tick. Swapped with the shown one when
    /// drawn, so neither list is allocated again per tick.
    pub next: DisplayList,
    /// When the window was last drawn.
    drawn_at: f64,
    /// New values are drawn at most this often; a change of size or
    /// position is drawn at once.
    pub redraw_every_s: f64,
}

impl Slot {
    /// A slot with a hidden window.
    pub fn new(id: WidgetId, redraw_every_s: f64) -> io::Result<Self> {
        Ok(Self {
            id,
            window: OverlayWindow::new("Telemetry overlay")?,
            canvas: None,
            shown: None,
            next: DisplayList::default(),
            drawn_at: f64::MIN,
            redraw_every_s,
        })
    }

    pub fn hide(&mut self) {
        self.window.hide();
        self.shown = None;
    }

    /// Make the next [`Slot::present`] draw, whatever changed.
    pub fn invalidate(&mut self) {
        self.shown = None;
    }

    /// Size in pixels of what the window shows.
    pub fn shown_size(&self) -> Option<(i32, i32)> {
        self.shown.as_ref().map(|(l, ..)| (l.width, l.height))
    }

    /// Show [`Slot::next`] at `(x, y)` unless [`must_draw`] says the window
    /// already shows it (or new values come too soon). The canvas is
    /// cleared, painted and finished with `opacity` and rounded corners of
    /// `radius` pixels. An empty list hides the window. Returns whether the
    /// window was drawn.
    pub fn present(
        &mut self,
        (x, y): (i32, i32),
        now: f64,
        opacity: f32,
        radius: i32,
    ) -> io::Result<bool> {
        let (w, h) = (self.next.width, self.next.height);
        if w <= 0 || h <= 0 {
            self.hide();
            return Ok(false);
        }
        let since = now - self.drawn_at;
        if !must_draw(
            self.shown.as_ref(),
            &self.next,
            (x, y),
            since,
            self.redraw_every_s,
        ) {
            return Ok(false);
        }
        let fits = self
            .canvas
            .as_ref()
            .is_some_and(|c| (c.width(), c.height()) == (w, h));
        if !fits {
            self.canvas = Some(Canvas::new(w, h)?);
        }
        let Some(canvas) = self.canvas.as_mut() else {
            return Ok(false);
        };
        // Translucent shapes blend over what is there: start from black, not
        // from the last frame.
        canvas.fill_rect(0, 0, w, h, Rgb(0, 0, 0));
        widgets::paint_list(&self.next, canvas);
        canvas.finish(opacity, radius);
        self.window.present(canvas, x, y);
        let old = self.shown.take().map(|(l, ..)| l).unwrap_or_default();
        let drawn = std::mem::replace(&mut self.next, old);
        self.shown = Some((drawn, x, y));
        self.drawn_at = now;
        Ok(true)
    }

    /// Whether [`Slot::present`] would not draw a list of `size` at `pos`
    /// now, whatever it holds (see [`too_soon`]). The caller can then skip
    /// building it.
    pub fn too_soon(&self, size: (i32, i32), pos: (i32, i32), now: f64) -> bool {
        too_soon(
            self.shown.as_ref(),
            size,
            pos,
            now - self.drawn_at,
            self.redraw_every_s,
        )
    }
}

/// Whether a list of `size` at `pos` cannot be drawn yet when the window
/// shows `shown`: the size and position are the same and `since_drawn` (s)
/// is less than `every` (s). Then [`must_draw`] is false for every such list.
pub fn too_soon(
    shown: Option<&(DisplayList, i32, i32)>,
    size: (i32, i32),
    pos: (i32, i32),
    since_drawn: f64,
    every: f64,
) -> bool {
    shown.is_some_and(|(list, x, y)| {
        (*x, *y) == pos && (list.width, list.height) == size && since_drawn < every
    })
}

/// Whether `next` at `pos` has to be drawn when the window shows `shown`:
/// always when nothing is shown or the size or position changed, never when
/// the list is the same, and for new values only when `since_drawn` (s) is
/// at least `every` (s).
pub fn must_draw(
    shown: Option<&(DisplayList, i32, i32)>,
    next: &DisplayList,
    pos: (i32, i32),
    since_drawn: f64,
    every: f64,
) -> bool {
    match shown {
        None => true,
        Some((list, x, y)) => {
            if (*x, *y) != pos || (list.width, list.height) != (next.width, next.height) {
                true
            } else if list == next {
                false
            } else {
                since_drawn >= every
            }
        }
    }
}

/// Make `slots` hold one slot per id of `wanted`, in that order: slots of ids
/// that are still wanted are kept (with their windows), `create` makes the
/// missing ones (`None`: it could not, the id is left out) and the slots of
/// ids no longer wanted are dropped, which closes their windows. Repeated
/// ids get one slot.
pub fn reconcile<S>(
    slots: &mut Vec<S>,
    wanted: &[WidgetId],
    id_of: impl Fn(&S) -> WidgetId,
    mut create: impl FnMut(WidgetId) -> Option<S>,
) {
    let mut old = std::mem::take(slots);
    for &id in wanted {
        if slots.iter().any(|s| id_of(s) == id) {
            continue;
        }
        if let Some(i) = old.iter().position(|s| id_of(s) == id) {
            slots.push(old.swap_remove(i));
        } else if let Some(s) = create(id) {
            slots.push(s);
        }
    }
    // What is left in `old` is dropped here.
}

#[cfg(test)]
mod tests {
    use super::*;
    use tl_widgets::{DrawOp, PxRect, Rgba};

    /// A slot stand-in: its id and a serial number telling which one it is.
    #[derive(Debug, PartialEq)]
    struct Fake(WidgetId, u32);

    #[test]
    fn reconcile_keeps_creates_and_drops_by_id() {
        let mut serial = 0;
        let mut created = Vec::new();
        let mut create = |id| {
            serial += 1;
            created.push(id);
            Some(Fake(id, serial))
        };
        let mut slots = Vec::new();
        let (d, a, b, c) = (
            WidgetId::Delta,
            WidgetId::Custom(1),
            WidgetId::Custom(2),
            WidgetId::Custom(3),
        );
        reconcile(&mut slots, &[d, a, b], |s: &Fake| s.0, &mut create);
        assert_eq!(slots, [Fake(d, 1), Fake(a, 2), Fake(b, 3)]);

        // 2 removed, 3 added, 1 kept with its window; order follows `wanted`.
        reconcile(&mut slots, &[d, c, a], |s: &Fake| s.0, &mut create);
        assert_eq!(slots, [Fake(d, 1), Fake(c, 4), Fake(a, 2)]);

        // A repeated id gets one slot; nothing new is created.
        reconcile(&mut slots, &[d, a, a], |s: &Fake| s.0, &mut create);
        assert_eq!(slots, [Fake(d, 1), Fake(a, 2)]);
        assert_eq!(created, [d, a, b, c]);
    }

    #[test]
    fn reconcile_leaves_out_what_cannot_be_created() {
        let mut slots = vec![Fake(WidgetId::Delta, 1)];
        reconcile(
            &mut slots,
            &[WidgetId::Delta, WidgetId::Custom(5)],
            |s: &Fake| s.0,
            |_| None,
        );
        assert_eq!(slots, [Fake(WidgetId::Delta, 1)]);
        reconcile(&mut slots, &[], |s: &Fake| s.0, |_| None);
        assert!(slots.is_empty());
    }

    fn list(w: i32, color: u8) -> DisplayList {
        DisplayList {
            width: w,
            height: 10,
            ops: vec![DrawOp::Rect {
                r: PxRect {
                    x: 0.0,
                    y: 0.0,
                    w: w as f32,
                    h: 10.0,
                },
                color: Rgba(color, 0, 0, 255),
                radius: 0.0,
            }],
        }
    }

    #[test]
    fn redraw_only_on_change_and_not_too_often() {
        let shown = (list(20, 1), 5, 5);
        // Nothing shown yet: draw.
        assert!(must_draw(None, &list(20, 1), (5, 5), 0.0, 0.1));
        // Same list, same place: never, however long ago.
        assert!(!must_draw(Some(&shown), &list(20, 1), (5, 5), 99.0, 0.1));
        // New values: only after `every`.
        assert!(!must_draw(Some(&shown), &list(20, 2), (5, 5), 0.05, 0.1));
        assert!(must_draw(Some(&shown), &list(20, 2), (5, 5), 0.1, 0.1));
        // Moved or resized: at once.
        assert!(must_draw(Some(&shown), &list(20, 1), (6, 5), 0.0, 0.1));
        assert!(must_draw(Some(&shown), &list(21, 1), (5, 5), 0.0, 0.1));
    }

    #[test]
    fn too_soon_only_when_nothing_could_be_drawn() {
        let shown = (list(20, 1), 5, 5);
        // Nothing shown yet: build and draw.
        assert!(!too_soon(None, (20, 10), (5, 5), 0.0, 0.1));
        // Same size and place, new values too soon: skip.
        assert!(too_soon(Some(&shown), (20, 10), (5, 5), 0.05, 0.1));
        // Time for new values.
        assert!(!too_soon(Some(&shown), (20, 10), (5, 5), 0.1, 0.1));
        // Moved or resized: drawn at once, so built.
        assert!(!too_soon(Some(&shown), (20, 10), (6, 5), 0.0, 0.1));
        assert!(!too_soon(Some(&shown), (21, 10), (5, 5), 0.0, 0.1));
        // Whenever it is too soon, no list of that size would be drawn.
        for since in [0.0, 0.05, 0.099, 0.1, 1.0] {
            for pos in [(5, 5), (6, 5)] {
                for next in [list(20, 1), list(20, 2), list(21, 1)] {
                    let size = (next.width, next.height);
                    if too_soon(Some(&shown), size, pos, since, 0.1) {
                        assert!(!must_draw(Some(&shown), &next, pos, since, 0.1));
                    }
                }
            }
        }
    }
}
