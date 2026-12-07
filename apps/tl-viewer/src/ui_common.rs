//! Small pieces shared by the viewer's windows.
//!
//! One look for the same concept everywhere: section headers, collapsing
//! headers, form grids, segmented controls, buttons per role, inline
//! confirmations and status lines.
//!
//! Style of the API:
//! - A single styled egui widget or container is returned as its builder:
//!   `collapsing` and `form_grid` give the egui builder (call `.show(ui, …)`),
//!   and the buttons give an [`AppButton`] (add it with `ui.add(…)` or
//!   `ui.add_enabled(…)`).
//! - A group of widgets is drawn by a function that takes `ui`: `section`,
//!   `segmented`, `confirm_inline`, `empty_state`, `status_spinner`.

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, WidgetText};

use crate::theme::{ACCENT, DANGER, M, S, TEXT_MUTED, XL};

/// Colours of an error line and a result line.
pub(crate) use crate::theme::{ERROR, OK};

/// Text on an accent fill (primary buttons): the darkest background.
const ON_ACCENT: Color32 = Color32::from_rgb(0x12, 0x14, 0x17);
/// Horizontal and vertical gap between the cells of a form grid.
const FORM_SPACING: [f32; 2] = [12.0, 6.0];
/// Gap around and between the options of a segmented control.
const SEGMENT_GAP: f32 = 2.0;

/// A section title: strong text, a thin accent line under it, and space M
/// above it (none at the top of `ui`). Use it instead of `ui.heading` or a
/// strong label above a group of controls.
pub(crate) fn section(ui: &mut egui::Ui, title: impl Into<String>) -> egui::Response {
    if ui.cursor().top() > ui.max_rect().top() {
        ui.add_space(M);
    }
    let response = ui.label(RichText::new(title).strong());
    let rect = response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() + 2.0,
        Stroke::new(1.0, ACCENT),
    );
    ui.add_space(S);
    response
}

/// A collapsing header with the section title style. Chain egui's options
/// (`default_open`, `id_salt`, `open`) and call `.show(ui, …)`.
///
/// The id comes from the title text, as with `egui::CollapsingHeader::new`,
/// so a header keeps its open state when it moves to this function.
pub(crate) fn collapsing(title: impl Into<String>) -> egui::CollapsingHeader<'static> {
    egui::CollapsingHeader::new(RichText::new(title).strong())
}

/// A two-column grid for label and control rows, with spacing [12, 6]. Each
/// column is at least `label_width` wide (Settings 170, editor properties
/// 90). Fill it with [`row`]. For more columns, chain `.num_columns(n)`.
pub(crate) fn form_grid(id_salt: impl egui::AsIdSalt, label_width: f32) -> egui::Grid {
    egui::Grid::new(id_salt)
        .num_columns(2)
        .spacing(FORM_SPACING)
        .min_col_width(label_width)
}

/// One row of a two-column form grid: the label, the control, `end_row`.
pub(crate) fn row<R>(
    ui: &mut egui::Ui,
    label: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.label(label);
    let r = add_contents(ui);
    ui.end_row();
    r
}

/// A segmented control: options side by side in one frame, the chosen one
/// in the selection fill with accent text. Use it for tabs and for a choice
/// of a few values.
///
/// `add_options` adds the options with [`Segments::option`]; each returns
/// its response, so a tooltip can be chained. Clicking an option sets
/// `value` to it. The options wrap onto more lines when there is no room.
/// The returned response is `changed()` when `value` changed.
///
/// ```ignore
/// segmented(ui, &mut self.tab, |s| {
///     s.option(Tab::General, "General");
///     s.option(Tab::Overlays, "Overlays").on_hover_text("…");
/// });
/// ```
pub(crate) fn segmented<T: PartialEq>(
    ui: &mut egui::Ui,
    value: &mut T,
    add_options: impl FnOnce(&mut Segments<'_, T>),
) -> egui::Response {
    let visuals = ui.visuals();
    let radius = visuals.widgets.inactive.corner_radius.nw;
    let frame = egui::Frame::new()
        .fill(visuals.extreme_bg_color)
        .stroke(visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(CornerRadius::same(radius.saturating_add(SEGMENT_GAP as u8)))
        .inner_margin(SEGMENT_GAP);
    let inner = frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(SEGMENT_GAP, SEGMENT_GAP);
        ui.horizontal_wrapped(|ui| {
            let mut segments = Segments {
                ui,
                value,
                changed: false,
            };
            add_options(&mut segments);
            segments.changed
        })
        .inner
    });
    let mut response = inner.response;
    if inner.inner {
        response.mark_changed();
    }
    response
}

/// The options of a [`segmented`] control while it is drawn.
pub(crate) struct Segments<'a, T> {
    ui: &'a mut egui::Ui,
    value: &'a mut T,
    changed: bool,
}

impl<T: PartialEq> Segments<'_, T> {
    /// Adds the option `value` with its `label`. Chosen when it equals the
    /// current value; a click makes it the current value.
    pub(crate) fn option(&mut self, value: T, label: impl Into<WidgetText>) -> egui::Response {
        let response = self.ui.selectable_value(self.value, value, label.into());
        self.changed |= response.changed();
        response
    }
}

/// Size of a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ButtonSize {
    /// Toolbars, footers and dialogs.
    #[default]
    Normal,
    /// Inside table and list rows only. The same size as `ui.small_button`.
    Row,
}

/// What a button does, which decides how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The usual egui button.
    Secondary,
    /// The main action of a window (Save): accent fill, dark text.
    Primary,
    /// A destructive action (Delete, Trim, Discard): danger fill, white
    /// text. Without text, a red icon instead.
    Danger,
}

/// A button in the app's look. Make it with [`primary_button`],
/// [`danger_button`], [`icon_button`] or [`icon_text_button`], then add it
/// with `ui.add(…)` or `ui.add_enabled(…)`.
#[must_use = "add the button with `ui.add(…)`"]
#[derive(Debug, Clone)]
pub(crate) struct AppButton {
    icon: Option<&'static str>,
    text: String,
    tooltip: Option<String>,
    role: Role,
    size: ButtonSize,
}

/// The main action of a window, such as Save: accent fill, dark text.
pub(crate) fn primary_button(text: impl Into<String>) -> AppButton {
    AppButton::new(None, text.into(), Role::Primary)
}

/// A destructive action, such as Delete, Trim or Discard: danger fill,
/// white text.
pub(crate) fn danger_button(text: impl Into<String>) -> AppButton {
    AppButton::new(None, text.into(), Role::Danger)
}

/// An icon without text (a `theme::icons` name). The frame shows only on
/// hover. `tooltip` names the action; it shows on hover, also when the
/// button is disabled.
pub(crate) fn icon_button(icon: &'static str, tooltip: impl Into<String>) -> AppButton {
    let mut button = AppButton::new(Some(icon), String::new(), Role::Secondary);
    button.tooltip = Some(tooltip.into());
    button
}

/// An icon in front of the text, as on toolbar buttons.
pub(crate) fn icon_text_button(icon: &'static str, text: impl Into<String>) -> AppButton {
    AppButton::new(Some(icon), text.into(), Role::Secondary)
}

impl AppButton {
    fn new(icon: Option<&'static str>, text: String, role: Role) -> Self {
        Self {
            icon,
            text,
            tooltip: None,
            role,
            size: ButtonSize::Normal,
        }
    }

    /// Sets the size: [`ButtonSize::Row`] inside table and list rows.
    pub(crate) fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Draws the button as the main action of a window.
    pub(crate) fn primary(mut self) -> Self {
        self.role = Role::Primary;
        self
    }

    /// Draws the button as a destructive action. An icon button gets a red
    /// icon instead of the danger fill.
    pub(crate) fn danger(mut self) -> Self {
        self.role = Role::Danger;
        self
    }

    /// The egui button this one is drawn as.
    fn button(self) -> egui::Button<'static> {
        let icon_only = self.icon.is_some() && self.text.is_empty();
        let text = match self.icon {
            Some(icon) if icon_only => RichText::new(icon),
            Some(icon) => RichText::new(format!("{icon} {}", self.text)),
            None => RichText::new(self.text),
        };
        let button = match self.role {
            Role::Primary => egui::Button::new(text.color(ON_ACCENT)).fill(ACCENT),
            Role::Danger if icon_only => {
                egui::Button::new(text.color(ERROR)).frame_when_inactive(false)
            }
            Role::Danger => egui::Button::new(text.color(Color32::WHITE)).fill(DANGER),
            Role::Secondary if icon_only => egui::Button::new(text).frame_when_inactive(false),
            Role::Secondary => egui::Button::new(text),
        };
        sized(button, self.size)
    }
}

/// `button` in `size`.
fn sized(button: egui::Button<'_>, size: ButtonSize) -> egui::Button<'_> {
    match size {
        ButtonSize::Normal => button,
        ButtonSize::Row => button.small(),
    }
}

impl egui::Widget for AppButton {
    fn ui(mut self, ui: &mut egui::Ui) -> egui::Response {
        let tooltip = self.tooltip.take();
        let response = self.button().ui(ui);
        match tooltip {
            Some(t) if response.enabled() => response.on_hover_text(t),
            Some(t) => response.on_disabled_hover_text(t),
            None => response,
        }
    }
}

/// An inline confirmation: the `question`, then the `yes` button (drawn as
/// danger) and the `no` button. Returns `Some(true)` when `yes` was clicked,
/// `Some(false)` for `no`, and `None` otherwise.
///
/// The caller keeps the "waiting for an answer" state and draws this only
/// while it is set, then clears it on an answer. In a horizontal `ui` (a
/// table row) everything is on one line; in a vertical `ui` the question
/// wraps and the buttons go under it. Use [`ButtonSize::Row`] inside rows.
pub(crate) fn confirm_inline(
    ui: &mut egui::Ui,
    question: impl Into<WidgetText>,
    yes: &str,
    no: &str,
    size: ButtonSize,
) -> Option<bool> {
    ui.label(question);
    ui.horizontal(|ui| {
        if ui.add(danger_button(yes).size(size)).clicked() {
            return Some(true);
        }
        ui.add(sized(egui::Button::new(no), size))
            .clicked()
            .then_some(false)
    })
    .inner
}

/// A placeholder for an empty list or view: a large muted icon over a
/// muted line of text, centred.
pub(crate) fn empty_state(ui: &mut egui::Ui, icon: &str, text: impl Into<String>) {
    ui.vertical_centered(|ui| {
        ui.add_space(M);
        ui.label(RichText::new(icon).size(XL).color(TEXT_MUTED));
        ui.label(RichText::new(text).color(TEXT_MUTED));
        ui.add_space(M);
    });
}

/// A spinner and a line of text: work running in the background.
pub(crate) fn status_spinner(ui: &mut egui::Ui, text: impl Into<WidgetText>) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(text);
    })
    .response
}

/// Wording for "no game ticked", in [`games_menu`] and its first entry.
/// ([`games_text`] says "all games" in lower case, for sentences.)
pub(crate) const ALL_GAMES: &str = "All games";

/// A menu button that picks the games a widget is shown for: "All games",
/// then a check box per supported game. An empty list means every game.
/// `prefix` goes in front of the button text (such as "Games: ").
pub(crate) fn games_menu(ui: &mut egui::Ui, games: &mut Vec<String>, prefix: &str) {
    let text = if games.is_empty() {
        ALL_GAMES.to_string()
    } else {
        games_text(games)
    };
    // Stays open while ticking, so several games can be picked in one go.
    let config = egui::containers::menu::MenuConfig::new()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    egui::containers::menu::MenuButton::new(format!("{prefix}{text}"))
        .config(config)
        .ui(ui, |ui| {
            if ui.selectable_label(games.is_empty(), ALL_GAMES).clicked() {
                games.clear();
            }
            for g in tl_games::GAMES {
                let mut on = games.iter().any(|x| x == g.id);
                if ui.checkbox(&mut on, g.name).changed() {
                    if on {
                        games.push(g.id.to_string());
                    } else {
                        games.retain(|x| x != g.id);
                    }
                }
            }
            ui.label(RichText::new("None ticked: every game").color(TEXT_MUTED));
        });
}

/// "all games" for an empty list, else the game ids in capitals.
pub(crate) fn games_text(games: &[String]) -> String {
    if games.is_empty() {
        "all games".into()
    } else {
        games
            .iter()
            .map(|g| g.to_uppercase())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A line under the buttons: a result, or a problem.
pub(crate) enum Message {
    Info(String),
    Error(String),
}

impl Message {
    /// Show the message in its colour.
    pub(crate) fn show(&self, ui: &mut egui::Ui) {
        match self {
            Self::Info(t) => ui.colored_label(OK, t),
            Self::Error(t) => ui.colored_label(ERROR, t),
        };
    }
}

#[cfg(test)]
mod tests;
