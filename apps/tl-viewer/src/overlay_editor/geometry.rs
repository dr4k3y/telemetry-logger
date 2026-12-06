//! Element placement maths in design units: snapping, resize handles, hit
//! testing and finding room for a new element. Pure, so it is unit-tested.

use tl_widgets::{Size, URect};

/// Grid step elements snap to.
pub const GRID_STEP: f32 = 2.0;
/// An edge closer than this to another element's edge snaps to it.
pub const SNAP_DIST: f32 = 3.0;
/// Smallest width and height a resize leaves.
pub const MIN_SIZE: f32 = 4.0;

/// A point in design units.
pub type Point = (f32, f32);

/// One of the eight resize handles of the selected element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    NW,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
}

impl Handle {
    pub const ALL: [Handle; 8] = [
        Self::NW,
        Self::N,
        Self::NE,
        Self::E,
        Self::SE,
        Self::S,
        Self::SW,
        Self::W,
    ];

    /// Which edges the handle moves: horizontal (-1 left, 1 right, 0 none)
    /// and vertical (-1 top, 1 bottom, 0 none).
    pub fn sides(self) -> (i8, i8) {
        match self {
            Self::NW => (-1, -1),
            Self::N => (0, -1),
            Self::NE => (1, -1),
            Self::E => (1, 0),
            Self::SE => (1, 1),
            Self::S => (0, 1),
            Self::SW => (-1, 1),
            Self::W => (-1, 0),
        }
    }

    /// Where the handle sits on `r`.
    pub fn point(self, r: URect) -> Point {
        let (h, v) = self.sides();
        let at = |side: i8, start: f32, len: f32| start + len * (f32::from(side) + 1.0) / 2.0;
        (at(h, r.x, r.w), at(v, r.y, r.h))
    }
}

/// The handle of `r` within `reach` of `p` (the nearest one), if any.
pub fn handle_at(r: URect, p: Point, reach: f32) -> Option<Handle> {
    Handle::ALL
        .into_iter()
        .map(|h| {
            let (x, y) = h.point(r);
            (h, (x - p.0).abs().max((y - p.1).abs()))
        })
        .filter(|&(_, d)| d <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h)
}

/// Whether `p` is inside `r` (edges included).
pub fn contains(r: URect, p: Point) -> bool {
    p.0 >= r.x && p.0 <= r.x + r.w && p.1 >= r.y && p.1 <= r.y + r.h
}

/// The topmost element at `p`: later elements are drawn on top, so the
/// list is searched from the end.
pub fn hit_test(rects: &[URect], p: Point) -> Option<usize> {
    rects.iter().rposition(|&r| contains(r, p))
}

/// `v` rounded to the grid.
fn to_grid(v: f32) -> f32 {
    (v / GRID_STEP).round() * GRID_STEP
}

/// The smallest shift that puts one of `edges` on one of `targets`, if one
/// is within [`SNAP_DIST`].
fn edge_shift(edges: &[f32], targets: &[f32]) -> Option<f32> {
    let mut best: Option<f32> = None;
    for &e in edges {
        for &t in targets {
            let d = t - e;
            if d.abs() <= SNAP_DIST && best.is_none_or(|b| d.abs() < b.abs()) {
                best = Some(d);
            }
        }
    }
    best
}

/// `v` moved onto the nearest target edge within [`SNAP_DIST`], or else
/// onto the grid.
fn snap_value(v: f32, targets: &[f32]) -> f32 {
    targets
        .iter()
        .copied()
        .filter(|t| (t - v).abs() <= SNAP_DIST)
        .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        .unwrap_or_else(|| to_grid(v))
}

/// Edges other elements and the widget offer for snapping, per axis.
fn targets(others: &[URect], area: Size) -> (Vec<f32>, Vec<f32>) {
    let mut xs = vec![0.0, area.w];
    let mut ys = vec![0.0, area.h];
    for o in others {
        xs.extend([o.x, o.x + o.w]);
        ys.extend([o.y, o.y + o.h]);
    }
    (xs, ys)
}

/// `start` moved by `d`. With `snap`, an edge within [`SNAP_DIST`] of
/// another element's edge (or the widget's) lands on it; otherwise the
/// position goes to the grid. The result stays inside the widget.
pub fn move_rect(start: URect, d: Point, others: &[URect], area: Size, snap: bool) -> URect {
    let (xs, ys) = targets(others, area);
    let axis = |pos: f32, len: f32, targets: &[f32], room: f32| {
        let mut p = pos;
        if snap {
            p = edge_shift(&[p, p + len], targets).map_or_else(|| to_grid(p), |s| p + s);
        }
        p.min(room - len).max(0.0)
    };
    URect {
        x: axis(start.x + d.0, start.w, &xs, area.w),
        y: axis(start.y + d.1, start.h, &ys, area.h),
        ..start
    }
}

/// `start` resized by dragging `handle` by `d`. Moving edges snap like in
/// [`move_rect`]; the result is at least [`MIN_SIZE`] wide and high where
/// the widget has room for it, and never leaves the widget.
pub fn resize_rect(
    start: URect,
    handle: Handle,
    d: Point,
    others: &[URect],
    area: Size,
    snap: bool,
) -> URect {
    let (xs, ys) = targets(others, area);
    let (h, v) = handle.sides();
    let (left, right) = resize_axis(start.x, start.w, h, d.0, &xs, area.w, snap);
    let (top, bottom) = resize_axis(start.y, start.h, v, d.1, &ys, area.h, snap);
    URect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

/// One axis of [`resize_rect`]: the new low and high edge.
fn resize_axis(
    pos: f32,
    len: f32,
    side: i8,
    d: f32,
    targets: &[f32],
    room: f32,
    snap: bool,
) -> (f32, f32) {
    let (mut lo, mut hi) = (pos, pos + len);
    let place = |v: f32| if snap { snap_value(v, targets) } else { v };
    match side {
        -1 => lo = place(lo + d).min(hi - MIN_SIZE).max(0.0),
        1 => hi = place(hi + d).max(lo + MIN_SIZE).min(room),
        _ => {}
    }
    (lo, hi)
}

/// `r` moved by `d` (arrow keys), kept inside the widget.
pub fn nudge(r: URect, d: Point, area: Size) -> URect {
    move_rect(r, d, &[], area, false)
}

/// Whether two rectangles overlap (touching edges do not count).
fn overlaps(a: URect, b: URect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// A place for a new element of size `want` (shrunk to fit the widget):
/// the first spot, top to bottom and left to right, at the widget's edge or
/// next to an element, that overlaps no element. The top-left corner when
/// the widget is full.
pub fn free_spot(want: Point, others: &[URect], area: Size) -> URect {
    let (w, h) = (want.0.min(area.w).max(0.0), want.1.min(area.h).max(0.0));
    let up = |v: f32| (v / GRID_STEP).ceil() * GRID_STEP;
    let mut xs: Vec<f32> = std::iter::once(0.0)
        .chain(others.iter().map(|o| up(o.x + o.w)))
        .collect();
    let mut ys: Vec<f32> = std::iter::once(0.0)
        .chain(others.iter().map(|o| up(o.y + o.h)))
        .collect();
    for v in [&mut xs, &mut ys] {
        v.sort_by(f32::total_cmp);
        v.dedup();
    }
    for &y in &ys {
        for &x in &xs {
            let r = URect { x, y, w, h };
            if x + w <= area.w && y + h <= area.h && !others.iter().any(|&o| overlaps(r, o)) {
                return r;
            }
        }
    }
    URect {
        x: 0.0,
        y: 0.0,
        w,
        h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Size = Size { w: 200.0, h: 100.0 };

    fn rect(x: f32, y: f32, w: f32, h: f32) -> URect {
        URect { x, y, w, h }
    }

    #[test]
    fn move_snaps_to_the_grid() {
        let r = move_rect(rect(10.0, 10.0, 20.0, 10.0), (5.3, 0.9), &[], AREA, true);
        assert_eq!((r.x, r.y), (16.0, 10.0));
        assert_eq!((r.w, r.h), (20.0, 10.0));
    }

    #[test]
    fn move_snaps_to_other_edges_before_the_grid() {
        let other = rect(50.0, 41.0, 30.0, 9.0);
        // Left edge 47.5 is 2.5 from the other's left edge at 50.
        let r = move_rect(
            rect(10.0, 10.0, 20.0, 10.0),
            (37.5, 0.0),
            &[other],
            AREA,
            true,
        );
        assert_eq!(r.x, 50.0);
        // Right edge (x + 20) 48.5 is 1.5 from 50: right edges snap too.
        let r = move_rect(
            rect(10.0, 10.0, 20.0, 10.0),
            (18.5, 0.0),
            &[other],
            AREA,
            true,
        );
        assert_eq!(r.x, 30.0);
        // Bottom edge 39.5 snaps to the other's top at 41.
        let r = move_rect(
            rect(10.0, 10.0, 20.0, 10.0),
            (0.0, 19.5),
            &[other],
            AREA,
            true,
        );
        assert_eq!(r.y, 31.0);
        // Too far from any edge: the grid.
        let r = move_rect(
            rect(10.0, 10.0, 20.0, 10.0),
            (27.0, 0.0),
            &[other],
            AREA,
            true,
        );
        assert_eq!(r.x, 38.0);
    }

    #[test]
    fn shift_disables_snapping() {
        let other = rect(50.0, 40.0, 30.0, 10.0);
        let r = move_rect(
            rect(10.0, 10.0, 20.0, 10.0),
            (37.5, 0.25),
            &[other],
            AREA,
            false,
        );
        assert_eq!((r.x, r.y), (47.5, 10.25));
        let r = resize_rect(
            rect(10.0, 10.0, 20.0, 10.0),
            Handle::E,
            (18.5, 0.0),
            &[other],
            AREA,
            false,
        );
        assert_eq!(r.w, 38.5);
    }

    #[test]
    fn move_stays_inside_the_widget() {
        let r = move_rect(
            rect(10.0, 10.0, 20.0, 10.0),
            (500.0, -50.0),
            &[],
            AREA,
            true,
        );
        assert_eq!((r.x, r.y), (180.0, 0.0));
        // Larger than the widget: pinned to the top-left corner.
        let r = move_rect(rect(0.0, 0.0, 300.0, 10.0), (5.0, 0.0), &[], AREA, false);
        assert_eq!(r.x, 0.0);
    }

    #[test]
    fn resize_moves_only_the_dragged_edges() {
        let start = rect(20.0, 20.0, 40.0, 20.0);
        let r = resize_rect(start, Handle::SE, (10.0, 6.0), &[], AREA, true);
        assert_eq!(r, rect(20.0, 20.0, 50.0, 26.0));
        let r = resize_rect(start, Handle::NW, (-4.0, -6.0), &[], AREA, true);
        assert_eq!(r, rect(16.0, 14.0, 44.0, 26.0));
        let r = resize_rect(start, Handle::N, (30.0, -2.0), &[], AREA, true);
        assert_eq!(r, rect(20.0, 18.0, 40.0, 22.0));
        let r = resize_rect(start, Handle::W, (3.1, 30.0), &[], AREA, true);
        assert_eq!(r, rect(24.0, 20.0, 36.0, 20.0));
    }

    #[test]
    fn resize_keeps_the_minimum_size() {
        let start = rect(20.0, 20.0, 40.0, 20.0);
        // Dragging the right edge past the left one.
        let r = resize_rect(start, Handle::E, (-100.0, 0.0), &[], AREA, true);
        assert_eq!((r.x, r.w), (20.0, MIN_SIZE));
        // Dragging the top edge below the bottom one.
        let r = resize_rect(start, Handle::N, (0.0, 100.0), &[], AREA, false);
        assert_eq!((r.y, r.h), (40.0 - MIN_SIZE, MIN_SIZE));
    }

    #[test]
    fn resize_is_clamped_inside_the_widget() {
        let start = rect(20.0, 20.0, 40.0, 20.0);
        let r = resize_rect(start, Handle::SE, (500.0, 500.0), &[], AREA, true);
        assert_eq!(r, rect(20.0, 20.0, 180.0, 80.0));
        let r = resize_rect(start, Handle::NW, (-500.0, -500.0), &[], AREA, true);
        assert_eq!(r, rect(0.0, 0.0, 60.0, 40.0));
        // An element thinner than the minimum at the edge stays inside.
        let r = resize_rect(
            rect(0.0, 0.0, 2.0, 2.0),
            Handle::W,
            (5.0, 0.0),
            &[],
            AREA,
            false,
        );
        assert_eq!((r.x, r.w), (0.0, 2.0));
    }

    #[test]
    fn resize_snaps_edges_to_other_elements() {
        let other = rect(100.0, 0.0, 20.0, 20.0);
        let r = resize_rect(
            rect(20.0, 20.0, 40.0, 20.0),
            Handle::E,
            (37.6, 0.0),
            &[other],
            AREA,
            true,
        );
        // Right edge 97.6 snaps to the other's left edge at 100.
        assert_eq!(r.w, 80.0);
    }

    #[test]
    fn handles_sit_on_corners_and_edge_middles() {
        let r = rect(10.0, 20.0, 40.0, 20.0);
        assert_eq!(Handle::NW.point(r), (10.0, 20.0));
        assert_eq!(Handle::N.point(r), (30.0, 20.0));
        assert_eq!(Handle::SE.point(r), (50.0, 40.0));
        assert_eq!(Handle::W.point(r), (10.0, 30.0));
        assert_eq!(handle_at(r, (49.0, 39.0), 2.0), Some(Handle::SE));
        assert_eq!(handle_at(r, (30.5, 21.0), 2.0), Some(Handle::N));
        assert_eq!(handle_at(r, (30.0, 30.0), 2.0), None);
    }

    #[test]
    fn hit_test_finds_the_topmost() {
        let rects = [
            rect(0.0, 0.0, 100.0, 100.0),
            rect(10.0, 10.0, 20.0, 20.0),
            rect(50.0, 50.0, 10.0, 10.0),
        ];
        assert_eq!(hit_test(&rects, (15.0, 15.0)), Some(1));
        assert_eq!(hit_test(&rects, (55.0, 55.0)), Some(2));
        assert_eq!(hit_test(&rects, (80.0, 5.0)), Some(0));
        assert_eq!(hit_test(&rects, (150.0, 5.0)), None);
        assert_eq!(hit_test(&[], (0.0, 0.0)), None);
    }

    #[test]
    fn nudge_moves_by_whole_units_and_stays_inside() {
        let r = nudge(rect(10.5, 10.0, 20.0, 10.0), (1.0, 0.0), AREA);
        assert_eq!(r.x, 11.5);
        let r = nudge(rect(0.0, 0.0, 20.0, 10.0), (-10.0, -10.0), AREA);
        assert_eq!((r.x, r.y), (0.0, 0.0));
    }

    #[test]
    fn new_elements_go_to_a_free_spot() {
        // Empty widget: top-left corner.
        assert_eq!(
            free_spot((40.0, 20.0), &[], AREA),
            rect(0.0, 0.0, 40.0, 20.0)
        );
        // Next to the first element.
        let a = rect(0.0, 0.0, 50.0, 20.0);
        assert_eq!(
            free_spot((40.0, 20.0), &[a], AREA),
            rect(50.0, 0.0, 40.0, 20.0)
        );
        // The row is full: below it.
        let b = rect(50.0, 0.0, 150.0, 21.0);
        assert_eq!(
            free_spot((40.0, 20.0), &[a, b], AREA),
            rect(0.0, 20.0, 40.0, 20.0)
        );
        // Too big for the widget: shrunk to fit.
        assert_eq!(
            free_spot((500.0, 20.0), &[], AREA),
            rect(0.0, 0.0, 200.0, 20.0)
        );
        // No room at all: top-left corner.
        let full = rect(0.0, 0.0, 200.0, 100.0);
        assert_eq!(
            free_spot((40.0, 20.0), &[full], AREA),
            rect(0.0, 0.0, 40.0, 20.0)
        );
    }
}
