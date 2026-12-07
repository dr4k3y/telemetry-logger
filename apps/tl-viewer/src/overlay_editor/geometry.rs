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
mod tests;
