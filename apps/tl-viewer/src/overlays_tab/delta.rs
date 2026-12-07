//! Time delta options of the Overlays tab: the reference recording, its
//! file and what the overlay shows.

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;

use eframe::egui::{self, RichText};
use tl_settings::overlay_config::{BAR_RANGE_S, DeltaOverlay, ReferenceMode};

use super::OverlaysTab;
use crate::theme;
use crate::ui_common::{form_grid, section};

impl OverlaysTab {
    /// Which recording the delta is compared with.
    pub(super) fn reference(
        &mut self,
        ui: &mut egui::Ui,
        d: &mut DeltaOverlay,
        recordings_dir: &Path,
    ) {
        section(ui, "Reference");
        ui.radio_value(
            &mut d.reference,
            ReferenceMode::Session,
            "Best run of the current session",
        );
        ui.radio_value(
            &mut d.reference,
            ReferenceMode::File,
            "Best run of a saved recording",
        );
        if d.reference == ReferenceMode::File {
            self.file_row(ui, d, recordings_dir);
        }
        ui.radio_value(
            &mut d.reference,
            ReferenceMode::Folder,
            "Fastest run of the stage among the recordings in the folder",
        );
        ui.label(
            RichText::new(
                "A recording is used only on its own stage or track. When you beat the \
                 reference, your new best run becomes the reference.",
            )
            .small()
            .color(theme::TEXT_MUTED),
        );
    }

    /// What the overlay shows: the bar, the times and the result.
    pub(super) fn show_options(ui: &mut egui::Ui, d: &mut DeltaOverlay) {
        section(ui, "Show");
        form_grid("overlay_show", crate::settings::LABEL_WIDTH).show(ui, |ui| {
            ui.checkbox(&mut d.look.show_bar, "Delta bar");
            ui.add_enabled(
                d.look.show_bar,
                egui::DragValue::new(&mut d.look.bar_range_s)
                    .range(BAR_RANGE_S)
                    .speed(0.05)
                    .prefix("± ")
                    .suffix(" s full scale"),
            );
            ui.end_row();
            ui.checkbox(&mut d.look.show_reference, "Reference time and source");
            ui.end_row();
            ui.checkbox(&mut d.look.show_predicted, "Predicted time");
            ui.end_row();
            ui.checkbox(&mut d.look.show_final, "Result at the finish");
            ui.end_row();
        });
    }

    fn file_row(&mut self, ui: &mut egui::Ui, d: &mut DeltaOverlay, recordings_dir: &Path) {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            let mut text = d
                .reference_file
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(300.0)
                        .hint_text("recording (.tlr)"),
                )
                .changed()
            {
                let t = text.trim();
                d.reference_file = (!t.is_empty()).then(|| PathBuf::from(t));
            }
            if ui.button("Browse...").clicked() {
                let start = d
                    .reference_file
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map_or_else(|| recordings_dir.to_path_buf(), Path::to_path_buf);
                if let Some(p) = crate::files::tlr_dialog(Some(start))
                    .set_title("Reference recording")
                    .pick_file()
                {
                    d.reference_file = Some(p);
                }
            }
        });
        if let Some(path) = &d.reference_file {
            let info = self.file_info(ui.ctx(), path);
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                ui.small(info);
            });
        }
    }

    /// Stage and best time of the reference recording (read in the background).
    fn file_info(&mut self, ctx: &egui::Context, path: &Path) -> String {
        if let Some((p, info)) = &self.file_info
            && p == path
        {
            return info.clone();
        }
        if let Some((p, rx)) = &self.file_rx
            && p == path
        {
            return match rx.try_recv() {
                Ok(info) => {
                    self.file_info = Some((path.to_path_buf(), info.clone()));
                    self.file_rx = None;
                    info
                }
                Err(_) => "Reading...".into(),
            };
        }
        let (tx, rx) = channel();
        let (p, ctx) = (path.to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(describe(&p));
            ctx.request_repaint();
        });
        self.file_rx = Some((path.to_path_buf(), rx));
        "Reading...".into()
    }
}

/// One line about a reference recording: stage and best finished run.
fn describe(path: &Path) -> String {
    match tl_games::open_recording(path, &[]) {
        Ok((rec, _)) => {
            let stage = rec.stage().unwrap_or_else(|| "unknown stage".into());
            match tl_live::best_finished_run(&rec) {
                Some(run) => format!(
                    "{stage}: best {:.3} s ({} {} of {})",
                    run.stage_time,
                    tl_games::get(rec.game())
                        .map_or("run", |g| g.decoder.run_noun())
                        .to_lowercase(),
                    run.index + 1,
                    rec.runs.len()
                ),
                None => format!("{stage}: no finished run, so the session's best is used"),
            }
        }
        Err(e) => format!("{e:#}"),
    }
}
