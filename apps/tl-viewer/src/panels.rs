//! Top bar, recordings/runs/channels list and the info panel.

use eframe::egui::{self, Color32, RichText};
use tl_analysis::Channel;

use crate::labels::{channel_label, fastest_run, file_letter, file_name, run_label, run_name};
use crate::map::{map_plot, zoom_map_plot};
use crate::plots::frame_at;
use crate::{FASTEST, Shown, UNFINISHED, Viewer, XAxis, files, run_color, update};

impl Viewer {
    pub(crate) fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button("Settings")
                .on_hover_text(
                    "Logger settings: recordings folder, file names, automatic recording, in-game overlay",
                )
                .clicked()
            {
                self.settings_window.open();
            }
            if ui.button("Open file...").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .add_filter("Telemetry recording", &["tlr"])
                    .set_directory(self.settings.folder.clone().unwrap_or_default())
                    .pick_file()
            {
                self.open_file(ui.ctx(), p, false);
            }
            if ui
                .add_enabled(!self.opens.is_empty(), egui::Button::new("Compare file..."))
                .on_hover_text("Add runs from other recordings of the same stage")
                .clicked()
                && let Some(ps) = rfd::FileDialog::new()
                    .add_filter("Telemetry recording", &["tlr"])
                    .set_directory(self.settings.folder.clone().unwrap_or_default())
                    .pick_files()
            {
                for p in ps {
                    self.open_file(ui.ctx(), p, true);
                }
            }
            ui.separator();
            ui.label("X axis:");
            let before = self.settings.axis;
            ui.radio_value(&mut self.settings.axis, XAxis::Distance, "Distance");
            ui.radio_value(&mut self.settings.axis, XAxis::Time, "Time");
            if self.settings.axis != before {
                // With a corner selected, stay on it on the new axis.
                match self.selected_corner.and_then(|i| self.corner_zoom(i)) {
                    Some(range) => self.zoom_to = Some(range),
                    None => self.reset_view = true,
                }
                self.view_x = None;
                self.hover_x = None;
            }
            ui.separator();
            ui.checkbox(&mut self.settings.show_map, "Map");
            ui.separator();
            if let Some((p, ..)) = self.loading.first() {
                ui.spinner();
                ui.label(format!("Loading {}", file_name(p)));
            } else if let [o] = self.opens.as_slice() {
                ui.label(RichText::new(format!("{}  |  {}", o.rec.car(), o.rec.track())).strong());
                ui.label(format!(
                    "{}  ({:.0} s)",
                    file_name(&o.rec.path),
                    o.rec.duration()
                ));
            } else if let Some(o) = self.opens.first() {
                ui.label(RichText::new(o.rec.track()).strong());
                ui.label(format!("{} recordings", self.opens.len()));
            }
            if self.opens.iter().any(|o| o.rec.damaged_tail.is_some()) {
                ui.colored_label(Color32::ORANGE, "a file was not closed cleanly");
            }
            if self.opens.iter().any(|o| !o.pending.is_empty()) {
                ui.spinner();
            }
            if let Some(e) = &self.error {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.version_button(ui);
            });
        });
    }

    /// Current version; "Update to <version>" when a newer release exists.
    pub(crate) fn version_button(&mut self, ui: &mut egui::Ui) {
        let current = format!("v{}", update::CURRENT);
        match self.updater.state() {
            update::State::Checking => {
                ui.add_enabled(false, egui::Button::new(current))
                    .on_disabled_hover_text("Checking for updates...");
            }
            update::State::UpToDate => {
                if ui
                    .button(current)
                    .on_hover_text("This is the latest version. Click to check again.")
                    .clicked()
                {
                    self.updater.check(ui.ctx());
                }
            }
            update::State::Failed(e) => {
                if ui
                    .button(RichText::new(current).color(Color32::ORANGE))
                    .on_hover_text(format!("{e}\nClick to check again."))
                    .clicked()
                {
                    self.updater.check(ui.ctx());
                }
            }
            update::State::Available(r) => {
                let text = RichText::new(format!("Update to {}", r.version))
                    .color(Color32::BLACK)
                    .strong();
                if ui
                    .add(egui::Button::new(text).fill(Color32::from_rgb(0x3c, 0xc8, 0x6e)))
                    .on_hover_text(format!(
                        "Download {} and install it (the viewer and the logger are closed and started again; settings and recordings are kept).\n{}",
                        r.asset, r.url
                    ))
                    .clicked()
                {
                    self.updater.install(ui.ctx(), r);
                }
            }
            update::State::Downloading(r) => {
                ui.add_enabled(
                    false,
                    egui::Button::new(format!("Downloading {}...", r.version)),
                );
                ui.spinner();
            }
            update::State::Installing => {
                ui.add_enabled(false, egui::Button::new("Installing..."));
            }
        }
    }

    pub(crate) fn side_panel(&mut self, ui: &mut egui::Ui) {
        self.recordings_list(ui);
        ui.separator();
        self.runs_list(ui);
        ui.separator();
        self.channels_tree(ui);
    }

    /// Folder buttons, game selector and the list of recordings.
    fn recordings_list(&mut self, ui: &mut egui::Ui) {
        ui.heading("Recordings");
        ui.horizontal(|ui| {
            if ui.button("Folder...").clicked()
                && let Some(dir) = rfd::FileDialog::new()
                    .set_directory(self.settings.folder.clone().unwrap_or_default())
                    .pick_folder()
            {
                self.set_folder(dir, ui.ctx());
            }
            if ui.button("Refresh").clicked() {
                self.refresh_files(ui.ctx());
            }
            if self.listing {
                ui.spinner();
                ui.label("Listing recordings...");
            }
        });
        if let Some(dir) = &self.settings.folder {
            ui.small(dir.display().to_string());
        }
        self.game_selector(ui);
        let filter = self.settings.game_filter.clone();
        let mut clicked = None;
        let mut reference = None;
        let stage = self.stage();
        let listed: Vec<&files::FileEntry> = self
            .files
            .iter()
            .filter(|f| files::matches_game(f, filter.as_deref()))
            .collect();
        if listed.is_empty() {
            ui.weak(match filter.as_deref() {
                Some(g) => format!("No {} recordings in this folder", tl_games::name(g)),
                None => "No .tlr files in this folder".to_string(),
            });
        } else {
            // Only the visible rows are laid out; every row has the same height.
            let row_height = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical()
                .id_salt("files")
                .max_height(220.0)
                .show_rows(ui, row_height, listed.len(), |ui, range| {
                    for &f in &listed[range] {
                        let current = self.opens.iter().any(|o| o.rec.path == f.path);
                        let same_stage = stage.is_some() && f.stage == stage;
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), row_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                // "+" adds the file to the comparison; only for the same stage.
                                let add = ui
                                    .add_enabled(
                                        same_stage && !current,
                                        egui::Button::new("+").small(),
                                    )
                                    .on_hover_text("Compare: add the runs of this recording")
                                    .on_disabled_hover_text(if current {
                                        "Already open"
                                    } else if stage.is_none() {
                                        "Open a recording first"
                                    } else {
                                        "Different stage: only runs of the same stage can be compared"
                                    });
                                if add.clicked() {
                                    clicked = Some((f.path.clone(), true));
                                }
                                let text = if stage.is_some() && !same_stage {
                                    RichText::new(&f.label).weak()
                                } else {
                                    RichText::new(&f.label)
                                };
                                let label = ui.selectable_label(current, text).on_hover_ui(|ui| {
                                    ui.label(format!(
                                        "{}\n{}",
                                        f.stage.as_deref().unwrap_or("unknown stage"),
                                        f.path.display()
                                    ));
                                });
                                if label.clicked() {
                                    clicked = Some((f.path.clone(), false));
                                }
                                label.context_menu(|ui| {
                                    if ui.button("Use as overlay reference").clicked() {
                                        reference = Some(f.path.clone());
                                        ui.close();
                                    }
                                });
                            },
                        );
                    }
                });
        }
        if let Some((p, add)) = clicked {
            self.open_file(ui.ctx(), p, add);
        }
        if let Some(p) = reference {
            self.settings_window.open_overlay_reference(p);
        }
    }

    /// Runs of the open recordings: check boxes, colours and the fastest run.
    fn runs_list(&mut self, ui: &mut egui::Ui) {
        let noun = self.run_noun;
        ui.heading(format!("{noun}s"));
        if self.opens.is_empty() {
            ui.weak("Open a recording");
        }
        let multi = self.opens.len() > 1;
        let fastest = fastest_run(&self.opens);
        let mut remove = None;
        let mut g = 0;
        for (fi, o) in self.opens.iter_mut().enumerate() {
            if multi {
                ui.horizontal(|ui| {
                    if ui
                        .small_button("x")
                        .on_hover_text("Remove from the comparison")
                        .clicked()
                    {
                        remove = Some(fi);
                    }
                    ui.label(RichText::new(format!("{}", file_letter(fi))).strong())
                        .on_hover_text(o.rec.path.display().to_string());
                    ui.label(format!("{}  {}", o.rec.car(), file_name(&o.rec.path)));
                });
            }
            for (i, run) in o.rec.runs.iter().enumerate() {
                let color = run_color(g);
                g += 1;
                ui.horizontal(|ui| {
                    if multi {
                        ui.add_space(12.0);
                    }
                    ui.checkbox(&mut o.shown[i], "");
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 2.0, color);
                    let text = RichText::new(run_label(&run_name(noun, fi, i, multi), run));
                    if fastest == Some((fi, i)) {
                        ui.label(text.color(FASTEST).strong())
                            .on_hover_text("Fastest complete run of all open recordings");
                    } else if run.finished {
                        ui.label(text)
                            .on_hover_text("Complete: from the start line to the finish line");
                    } else {
                        ui.label(text.color(UNFINISHED)).on_hover_text(
                            "Incomplete: restart, exit, out lap or the recording started late",
                        );
                    }
                });
            }
        }
        if let Some(fi) = remove {
            self.opens.remove(fi);
            self.reset_view = true;
            self.view_x = None;
        }
        if multi {
            ui.small(
                "Δt is measured against the fastest ticked finished run (or the first ticked run).",
            );
        } else if !self.opens.is_empty() {
            ui.small(
                "Use + next to a recording of the same stage to compare runs from several files.",
            );
        }
    }

    /// Channel filter and the channels, grouped by field.
    fn channels_tree(&mut self, ui: &mut egui::Ui) {
        ui.heading("Channels");
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("filter"));
        egui::ScrollArea::vertical()
            .id_salt("channels")
            .show(ui, |ui| {
                for (field, group) in group_channels(&self.catalog, &self.filter) {
                    // A field with one channel is shown without a header.
                    if let &[k] = group.as_slice()
                        && alone(&self.catalog, k)
                    {
                        channel_checkbox(ui, &mut self.channels, &self.catalog[k]);
                    } else {
                        egui::CollapsingHeader::new(field)
                            .id_salt(field)
                            .default_open(!self.filter.is_empty())
                            .show(ui, |ui| {
                                for k in group {
                                    channel_checkbox(ui, &mut self.channels, &self.catalog[k]);
                                }
                            });
                    }
                }
            });
    }

    /// One button per supported game (with its number of recordings) and
    /// "All": switches the list between games without changing folders.
    fn game_selector(&mut self, ui: &mut egui::Ui) {
        let count = |game: Option<&str>| {
            self.files
                .iter()
                .filter(|f| files::matches_game(f, game))
                .count()
        };
        let mut choice = self.settings.game_filter.clone();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut choice, None, format!("All ({})", count(None)))
                .on_hover_text("Recordings of every game");
            for g in tl_games::GAMES {
                ui.selectable_value(
                    &mut choice,
                    Some(g.id.to_string()),
                    format!("{} ({})", g.id.to_uppercase(), count(Some(g.id))),
                )
                .on_hover_text(g.name);
            }
        });
        self.settings.game_filter = choice;
    }

    /// Map and values at the cursor; a fixed panel so the plots never move.
    pub(crate) fn info_panel(&mut self, ui: &mut egui::Ui) {
        let axis = self.settings.axis;
        let runs = self.shown_runs();
        let (hover_x, view_x) = (self.hover_x, self.view_x);
        let corners = self.corners.as_ref();
        let list = corners.map(|c| c.list.clone());
        let selected = self.selected_corner;
        let mut clicked = None;
        egui::ScrollArea::vertical().id_salt("info").show(ui, |ui| {
            if self.settings.show_map {
                map_plot(ui, &runs, axis, hover_x, corners, selected);
                ui.add_space(4.0);
                zoom_map_plot(ui, &runs, axis, hover_x, view_x, corners, selected);
                ui.separator();
            }
            if let Some(list) = list.as_deref().filter(|l| !l.is_empty()) {
                clicked = crate::corners::corner_times_table(ui, &runs, list, selected);
                ui.separator();
            }
            values_or_help(ui, &runs, axis, hover_x, &self.channels, &self.catalog);
        });
        if let Some(i) = clicked {
            self.select_corner(Some(i));
        }
    }
}

/// Channels of `catalog` grouped by field, in catalog order. Each entry holds
/// the indices of the channels that match `filter` (case-insensitive; an
/// empty filter matches all). Fields without a match are left out.
pub(crate) fn group_channels(catalog: &[Channel], filter: &str) -> Vec<(&'static str, Vec<usize>)> {
    let filter = filter.to_lowercase();
    let mut groups = Vec::new();
    let mut i = 0;
    while i < catalog.len() {
        let field = catalog[i].group;
        let end = i + catalog[i..].iter().take_while(|c| c.group == field).count();
        let group: Vec<usize> = (i..end)
            .filter(|&k| filter.is_empty() || catalog[k].name.to_lowercase().contains(&filter))
            .collect();
        if !group.is_empty() {
            groups.push((field, group));
        }
        i = end;
    }
    groups
}

/// True if channel `k` is the only channel of its field in `catalog`.
pub(crate) fn alone(catalog: &[Channel], k: usize) -> bool {
    let field = catalog[k].group;
    let before = k > 0 && catalog[k - 1].group == field;
    let after = catalog.get(k + 1).is_some_and(|c| c.group == field);
    !before && !after
}

pub(crate) fn values_or_help(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    axis: XAxis,
    hover_x: Option<f64>,
    channels: &[String],
    catalog: &[Channel],
) {
    match hover_x {
        Some(x) => cursor_values(ui, runs, axis, x, channels, catalog),
        None => {
            ui.weak("Hover a plot to see values here.");
            ui.weak(
                "Drag to pan; hold the left button and scroll up/down (or Ctrl + wheel) to zoom; double click to reset.",
            );
        }
    }
}

pub(crate) fn channel_checkbox(ui: &mut egui::Ui, selected: &mut Vec<String>, ch: &Channel) {
    let mut on = selected.contains(&ch.name);
    if ui.checkbox(&mut on, channel_label(ch)).changed() {
        if on {
            selected.push(ch.name.clone());
        } else {
            selected.retain(|n| n != &ch.name);
        }
    }
}

/// Values of the selected channels at the cursor, one column per run.
pub(crate) fn cursor_values(
    ui: &mut egui::Ui,
    runs: &[Shown<'_>],
    axis: XAxis,
    x: f64,
    names: &[String],
    catalog: &[Channel],
) {
    let unit = match axis {
        XAxis::Time => "s",
        XAxis::Distance => "m",
    };
    egui::Grid::new("cursor").striped(true).show(ui, |ui| {
        ui.label(format!("at {x:.1} {unit}"));
        for s in runs {
            ui.colored_label(s.color, &s.name);
        }
        ui.end_row();
        for name in names {
            let Some(ci) = catalog.iter().position(|c| &c.name == name) else {
                continue;
            };
            ui.label(name);
            for s in runs {
                match (s.open.data.get(&ci), frame_at(s.run, axis, x)) {
                    (Some(values), Some(fi)) => ui.monospace(format!("{:>9.2}", values[fi])),
                    _ => ui.label("-"),
                };
            }
            ui.end_row();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::group_channels;
    use tl_analysis::{Channel, ValueKind};

    fn channel(group: &'static str, name: &str) -> Channel {
        Channel {
            page: "p",
            group,
            name: name.into(),
            offset: 0,
            kind: ValueKind::F32,
            unit: "",
            scale: 1.0,
            add: 0.0,
        }
    }

    #[test]
    fn channels_are_grouped_by_field_and_filtered() {
        let catalog = [
            channel("a", "x"),
            channel("b", "y1"),
            channel("b", "Y2"),
            channel("c", "Zed"),
        ];
        assert_eq!(
            group_channels(&catalog, ""),
            vec![("a", vec![0]), ("b", vec![1, 2]), ("c", vec![3])]
        );
        assert_eq!(group_channels(&catalog, "y"), vec![("b", vec![1, 2])]);
        // The name "Y2" matches a lower case filter and an upper case one.
        assert_eq!(group_channels(&catalog, "y2"), vec![("b", vec![2])]);
        assert_eq!(group_channels(&catalog, "Y2"), vec![("b", vec![2])]);
        assert_eq!(group_channels(&catalog, "zed"), vec![("c", vec![3])]);
        assert!(group_channels(&catalog, "nothing").is_empty());
    }
}
