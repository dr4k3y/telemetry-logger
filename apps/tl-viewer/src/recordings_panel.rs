//! The recordings side panel: the last sessions and the leaderboard of a
//! stage. Both lists open recordings; a leaderboard row opens its file with
//! that run ticked.
//!
//! The lists are tables drawn row by row: only the visible rows are laid out,
//! so a folder with hundreds of recordings costs no more than a few rows.

use std::path::PathBuf;

use eframe::egui::{self, Color32, Rect, RichText, Sense, TextStyle, TextWrapMode, WidgetText};
use serde::{Deserialize, Serialize};
use tl_analysis::stage_key_of;

use crate::Viewer;
use crate::files::{self, FileEntry};
use crate::labels::{file_name, format_clock, format_date, format_gap};
use crate::leaderboard::{self, BoardChoice, CarFilter, Row, session_row};
use crate::loading::RunPick;
use crate::summaries::Summary;

/// Which list the recordings panel shows.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum SideView {
    #[default]
    Sessions,
    Leaderboard,
}

/// Greatest height of a list.
const LIST_HEIGHT: f32 = 240.0;
/// Space left and right of the text in a cell.
const PAD: f32 = 3.0;
/// Width of the "+" column.
const PLUS_WIDTH: f32 = 20.0;
/// Narrowest width per share of the text columns before columns are hidden.
const MIN_SHARE: f32 = 70.0;

/// A leaderboard row with its texts, made when the leaderboard changes.
struct BoardLine {
    row: Row,
    place: String,
    time: String,
    gap: String,
    date: String,
}

/// The leaderboard of the chosen stage, kept until its inputs change.
#[derive(Default)]
pub(crate) struct BoardCache {
    /// `summary_gen`, game and choice the lists were made for.
    key: Option<(u64, &'static str, BoardChoice)>,
    /// Tracks of the game with their recording counts.
    tracks: Vec<(String, usize)>,
    /// Cars recorded on the chosen track.
    cars: Vec<String>,
    lines: Vec<BoardLine>,
}

impl BoardCache {
    /// Whether the lists were made for these inputs.
    fn is_for(&self, summary_gen: u64, game: &str, choice: &BoardChoice) -> bool {
        self.key.as_ref().is_some_and(|(g, gm, c)| {
            *g == summary_gen && *gm == game && c.track == choice.track && c.filter == choice.filter
        })
    }
}

/// What a click in the panel asks for; done after the panel is drawn.
enum Action {
    Open {
        path: PathBuf,
        add: bool,
        pick: Option<RunPick>,
    },
    Reference(PathBuf),
}

/// How wide a table column is.
#[derive(Clone, Copy, Debug)]
enum Width {
    /// Fixed width in points.
    Px(f32),
    /// A share of the width the fixed columns leave.
    Share(f32),
}

#[derive(Clone, Copy, Debug)]
struct Column<'a> {
    title: &'a str,
    width: Width,
    /// Right-aligned (numbers).
    right: bool,
    /// When the panel is narrow, the column with the highest number is
    /// hidden first. 0: never hidden.
    drop: u8,
}

/// Left edge and width of each column across `total` points; `None` for a
/// column hidden because the panel is too narrow.
fn spans<const N: usize>(cols: &[Column<'_>; N], total: f32) -> [Option<(f32, f32)>; N] {
    let mut shown = [true; N];
    let sums = |shown: &[bool; N]| {
        let (mut fixed, mut shares) = (0.0, 0.0);
        for (c, _) in cols.iter().zip(shown).filter(|(_, s)| **s) {
            match c.width {
                Width::Px(w) => fixed += w,
                Width::Share(s) => shares += s,
            }
        }
        (fixed, shares)
    };
    loop {
        let (fixed, shares) = sums(&shown);
        if total - fixed >= shares * MIN_SHARE {
            break;
        }
        let hide = (0..N)
            .filter(|&i| shown[i] && cols[i].drop > 0)
            .max_by_key(|&i| cols[i].drop);
        match hide {
            Some(i) => shown[i] = false,
            None => break,
        }
    }
    let (fixed, shares) = sums(&shown);
    let rest = (total - fixed).max(0.0);
    let mut out = [None; N];
    let mut x = 0.0;
    for i in 0..N {
        if shown[i] {
            let w = match cols[i].width {
                Width::Px(w) => w,
                Width::Share(s) => rest * s / shares.max(f32::EPSILON),
            };
            out[i] = Some((x, w));
            x += w;
        }
    }
    out
}

/// Width of a cell that fits the widest of `texts`.
fn fit<'a>(ui: &egui::Ui, texts: impl IntoIterator<Item = &'a str>) -> Width {
    let widest = texts
        .into_iter()
        .map(|t| {
            WidgetText::from(t)
                .into_galley(
                    ui,
                    Some(TextWrapMode::Extend),
                    f32::INFINITY,
                    TextStyle::Body,
                )
                .size()
                .x
        })
        .fold(0.0, f32::max);
    Width::Px(widest + 2.0 * PAD)
}

/// Draws `text` in the cell `span` of the row `row`, cut with "…" when too long.
fn cell(
    ui: &egui::Ui,
    row: Rect,
    span: (f32, f32),
    text: impl Into<WidgetText>,
    right: bool,
    color: Color32,
) {
    let width = (span.1 - 2.0 * PAD).max(0.0);
    let galley = text
        .into()
        .into_galley(ui, Some(TextWrapMode::Truncate), width, TextStyle::Body);
    let x = if right {
        row.left() + span.0 + span.1 - PAD - galley.size().x
    } else {
        row.left() + span.0 + PAD
    };
    let pos = egui::pos2(x, row.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, color);
}

/// The column titles, above the list.
fn header<const N: usize>(
    ui: &mut egui::Ui,
    cols: &[Column<'_>; N],
    spans: &[Option<(f32, f32)>; N],
) {
    let height = ui.spacing().interact_size.y;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
    let color = ui.visuals().strong_text_color();
    for (c, span) in cols.iter().zip(spans) {
        if let Some(span) = *span {
            cell(
                ui,
                rect,
                span,
                RichText::new(c.title).strong(),
                c.right,
                color,
            );
        }
    }
}

/// How a row looks.
#[derive(Clone, Copy)]
struct Look {
    striped: bool,
    /// Its recording is open.
    current: bool,
    /// Drawn weak (another stage than the open one).
    weak: bool,
}

/// Allocates one row of `height`, paints its background and `cells` (one
/// per column; the first column is left for the "+" button). Returns the
/// row's area and response.
fn table_row<const N: usize>(
    ui: &mut egui::Ui,
    cols: &[Column<'_>; N],
    spans: &[Option<(f32, f32)>; N],
    height: f32,
    look: Look,
    cells: [&str; N],
) -> (Rect, egui::Response) {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let fill = if look.current {
            Some(v.selection.bg_fill)
        } else if resp.hovered() {
            Some(v.widgets.hovered.weak_bg_fill)
        } else if look.striped {
            Some(v.faint_bg_color)
        } else {
            None
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(rect, 2.0, fill);
        }
        let color = if look.current {
            v.selection.stroke.color
        } else if look.weak {
            v.weak_text_color()
        } else {
            v.text_color()
        };
        for ((c, span), text) in cols.iter().zip(spans).zip(cells).skip(1) {
            if let Some(span) = *span {
                cell(ui, rect, span, text, c.right, color);
            }
        }
    }
    (rect, resp)
}

/// The "+" button in the first cell of `row`. Returns true when clicked.
fn plus_button(
    ui: &mut egui::Ui,
    row: Rect,
    span: Option<(f32, f32)>,
    enabled: Result<(), &str>,
) -> bool {
    let Some((x, w)) = span else { return false };
    let rect = Rect::from_center_size(
        egui::pos2(row.left() + x + w / 2.0, row.center().y),
        egui::vec2(w - 2.0, row.height() - 2.0),
    );
    // A child ui: the button takes no space from the rows.
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(
        egui::Layout::centered_and_justified(egui::Direction::TopDown),
    ));
    let resp = child.add_enabled(enabled.is_ok(), egui::Button::new("+").small());
    let resp = match enabled {
        Ok(()) => resp.on_hover_text("Compare: add to the open recordings"),
        Err(why) => resp.on_disabled_hover_text(why),
    };
    resp.clicked()
}

/// Why "+" cannot add a recording of `row_stage` to the open recordings
/// of `open_stage`.
fn can_add(open_stage: Option<&str>, row_stage: Option<&str>) -> Result<(), &'static str> {
    match open_stage {
        None => Err("Open a recording first"),
        Some(s) if Some(s) == row_stage => Ok(()),
        Some(_) => Err("Different stage: only runs of the same stage can be compared"),
    }
}

/// What a game calls the place a leaderboard is for: "Track" in a game of
/// laps, "Stage" otherwise.
fn place_noun(game: &str) -> &'static str {
    match tl_games::get(game).map(|g| g.decoder.run_noun()) {
        Some("Lap") => "Track",
        _ => "Stage",
    }
}

/// What a game calls a run ("Run", "Lap").
fn run_noun(game: Option<&str>) -> &'static str {
    game.and_then(tl_games::get)
        .map_or("Run", |g| g.decoder.run_noun())
}

/// "2 of 5 runs finished", or how far the summary got.
fn runs_text(summary: Option<&Summary>, noun: &str) -> String {
    match summary {
        None => "Reading run times…".to_string(),
        Some(Err(e)) => format!("Run times could not be read: {e}"),
        Some(Ok(s)) => format!(
            "{} of {} {}s finished",
            s.finished.len(),
            s.run_count,
            noun.to_lowercase()
        ),
    }
}

impl Viewer {
    /// Heading, folder, the two views and what was clicked in them.
    pub(crate) fn recordings_panel(&mut self, ui: &mut egui::Ui) {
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
        ui.horizontal(|ui| {
            let view = &mut self.settings.side_view;
            ui.selectable_value(
                view,
                SideView::Sessions,
                RichText::new("Last sessions").strong(),
            )
            .on_hover_text("Recordings, newest first");
            ui.selectable_value(
                view,
                SideView::Leaderboard,
                RichText::new("Leaderboard").strong(),
            )
            .on_hover_text("The best time of each car on a stage");
        });
        let (done, total) = self.summary_progress;
        if done < total {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Reading run times: {done}/{total}"));
            });
        }
        let action = match self.settings.side_view {
            SideView::Sessions => self.sessions(ui),
            SideView::Leaderboard => self.leaderboard(ui),
        };
        match action {
            Some(Action::Open { path, add, pick }) => self.open_file_at(ui.ctx(), path, add, pick),
            Some(Action::Reference(p)) => self.settings_window.open_overlay_reference(p),
            None => {}
        }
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

    /// The recordings of the chosen game, newest first, one row per session.
    fn sessions(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        self.game_selector(ui);
        let filter = self.settings.game_filter.as_deref();
        let listed: Vec<&FileEntry> = self
            .files
            .iter()
            .filter(|f| files::matches_game(f, filter))
            .collect();
        if listed.is_empty() {
            ui.weak(match filter {
                Some(g) => format!("No {} recordings in this folder", tl_games::name(g)),
                None => "No .tlr files in this folder".to_string(),
            });
            return None;
        }
        let classes: Vec<&str> = match filter {
            Some(g) => tl_games::car_classes(g).to_vec(),
            None => tl_games::GAMES
                .iter()
                .flat_map(|g| tl_games::car_classes(g.id))
                .copied()
                .collect(),
        };
        let cols = [
            Column {
                title: "",
                width: Width::Px(PLUS_WIDTH),
                right: false,
                drop: 0,
            },
            Column {
                title: filter.map_or("Stage/Track", place_noun),
                width: Width::Share(1.2),
                right: false,
                drop: 0,
            },
            Column {
                title: "Car",
                width: Width::Share(1.0),
                right: false,
                drop: 0,
            },
            Column {
                title: "Class",
                width: fit(ui, classes.iter().copied().chain(["Class"])),
                right: false,
                drop: 3,
            },
            Column {
                title: "Date",
                width: fit(ui, ["0000-00-00 00:00"]),
                right: false,
                drop: 1,
            },
            Column {
                title: "Best",
                width: fit(ui, ["00:00.000", "Best"]),
                right: true,
                drop: 2,
            },
        ];
        let spans = spans(&cols, ui.available_width());
        header(ui, &cols, &spans);
        let open_stage = self.stage();
        let offset = self.utc_offset_s;
        let mut action = None;
        let height = ui.spacing().interact_size.y;
        ui.scope(|ui| {
            // Rows touch, so the stripes read as one table.
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt("sessions")
                .max_height(LIST_HEIGHT)
                .auto_shrink([false, true])
                .show_rows(ui, height, listed.len(), |ui, range| {
                    for i in range {
                        let f = listed[i];
                        let summary = self.summaries.get(&f.path);
                        let row = session_row(
                            Some(&f.track),
                            Some(&f.car),
                            Some(f.start_unix_ms),
                            summary,
                            offset,
                        );
                        let current = self.opens.iter().any(|o| o.rec.path == f.path);
                        let look = Look {
                            striped: i % 2 == 1,
                            current,
                            weak: open_stage.is_some() && f.stage != open_stage,
                        };
                        let cells = ["", &row.stage, &row.car, &row.class, &row.date, &row.best];
                        let (rect, resp) = table_row(ui, &cols, &spans, height, look, cells);
                        let addable = if current {
                            Err("Already open")
                        } else {
                            can_add(open_stage.as_deref(), f.stage.as_deref())
                        };
                        if plus_button(ui, rect, spans[0], addable) {
                            action = Some(Action::Open {
                                path: f.path.clone(),
                                add: true,
                                pick: None,
                            });
                        }
                        let resp = resp.on_hover_ui(|ui| {
                            ui.label(RichText::new(file_name(&f.path)).strong());
                            ui.label(f.path.display().to_string());
                            ui.label(format!("{}  |  {:.0} MB", row.date, f.size as f64 / 1e6));
                            ui.label(runs_text(summary, run_noun(f.game.as_deref())));
                        });
                        if resp.clicked() {
                            action = Some(Action::Open {
                                path: f.path.clone(),
                                add: false,
                                pick: None,
                            });
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Use as overlay reference").clicked() {
                                action = Some(Action::Reference(f.path.clone()));
                                ui.close();
                            }
                        });
                    }
                });
        });
        action
    }

    /// Game of the leaderboard: the one chosen, else the open one, else the
    /// one listed, else the first game.
    fn board_game(&self) -> &'static str {
        [
            self.settings.board_game.as_deref(),
            self.game.as_deref(),
            self.settings.game_filter.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find_map(tl_games::get)
        .map_or(tl_games::GAMES[0].id, |g| g.id)
    }

    /// Make the leaderboard lists again when the summaries, the game or the
    /// choice changed.
    fn refresh_board(&mut self, game: &'static str, choice: &BoardChoice) {
        if self.board.is_for(self.summary_gen, game, choice) {
            return;
        }
        let tracks = leaderboard::tracks(
            self.files
                .iter()
                .filter_map(|f| Some((f.game.as_deref()?, f.track.as_str()))),
            game,
        );
        let ok = || {
            self.summaries
                .iter()
                .filter_map(|(p, s)| Some((p.as_path(), s.as_ref().ok()?)))
        };
        let (cars, rows) = match &choice.track {
            Some(t) => (
                leaderboard::cars(ok().map(|(_, s)| s), game, t),
                leaderboard::rows(ok(), game, t, &choice.filter),
            ),
            None => (Vec::new(), Vec::new()),
        };
        let offset = self.utc_offset_s;
        let lines = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| BoardLine {
                place: (i + 1).to_string(),
                time: format_clock(row.time),
                gap: if i == 0 {
                    String::new()
                } else {
                    format_gap(row.gap)
                },
                // The day only: the time of day is in the tooltip.
                date: format_date(row.start_unix_ms, offset)
                    .split(' ')
                    .next()
                    .unwrap_or_default()
                    .to_string(),
                row,
            })
            .collect();
        self.board = BoardCache {
            key: Some((self.summary_gen, game, choice.clone())),
            tracks,
            cars,
            lines,
        };
    }

    /// Game, stage and car filter, and the best run of each car.
    fn leaderboard(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let effective = self.board_game();
        let mut game = effective;
        ui.horizontal_wrapped(|ui| {
            for g in tl_games::GAMES {
                ui.selectable_value(&mut game, g.id, g.id.to_uppercase())
                    .on_hover_text(g.name);
            }
        });
        if game != effective {
            self.settings.board_game = Some(game.to_string());
        }
        let mut choice = self.settings.boards.get(game).cloned().unwrap_or_default();
        self.refresh_board(game, &choice);
        let noun = place_noun(game);
        let before = choice.clone();
        egui::Grid::new("board_choice")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(noun);
                let none = format!("Choose a {}", noun.to_lowercase());
                egui::ComboBox::from_id_salt("board_track")
                    .width(ui.available_width().max(120.0))
                    .truncate()
                    .selected_text(choice.track.as_deref().unwrap_or(&none))
                    .show_ui(ui, |ui| {
                        for (t, n) in &self.board.tracks {
                            ui.selectable_value(
                                &mut choice.track,
                                Some(t.clone()),
                                format!("{t} ({n})"),
                            );
                        }
                    });
                ui.end_row();
                ui.label("Cars");
                let shown = match &choice.filter {
                    CarFilter::All => "All cars",
                    CarFilter::Class(c) | CarFilter::Car(c) => c,
                };
                egui::ComboBox::from_id_salt("board_filter")
                    .width(ui.available_width().max(120.0))
                    .truncate()
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut choice.filter, CarFilter::All, "All cars");
                        for c in tl_games::car_classes(game) {
                            ui.selectable_value(
                                &mut choice.filter,
                                CarFilter::Class(c.to_string()),
                                *c,
                            );
                        }
                        if !self.board.cars.is_empty() {
                            ui.separator();
                        }
                        for c in &self.board.cars {
                            ui.selectable_value(&mut choice.filter, CarFilter::Car(c.clone()), c);
                        }
                    });
                ui.end_row();
            });
        if choice.track != before.track || choice.filter != before.filter {
            // A car of the old stage would leave the new one empty.
            if choice.track != before.track && matches!(choice.filter, CarFilter::Car(_)) {
                choice.filter = CarFilter::All;
            }
            self.refresh_board(game, &choice);
            self.settings
                .boards
                .insert(game.to_string(), choice.clone());
        }
        let Some(track) = choice.track.as_deref() else {
            ui.weak(format!("Choose a {}", noun.to_lowercase()));
            return None;
        };
        if self.board.lines.is_empty() {
            let (done, total) = self.summary_progress;
            ui.weak(if done < total {
                "Reading run times…"
            } else {
                "No finished runs yet"
            });
            return None;
        }
        let classes = tl_games::car_classes(game);
        let cols = [
            Column {
                title: "",
                width: Width::Px(PLUS_WIDTH),
                right: false,
                drop: 0,
            },
            Column {
                title: "#",
                width: fit(ui, ["00", "#"]),
                right: true,
                drop: 4,
            },
            Column {
                title: "Car",
                width: Width::Share(1.0),
                right: false,
                drop: 0,
            },
            Column {
                title: "Class",
                width: fit(ui, classes.iter().copied().chain(["Class"])),
                right: false,
                drop: 3,
            },
            Column {
                title: "Time",
                width: fit(ui, ["00:00.000", "Time"]),
                right: true,
                drop: 0,
            },
            Column {
                title: "Gap",
                width: fit(ui, ["+00.000", "Gap"]),
                right: true,
                drop: 2,
            },
            Column {
                title: "Date",
                width: fit(ui, ["0000-00-00"]),
                right: false,
                drop: 1,
            },
        ];
        let spans = spans(&cols, ui.available_width());
        header(ui, &cols, &spans);
        let open_stage = self.stage();
        let row_stage = stage_key_of(game, track);
        let addable = can_add(open_stage.as_deref(), row_stage.as_deref());
        let noun = run_noun(Some(game));
        let offset = self.utc_offset_s;
        let mut action = None;
        let height = ui.spacing().interact_size.y;
        let lines = &self.board.lines;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt("leaderboard")
                .max_height(LIST_HEIGHT)
                .auto_shrink([false, true])
                .show_rows(ui, height, lines.len(), |ui, range| {
                    for i in range {
                        let line = &lines[i];
                        let r = &line.row;
                        let look = Look {
                            striped: i % 2 == 1,
                            current: self.opens.iter().any(|o| o.rec.path == r.path),
                            weak: false,
                        };
                        let class = r.class.as_deref().unwrap_or("?");
                        let cells = [
                            "",
                            &line.place,
                            &r.car,
                            class,
                            &line.time,
                            &line.gap,
                            &line.date,
                        ];
                        let (rect, resp) = table_row(ui, &cols, &spans, height, look, cells);
                        if plus_button(ui, rect, spans[0], addable) {
                            action = Some(Action::Open {
                                path: r.path.clone(),
                                add: true,
                                pick: Some(r.run),
                            });
                        }
                        let resp = resp.on_hover_ui(|ui| board_tooltip(ui, r, noun, offset));
                        if resp.clicked() {
                            action = Some(Action::Open {
                                path: r.path.clone(),
                                add: false,
                                pick: Some(r.run),
                            });
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Use as overlay reference").clicked() {
                                action = Some(Action::Reference(r.path.clone()));
                                ui.close();
                            }
                        });
                    }
                });
        });
        action
    }
}

/// File, date and run of a leaderboard row.
fn board_tooltip(ui: &mut egui::Ui, r: &Row, noun: &str, offset_s: i64) {
    ui.label(RichText::new(file_name(&r.path)).strong());
    ui.label(r.path.display().to_string());
    ui.label(format_date(r.start_unix_ms, offset_s));
    ui.label(format!(
        "{noun} {}: {}",
        r.run.index + 1,
        format_clock(r.time)
    ));
    ui.weak("Click to open it with only this run ticked");
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use eframe::egui::{Pos2, RawInput, Vec2};
    use tl_games::{RecordingSummary, RunTime};

    use super::*;
    use crate::ViewerState;

    fn col(width: Width, drop: u8) -> Column<'static> {
        Column {
            title: "",
            width,
            right: false,
            drop,
        }
    }

    #[test]
    fn narrow_tables_hide_columns_in_drop_order() {
        let cols = [
            col(Width::Px(20.0), 0),
            col(Width::Share(1.0), 0),
            col(Width::Px(50.0), 2),
            col(Width::Px(100.0), 1),
        ];
        // Wide: all shown, the shared column takes the rest.
        let s = spans(&cols, 300.0);
        let all = [(0.0, 20.0), (20.0, 130.0), (150.0, 50.0), (200.0, 100.0)];
        assert_eq!(s, all.map(Some));
        // Without the drop 2 column, 190 points leave 70 for the share.
        let s = spans(&cols, 190.0);
        assert_eq!(
            s,
            [
                Some((0.0, 20.0)),
                Some((20.0, 70.0)),
                None,
                Some((90.0, 100.0))
            ]
        );
        // Too narrow even then: only the columns that are never hidden stay.
        let s = spans(&cols, 60.0);
        assert_eq!(s, [Some((0.0, 20.0)), Some((20.0, 40.0)), None, None]);
    }

    #[test]
    fn only_the_same_stage_can_be_added() {
        assert!(can_add(Some("acr: A"), Some("acr: A")).is_ok());
        assert!(can_add(Some("acr: A"), Some("acr: B")).is_err());
        assert!(can_add(None, Some("acr: A")).is_err());
        assert!(can_add(Some("acr: A"), None).is_err());
    }

    #[test]
    fn an_old_viewer_state_loads() {
        let old = r#"{"folder":"D:\\Telemetry","game_channels":{"acr":["Speed"]},"axis":"Time","show_map":false,"game_filter":"acr"}"#;
        let mut s: ViewerState = serde_json::from_str(old).unwrap();
        assert_eq!(s.game_filter.as_deref(), Some("acr"));
        assert!(!s.show_map);
        assert_eq!(s.side_view, SideView::Sessions);
        assert_eq!(s.board_game, None);
        assert!(s.boards.is_empty());
        // The new fields survive a round trip.
        s.side_view = SideView::Leaderboard;
        s.boards.insert(
            "acr".into(),
            BoardChoice {
                track: Some("Monza".into()),
                filter: CarFilter::Class("H1".into()),
            },
        );
        let text = serde_json::to_string(&s).unwrap();
        let back: ViewerState = serde_json::from_str(&text).unwrap();
        assert_eq!(back.side_view, SideView::Leaderboard);
        assert_eq!(back.boards["acr"].filter, CarFilter::Class("H1".into()));
    }

    /// Recording `n` of `car` on `track`, as listed, with its summary.
    fn seeded(game: &str, track: &str, car: &str, n: usize, times: &[f32]) -> (FileEntry, Summary) {
        let start = 1_700_000_000_000 + n as i64 * 60_000;
        let file = FileEntry {
            path: PathBuf::from(format!("rec{n}.tlr")),
            game: Some(game.into()),
            stage: stage_key_of(game, track),
            track: track.into(),
            car: car.into(),
            start_unix_ms: start,
            size: 1_000_000,
            mtime_ms: start,
        };
        let summary = RecordingSummary {
            game: game.into(),
            car: car.into(),
            track: track.into(),
            class: None,
            start_unix_ms: start,
            run_count: times.len() + 1,
            finished: times
                .iter()
                .enumerate()
                .map(|(index, &time)| RunTime { index, time })
                .collect(),
        };
        (file, Ok(summary))
    }

    fn seeded_viewer() -> Viewer {
        let mut viewer = Viewer::for_bench(Vec::new(), Vec::new());
        let items = [
            seeded("acr", "Monza", "Lancia", 0, &[130.0, 125.5]),
            seeded("acr", "Monza", "Lancia", 1, &[126.0]),
            seeded("acr", "Monza", "Audi", 2, &[120.0]),
            seeded("acr", "Imola", "Audi", 3, &[90.0]),
            seeded("lmu", "Monza", "Aston", 4, &[100.0]),
        ];
        let mut summaries = HashMap::new();
        for (f, s) in items {
            summaries.insert(f.path.clone(), s);
            viewer.files.push(f);
        }
        // One more file still waits for its summary.
        viewer.files.push(seeded("acr", "Monza", "Fiat", 5, &[]).0);
        viewer.summary_progress = (summaries.len(), viewer.files.len());
        viewer.summaries = summaries;
        viewer.summary_gen = 1;
        viewer
    }

    /// Draws a few frames without a window.
    fn draw(viewer: &mut Viewer) {
        let ctx = egui::Context::default();
        for i in 0..3 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 900.0))),
                time: Some(f64::from(i) / 60.0),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| viewer.draw(ui));
            // No GPU: the font atlas is dropped, not uploaded.
            out.textures_delta.clear();
        }
    }

    #[test]
    fn both_views_draw_and_the_leaderboard_has_one_row_per_car() {
        let mut viewer = seeded_viewer();
        viewer.settings.side_view = SideView::Sessions;
        draw(&mut viewer);
        viewer.settings.side_view = SideView::Leaderboard;
        // No stage chosen yet.
        draw(&mut viewer);
        assert!(viewer.board.lines.is_empty());
        viewer.settings.board_game = Some("acr".into());
        viewer.settings.boards.insert(
            "acr".into(),
            BoardChoice {
                track: Some("Monza".into()),
                filter: CarFilter::All,
            },
        );
        draw(&mut viewer);
        // One row per car of the stage: Audi and Lancia.
        let board = &viewer.board;
        assert_eq!(board.lines.len(), 2);
        let tracks = [("Imola".to_string(), 1), ("Monza".to_string(), 4)];
        assert_eq!(board.tracks, tracks);
        assert_eq!(board.cars, ["Audi", "Lancia"]);
        let first = &board.lines[0];
        assert_eq!(first.row.car, "Audi");
        assert_eq!((first.time.as_str(), first.gap.as_str()), ("2:00.000", ""));
        assert_eq!(board.lines[1].gap, "+5.500");
        // A car filter narrows it to that car.
        let choice = viewer.settings.boards.get_mut("acr").unwrap();
        choice.filter = CarFilter::Car("Lancia".into());
        draw(&mut viewer);
        assert_eq!(viewer.board.lines.len(), 1);
        // Another game keeps its own choice: none yet.
        viewer.settings.board_game = Some("lmu".into());
        draw(&mut viewer);
        assert!(viewer.board.lines.is_empty());
        assert_eq!(viewer.board.tracks, [("Monza".to_string(), 1)]);
    }
}
