use super::*;
use crate::tests::util::run_headless;

const VIEW: (f64, f64, usize) = (0.0, 10.0, 100);

fn channel_key(run: usize) -> ChannelKey {
    (PathBuf::from("a.tlr"), run, 0, XAxis::Distance)
}

fn delta_key(run: usize) -> DeltaKey {
    (
        (PathBuf::from("ref.tlr"), 0),
        (PathBuf::from("a.tlr"), run),
        XAxis::Distance,
    )
}

fn points(y: f64) -> Vec<[f64; 2]> {
    vec![[0.0, y], [1.0, y + 1.0]]
}

#[test]
fn same_key_and_view_compute_once() {
    let mut cache = LineCache::default();
    let mut runs = 0;
    for _ in 0..3 {
        let pts = cache.channel_line(channel_key(0), VIEW, || {
            runs += 1;
            points(1.0)
        });
        assert_eq!(pts, points(1.0));
    }
    assert_eq!(runs, 1);
}

#[test]
fn view_change_computes_again() {
    let mut cache = LineCache::default();
    let mut runs = 0;
    cache.channel_line(channel_key(0), VIEW, || {
        runs += 1;
        points(1.0)
    });
    // A new x range, then a new bucket count, each gives a new line.
    let pts = cache.channel_line(channel_key(0), (0.0, 20.0, 100), || {
        runs += 1;
        points(2.0)
    });
    assert_eq!(pts, points(2.0));
    cache.channel_line(channel_key(0), (0.0, 20.0, 50), || {
        runs += 1;
        points(3.0)
    });
    assert_eq!(runs, 3);
}

#[test]
fn clear_computes_again() {
    let mut cache = LineCache::default();
    let mut runs = 0;
    cache.channel_line(channel_key(0), VIEW, || {
        runs += 1;
        points(1.0)
    });
    cache.delta_line(delta_key(1), || {
        runs += 1;
        points(1.0)
    });
    cache.clear();
    cache.channel_line(channel_key(0), VIEW, || {
        runs += 1;
        points(1.0)
    });
    cache.delta_line(delta_key(1), || {
        runs += 1;
        points(1.0)
    });
    assert_eq!(runs, 4);
}

#[test]
fn end_frame_drops_unused_lines() {
    let mut cache = LineCache::default();
    cache.channel_line(channel_key(0), VIEW, || points(1.0));
    cache.channel_line(channel_key(1), VIEW, || points(1.0));
    cache.delta_line(delta_key(0), || points(1.0));
    cache.delta_line(delta_key(1), || points(1.0));
    cache.end_frame();

    // Next frame: only run 0 and its delta are used.
    cache.channel_line(channel_key(0), VIEW, || points(1.0));
    cache.delta_line(delta_key(0), || points(1.0));
    cache.end_frame();
    assert_eq!(cache.channels.len(), 1);
    assert_eq!(cache.deltas.len(), 1);

    // The kept lines are not computed again; the dropped ones are.
    let mut runs = 0;
    cache.channel_line(channel_key(0), VIEW, || {
        runs += 1;
        points(1.0)
    });
    cache.channel_line(channel_key(1), VIEW, || {
        runs += 1;
        points(1.0)
    });
    cache.delta_line(delta_key(0), || {
        runs += 1;
        points(1.0)
    });
    cache.delta_line(delta_key(1), || {
        runs += 1;
        points(1.0)
    });
    assert_eq!(runs, 2);
}

#[test]
fn delta_range_is_the_y_range_of_its_points() {
    let mut cache = LineCache::default();
    let pts = vec![[0.0, 1.0], [1.0, -2.0], [2.0, 3.0]];
    let (_, range) = cache.delta_line(delta_key(0), || pts.clone());
    assert_eq!(range, Some((-2.0, 3.0)));
    let (_, range) = cache.delta_line(delta_key(1), Vec::new);
    assert_eq!(range, None);
}

#[test]
fn reserved_space_matches_a_drawn_plot() {
    let (mut drawn, mut reserved) = (0.0, 0.0);
    run_headless(|ui| {
        let top = ui.cursor().min.y;
        linked_plot("a", Id::unique("x-link"), false).show(ui, |_| ());
        drawn = ui.cursor().min.y - top;

        let top = ui.cursor().min.y;
        reserve_plot_space(ui);
        reserved = ui.cursor().min.y - top;
    });
    assert!(drawn > 0.0, "the plot moved the cursor by {drawn}");
    assert!(
        (drawn - reserved).abs() <= 0.5,
        "drawn {drawn} px, reserved {reserved} px"
    );
}

#[test]
fn plot_below_the_clip_rect_is_skipped() {
    let mut visible = None;
    run_headless(|ui| {
        // Clip rect: the top 50 px. The cursor ends up near y = 200.
        ui.set_clip_rect(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 50.0),
        ));
        ui.allocate_space(egui::vec2(800.0, 200.0));
        visible = Some(plot_visible(ui));
    });
    assert_eq!(visible, Some(false));
}

#[test]
fn plot_inside_the_clip_rect_is_drawn() {
    let mut visible = None;
    run_headless(|ui| {
        ui.set_clip_rect(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        ));
        ui.allocate_space(egui::vec2(800.0, 200.0));
        visible = Some(plot_visible(ui));
    });
    assert_eq!(visible, Some(true));
}

#[test]
fn plot_is_drawn_in_an_invisible_pass() {
    // Like a pass egui discards: outside the clip rect, but still drawn.
    let mut visible = None;
    run_headless(|ui| {
        ui.set_clip_rect(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 50.0),
        ));
        ui.allocate_space(egui::vec2(800.0, 200.0));
        ui.set_invisible();
        visible = Some(plot_visible(ui));
    });
    assert_eq!(visible, Some(true));
}

#[test]
fn plots_are_dropped_between_the_others() {
    // Three entries 100 points high.
    let slots = [(0.0, 100.0), (100.0, 200.0), (200.0, 300.0)];
    // The first one dropped low in the second: after it.
    assert_eq!(drop_index(&slots, 0, 160.0), 1);
    // Dropped above the middle of the second: stays first.
    assert_eq!(drop_index(&slots, 0, 140.0), 0);
    assert_eq!(drop_line_y(&slots, 0, 0), None);
    // The last one dropped at the top: first, the line above the first.
    assert_eq!(drop_index(&slots, 2, 10.0), 0);
    assert_eq!(drop_line_y(&slots, 2, 0), Some(0.0));
    // Below everything: last, the line under the last other entry.
    assert_eq!(drop_index(&slots, 0, 999.0), 2);
    assert_eq!(drop_line_y(&slots, 0, 2), Some(300.0));
}

#[test]
fn moving_a_plot_keeps_other_channels_in_place() {
    let mut channels: Vec<String> = ["a", "x", "b", "c"].map(String::from).to_vec();
    // "x" has no plot.
    let order = [0, 2, 3];
    move_plot(&mut channels, &order, 0, 2);
    assert_eq!(channels, ["b", "x", "c", "a"]);
    move_plot(&mut channels, &order, 2, 0);
    assert_eq!(channels, ["a", "x", "b", "c"]);
    move_plot(&mut channels, &order, 9, 0);
    assert_eq!(channels, ["a", "x", "b", "c"]);
}

#[test]
fn dragging_scrolls_only_near_the_edges() {
    assert_eq!(edge_scroll(500.0, 0.0, 1000.0), 0.0);
    assert!(edge_scroll(5.0, 0.0, 1000.0) > 0.0);
    assert!(edge_scroll(995.0, 0.0, 1000.0) < 0.0);
    assert!(edge_scroll(1.0, 0.0, 1000.0) > edge_scroll(30.0, 0.0, 1000.0));
}
