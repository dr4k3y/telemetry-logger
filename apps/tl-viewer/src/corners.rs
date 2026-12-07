//! Corner by corner view. The corners are found on the reference run (see
//! [`delta_reference`]); the other runs line up with it by distance. A
//! selected corner zooms every plot to its range.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use tl_analysis::series::time_at_distance;
use tl_analysis::{Corner, Run, Turn, find_corners, run_path};

use crate::plots::delta_reference;
use crate::{Viewer, XAxis};

/// Corners of the reference run, kept until the reference changes.
pub(crate) struct CornerSet {
    /// Recording path and run index of the reference run.
    key: (PathBuf, usize),
    pub(crate) list: Arc<[Corner]>,
    /// Map positions of the reference run by run distance.
    pub(crate) path: Arc<(Vec<f64>, Vec<[f32; 2]>)>,
}

impl Viewer {
    /// Find the corners again when the reference run changes. Called once per frame.
    pub(crate) fn update_corners(&mut self) {
        // `None`: the cached corners still belong to the reference run.
        // `Some(None)`: no run is shown, so there are no corners.
        let found = {
            let runs = self.shown_runs();
            match delta_reference(&runs) {
                None => Some(None),
                Some(i) => {
                    let s = &runs[i];
                    // Compare the key in place; the path is cloned only for a new key.
                    let same = self
                        .corners
                        .as_ref()
                        .is_some_and(|c| c.key.0 == s.open.rec.path && c.key.1 == s.run.index);
                    if same {
                        None
                    } else {
                        let key = (s.open.rec.path.clone(), s.run.index);
                        let path = run_path(&s.open.rec, s.run);
                        let list = find_corners(&path.0, &path.1);
                        Some(Some(CornerSet {
                            key,
                            list: list.into(),
                            path: Arc::new(path),
                        }))
                    }
                }
            }
        };
        match found {
            None => {}
            Some(None) => self.corners = None,
            Some(Some(set)) => {
                self.corners = Some(set);
                self.selected_corner = None;
            }
        }
    }

    /// Select corner `index` (into the corner list) and zoom to it, or clear
    /// the selection (`None`) and show the whole run.
    pub(crate) fn select_corner(&mut self, index: Option<usize>) {
        self.selected_corner = index;
        match index.and_then(|i| self.corner_zoom(i)) {
            Some(range) => {
                self.zoom_to = Some(range);
                // On the time axis the playhead jumps to the corner, so it
                // can be played again and again.
                if self.settings.axis == XAxis::Time && self.playback.x.is_some() {
                    self.playback.x = Some(range.0);
                }
            }
            None => self.reset_view = true,
        }
    }

    /// Plot x range of corner `index` on the current axis.
    pub(crate) fn corner_zoom(&self, index: usize) -> Option<(f64, f64)> {
        let corner = self.corners.as_ref()?.list.get(index)?;
        let runs = self.shown_runs();
        let reference = &runs[delta_reference(&runs)?];
        corner_x_range(corner, reference.run, self.settings.axis)
    }

    /// Corner selector above the plots: previous and next arrow buttons (also
    /// the arrow keys), a list of the corners and their number.
    pub(crate) fn corner_bar(&mut self, ui: &mut egui::Ui) {
        let list = self
            .corners
            .as_ref()
            .map(|c| c.list.clone())
            .filter(|l| !l.is_empty());
        let mut choice = self.selected_corner;
        ui.horizontal(|ui| {
            ui.label("Corner:");
            let Some(list) = list else {
                ui.weak("No corners found");
                return;
            };
            let len = list.len();
            let (prev, next) = (
                step_corner(choice, len, false),
                step_corner(choice, len, true),
            );
            if arrow_button(ui, prev.is_some(), true)
                .on_hover_text("Previous corner (Left arrow)")
                .clicked()
            {
                choice = prev;
            }
            let text = choice
                .and_then(|i| list.get(i))
                .map_or_else(|| "Whole run".to_string(), corner_label);
            egui::ComboBox::from_id_salt("corner")
                .selected_text(text)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut choice, None, "Whole run");
                    for (i, c) in list.iter().enumerate() {
                        ui.selectable_value(&mut choice, Some(i), corner_label(c));
                    }
                })
                .response
                .on_hover_text(
                    "Corners are found on the reference run: the fastest finished shown run, else the first shown run.",
                );
            if arrow_button(ui, next.is_some(), false)
                .on_hover_text("Next corner (Right arrow)")
                .clicked()
            {
                choice = next;
            }
            ui.weak(format!("{len} corners"));
        });
        if choice != self.selected_corner {
            self.select_corner(choice);
        }
    }
}

/// Plot x range of `corner` on `axis`, measured on the reference run. The
/// distance axis gives the corner segment; the time axis gives the times at
/// its ends.
pub(crate) fn corner_x_range(corner: &Corner, reference: &Run, axis: XAxis) -> Option<(f64, f64)> {
    match axis {
        XAxis::Distance => Some((corner.start, corner.end)),
        XAxis::Time => Some((
            time_at_distance(&reference.x_dist, &reference.x_time, corner.start)?,
            time_at_distance(&reference.x_dist, &reference.x_time, corner.end)?,
        )),
    }
}

/// Corner to select when stepping one corner from `selected` (an index into
/// the list of `len` corners). From no selection, forward gives the first
/// corner and back the last. `None` at either end.
pub(crate) fn step_corner(selected: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    match (selected, forward) {
        _ if len == 0 => None,
        (None, true) => Some(0),
        (None, false) => Some(len - 1),
        (Some(i), true) => (i + 1 < len).then_some(i + 1),
        (Some(i), false) => i.checked_sub(1),
    }
}

/// Label of a corner in the selector, e.g. `T3  L 85°`.
pub(crate) fn corner_label(c: &Corner) -> String {
    format!("T{}  {}", c.number, turn_angle(c))
}

/// A square button with a filled triangle pointing left or right. The
/// default fonts have no arrow glyphs, so the triangle is painted instead.
/// A disabled button is drawn faded.
pub(crate) fn arrow_button(ui: &mut egui::Ui, enabled: bool, left: bool) -> egui::Response {
    let side = ui.spacing().interact_size.y;
    let response = ui.add_enabled(
        enabled,
        egui::Button::new("").min_size(egui::vec2(side, side)),
    );
    let colour = if enabled {
        ui.style().interact(&response).fg_stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    ui.painter().add(egui::Shape::convex_polygon(
        triangle_points(response.rect, left).to_vec(),
        colour,
        egui::Stroke::NONE,
    ));
    response
}

/// Corners of a triangle inside `rect`, centred on it, pointing left or
/// right. The tip is on the middle line and the base is on the far side.
pub(crate) fn triangle_points(rect: egui::Rect, left: bool) -> [egui::Pos2; 3] {
    let c = rect.center();
    let half_w = rect.width() * 0.2;
    let half_h = rect.height() * 0.3;
    // `dir` is the direction from the base to the tip.
    let dir = if left { -1.0 } else { 1.0 };
    let tip = egui::pos2(c.x + dir * half_w, c.y);
    let base_x = c.x - dir * half_w;
    [
        tip,
        egui::pos2(base_x, c.y - half_h),
        egui::pos2(base_x, c.y + half_h),
    ]
}

/// Colour of a corner time that is slower than the reference.
const LOSS: egui::Color32 = egui::Color32::from_rgb(0xe8, 0x4a, 0x5f);
/// Colour of a corner time that is faster than the reference.
const GAIN: egui::Color32 = egui::Color32::from_rgb(0x3c, 0xc8, 0x6e);

/// Time through each corner on each run: `result[corner][run]`, in the order
/// of `corners` and `runs`. `None` where the run does not reach the corner.
pub(crate) fn corner_times(corners: &[Corner], runs: &[&Run]) -> Vec<Vec<Option<f64>>> {
    corners
        .iter()
        .map(|c| {
            runs.iter()
                .map(|r| tl_analysis::segment_time(&r.x_dist, &r.x_time, c.start, c.end))
                .collect()
        })
        .collect()
}

/// Corner times table for the info panel. Rows are corners, columns are the
/// shown runs. Returns the row the user clicked. Scrolls to the selected row
/// when the selection changes.
pub(crate) fn corner_times_table(
    ui: &mut egui::Ui,
    runs: &[crate::Shown<'_>],
    list: &[Corner],
    selected: Option<usize>,
) -> Option<usize> {
    let refs: Vec<&Run> = runs.iter().map(|s| s.run).collect();
    let times = corner_times(list, &refs);
    let reference = delta_reference(runs)?;
    let mut clicked = None;
    // The selection last scrolled to, kept in egui memory so the table
    // scrolls only when the selection changes.
    let memory = ui.scope_id().with("corner_times_scrolled");
    let last: Option<usize> = ui.data(|d| d.get_temp::<Option<usize>>(memory)).flatten();
    let changed = selected != last;
    egui::CollapsingHeader::new("Corner times")
        .default_open(true)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("corner_times")
                .max_height(300.0)
                .show(ui, |ui| {
                    egui::Grid::new("corner_times")
                        .striped(true)
                        .show(ui, |ui| {
                            ui.label("#");
                            ui.label("Turn");
                            for s in runs {
                                ui.colored_label(s.color, &s.name);
                            }
                            ui.end_row();
                            for (i, c) in list.iter().enumerate() {
                                let row = ui.selectable_label(
                                    selected == Some(i),
                                    format!("T{}", c.number),
                                );
                                if row.clicked() {
                                    clicked = Some(i);
                                }
                                if changed && selected == Some(i) {
                                    row.scroll_to_me(Some(egui::Align::Center));
                                }
                                ui.label(turn_angle(c));
                                let ref_time = times[i][reference];
                                for (j, time) in times[i].iter().enumerate() {
                                    time_cell(ui, *time, ref_time, j == reference);
                                }
                                ui.end_row();
                            }
                            if changed {
                                ui.data_mut(|d| d.insert_temp(memory, selected));
                            }
                        });
                });
        });
    clicked
}

/// One time in the corner times table. The reference shows its time. Other
/// runs show the difference to it, red for a loss and green for a gain, with
/// the absolute time on hover.
fn time_cell(ui: &mut egui::Ui, time: Option<f64>, reference: Option<f64>, is_reference: bool) {
    let Some(t) = time else {
        ui.label("-");
        return;
    };
    if is_reference {
        ui.label(egui::RichText::new(format!("{t:.2}")).monospace());
        return;
    }
    let Some(r) = reference else {
        ui.label("-");
        return;
    };
    let d = t - r;
    let colour = if d > 0.0 {
        LOSS
    } else if d < 0.0 {
        GAIN
    } else {
        ui.visuals().text_color()
    };
    ui.label(
        egui::RichText::new(format!("{d:+.2}"))
            .monospace()
            .color(colour),
    )
    .on_hover_text(format!("{t:.2} s"));
}

/// Turn and angle of a corner, e.g. `L 85°`.
fn turn_angle(c: &Corner) -> String {
    let turn = match c.turn {
        Turn::Left => 'L',
        Turn::Right => 'R',
    };
    format!("{turn} {:.0}°", c.angle_deg)
}

/// Where a corner sits on the plot x axis, for the markers.
pub(crate) struct CornerMark {
    pub(crate) number: usize,
    pub(crate) x_apex: f64,
    pub(crate) x_start: f64,
    pub(crate) x_end: f64,
}

/// Markers of `corners` on `axis`, measured on the reference run. A corner
/// whose distance does not convert to the axis (past the distance driven) is
/// left out.
pub(crate) fn corner_marks(corners: &[Corner], reference: &Run, axis: XAxis) -> Vec<CornerMark> {
    corners
        .iter()
        .filter_map(|c| {
            let (x_start, x_end) = corner_x_range(c, reference, axis)?;
            let x_apex = match axis {
                XAxis::Distance => c.apex,
                XAxis::Time => time_at_distance(&reference.x_dist, &reference.x_time, c.apex)?,
            };
            Some(CornerMark {
                number: c.number,
                x_apex,
                x_start,
                x_end,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::util::run;

    fn rect() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(20.0, 40.0))
    }

    #[test]
    fn triangle_tip_points_the_way() {
        let [tip, a, b] = triangle_points(rect(), true);
        assert!(tip.x < a.x && tip.x < b.x);
        assert_eq!(a.x, b.x);
        let [tip, a, b] = triangle_points(rect(), false);
        assert!(tip.x > a.x && tip.x > b.x);
        assert_eq!(a.x, b.x);
    }

    #[test]
    fn triangle_points_are_inside_and_centred() {
        let r = rect();
        for left in [true, false] {
            let pts = triangle_points(r, left);
            for p in pts {
                assert!(r.contains(p), "{p:?} outside the rect");
            }
            let min_x = pts.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
            let max_x = pts.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
            let min_y = pts.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
            let max_y = pts.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
            assert!(((min_x + max_x) / 2.0 - r.center().x).abs() < 1e-4);
            assert!(((min_y + max_y) / 2.0 - r.center().y).abs() < 1e-4);
        }
    }

    #[test]
    fn corner_ranges_follow_the_axis() {
        // The helper run has 10 m and 1 s per sample: time is distance / 10.
        let r = run(0, 0..11, true, 0.0);
        let c = Corner {
            number: 3,
            turn: Turn::Left,
            angle_deg: 85.4,
            entry: 30.0,
            apex: 50.0,
            exit: 70.0,
            start: 25.0,
            end: 75.0,
            apex_pos: [0.0, 0.0],
        };
        assert_eq!(corner_x_range(&c, &r, XAxis::Distance), Some((25.0, 75.0)));
        assert_eq!(corner_x_range(&c, &r, XAxis::Time), Some((2.5, 7.5)));
        // The corner ends past the distance driven: no time range.
        let late = Corner {
            end: 150.0,
            ..c.clone()
        };
        assert_eq!(corner_x_range(&late, &r, XAxis::Time), None);
        assert_eq!(corner_label(&c), "T3  L 85°");
    }

    #[test]
    fn corner_steps_stop_at_both_ends() {
        assert_eq!(step_corner(None, 0, true), None);
        assert_eq!(step_corner(Some(0), 0, false), None);
        assert_eq!(step_corner(None, 3, true), Some(0));
        assert_eq!(step_corner(None, 3, false), Some(2));
        assert_eq!(step_corner(Some(1), 3, true), Some(2));
        assert_eq!(step_corner(Some(1), 3, false), Some(0));
        assert_eq!(step_corner(Some(2), 3, true), None);
        assert_eq!(step_corner(Some(0), 3, false), None);
    }

    #[test]
    fn corner_times_per_run_and_missing_corner() {
        // Reference: 10 m and 1 s per sample. The slow run takes 1.5 s per sample.
        let fast = run(0, 0..31, true, 0.0);
        let mut slow = run(1, 0..31, true, 0.0);
        slow.x_time = Arc::from((0..31).map(|i| 1.5 * i as f64).collect::<Vec<_>>());
        // This run stops at 70 m, before the corner ends.
        let short = run(2, 0..8, false, 0.0);
        let c = Corner {
            number: 1,
            turn: Turn::Right,
            angle_deg: 90.0,
            entry: 100.0,
            apex: 110.0,
            exit: 120.0,
            start: 50.0,
            end: 150.0,
            apex_pos: [0.0, 0.0],
        };
        let times = corner_times(std::slice::from_ref(&c), &[&fast, &slow, &short]);
        let rounded: Vec<Vec<Option<i64>>> = times
            .iter()
            .map(|row| {
                row.iter()
                    .map(|t| t.map(|t| (t * 1000.0).round() as i64))
                    .collect()
            })
            .collect();
        assert_eq!(rounded, vec![vec![Some(10_000), Some(15_000), None]]);
        assert!(corner_times(&[], &[&fast]).is_empty());
    }

    #[test]
    fn corner_marks_follow_the_axis() {
        // The helper run: time is distance / 10. Its distance ends at 100 m.
        let r = run(0, 0..11, true, 0.0);
        let c = Corner {
            number: 3,
            turn: Turn::Left,
            angle_deg: 85.4,
            entry: 30.0,
            apex: 50.0,
            exit: 70.0,
            start: 25.0,
            end: 75.0,
            apex_pos: [0.0, 0.0],
        };
        // The second corner ends past the distance driven: no mark.
        let late = Corner {
            number: 4,
            apex: 60.0,
            end: 150.0,
            ..c.clone()
        };
        let m = corner_marks(&[c.clone(), late], &r, XAxis::Time);
        assert_eq!(m.len(), 1);
        assert_eq!(
            (m[0].number, m[0].x_apex, m[0].x_start, m[0].x_end),
            (3, 5.0, 2.5, 7.5)
        );
        let m = corner_marks(&[c], &r, XAxis::Distance);
        assert_eq!((m[0].x_apex, m[0].x_start, m[0].x_end), (50.0, 25.0, 75.0));
    }
}
