//! Background loading of a recording for the preview: opening the file,
//! decoding channels on demand, and taking in what the threads send back.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui;
use tl_analysis::{Channel, ChannelSource};
use tl_widgets::{Source, Widget};

use super::{Data, Loaded, Preview};
use crate::overlay_editor::recording_values::RecordingValues;

/// What the background threads send back.
pub(super) enum Msg {
    Opened {
        generation: u64,
        result: Result<Box<Opened>, String>,
    },
    Columns {
        generation: u64,
        names: Vec<String>,
        result: Result<Vec<Vec<f32>>, String>,
    },
}

/// A recording opened on a background thread.
pub(super) struct Opened {
    path: PathBuf,
    game: String,
    channels: Vec<Channel>,
    frame_t: Vec<f64>,
    source: ChannelSource,
    /// Channels decoded while opening, by name.
    columns: Vec<(String, Vec<f32>)>,
}

/// Opens `path` and decodes the channels `leaves` need in the same pass.
fn open_for_preview(path: &Path, leaves: &[Source]) -> Result<Opened, String> {
    let game = tl_games::game_of(path).map_err(|e| format!("{e:#}"))?;
    let mut preload: Vec<String> = Vec::new();
    for s in leaves {
        if let Some(n) = s.channel_name(game.id, &|c| game.decoder.common_channel(c))
            && !preload.iter().any(|p| p == n)
        {
            preload.push(n.to_string());
        }
    }
    let (rec, cols) = tl_games::open_recording(path, &preload).map_err(|e| format!("{e:#}"))?;
    let tl_analysis::Recording {
        channels,
        frame_t,
        source,
        ..
    } = rec;
    let columns = cols
        .into_iter()
        .filter_map(|(i, v)| Some((channels.get(i)?.name.clone(), v)))
        .collect();
    Ok(Opened {
        path: path.to_path_buf(),
        game: game.id.to_string(),
        channels,
        frame_t,
        source,
        columns,
    })
}

impl Preview {
    /// Handles what the background threads sent.
    pub(super) fn poll(&mut self, ctx: &egui::Context, widget: &Widget) -> Option<String> {
        let mut loaded = None;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Opened { generation, result } if generation == self.generation => {
                    self.loading = None;
                    match result {
                        Ok(o) => {
                            loaded = self.install(*o, widget);
                            self.request_missing(ctx);
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                Msg::Columns {
                    generation,
                    names,
                    result,
                } if generation == self.generation => {
                    let Some(rec) = &mut self.rec else { continue };
                    for n in &names {
                        rec.pending.remove(n);
                    }
                    match result {
                        Ok(cols) => {
                            for (n, v) in names.into_iter().zip(cols) {
                                if !rec.values.insert_column(n.clone(), v) {
                                    rec.failed.insert(n);
                                    self.error = Some(format!(
                                        "{} changed on disk; pick it again",
                                        rec.name
                                    ));
                                }
                            }
                        }
                        Err(e) => {
                            rec.failed.extend(names);
                            self.error = Some(e);
                        }
                    }
                }
                // Of a file picked before the current one.
                _ => {}
            }
        }
        loaded
    }

    /// Makes an opened recording the preview data.
    fn install(&mut self, o: Opened, widget: &Widget) -> Option<String> {
        let Some(game) = tl_games::get(&o.game) else {
            self.error = Some(format!("recordings of game '{}' are not supported", o.game));
            return None;
        };
        let mut values = RecordingValues::new(o.frame_t);
        let mut failed = HashSet::new();
        for (n, v) in o.columns {
            if !values.insert_column(n.clone(), v) {
                failed.insert(n);
            }
        }
        let name = o
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.cursor = values.span().0;
        let mut rec = Loaded {
            name,
            game,
            channels: o.channels,
            source: o.source,
            values,
            pending: HashSet::new(),
            failed,
        };
        rec.set_widget(widget);
        self.last_dir = o.path.parent().map(Path::to_path_buf);
        self.rec = Some(rec);
        self.data = Data::Recording;
        self.playing = false;
        self.last_tick = None;
        self.error = None;
        Some(game.id.to_string())
    }

    /// Starts decoding the channels the widget needs that are not decoded
    /// (and not being decoded) yet.
    pub(super) fn request_missing(&mut self, ctx: &egui::Context) {
        let Some(rec) = &mut self.rec else { return };
        let names: Vec<String> = rec
            .values
            .missing()
            .into_iter()
            .filter(|n| !rec.pending.contains(n) && !rec.failed.contains(n))
            .collect();
        if names.is_empty() {
            return;
        }
        let channels: Vec<Channel> = names
            .iter()
            .filter_map(|n| rec.channels.iter().find(|c| &c.name == n).cloned())
            .collect();
        if channels.len() != names.len() {
            return; // cannot happen: resolved names come from the channel list
        }
        rec.pending.extend(names.iter().cloned());
        let (src, tx, generation, ctx) = (
            rec.source.clone(),
            self.tx.clone(),
            self.generation,
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let result = src.load(&channels).map_err(|e| format!("{e:#}"));
            // The receiver is gone only when the editor closes.
            let _ = tx.send(Msg::Columns {
                generation,
                names,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// Opens `path` on a background thread.
    pub(super) fn load(&mut self, ctx: &egui::Context, path: PathBuf, widget: &Widget) {
        self.generation += 1;
        self.loading = Some(path.clone());
        self.error = None;
        let leaves = widget.compile().0.leaf_sources(widget);
        let (tx, generation, ctx) = (self.tx.clone(), self.generation, ctx.clone());
        std::thread::spawn(move || {
            let result = open_for_preview(&path, &leaves).map(Box::new);
            // The receiver is gone only when the editor closes.
            let _ = tx.send(Msg::Opened { generation, result });
            ctx.request_repaint();
        });
    }
}
