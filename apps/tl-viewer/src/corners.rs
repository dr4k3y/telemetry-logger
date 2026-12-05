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
                    let key = (s.open.rec.path.clone(), s.run.index);
                    if self.corners.as_ref().is_some_and(|c| c.key == key) {
                        None
                    } else {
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
            Some(range) => self.zoom_to = Some(range),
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

    /// Corner selector above the plots: ◀ and ▶ (also the arrow keys), a
    /// list of the corners and their number.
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
            if ui
                .add_enabled(prev.is_some(), egui::Button::new("◀"))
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
            if ui
                .add_enabled(next.is_some(), egui::Button::new("▶"))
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
    let turn = match c.turn {
        Turn::Left => 'L',
        Turn::Right => 'R',
    };
    format!("T{}  {turn} {:.0}°", c.number, c.angle_deg)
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
