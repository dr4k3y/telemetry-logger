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
