//! The right panel: every setting of the selected element.

use eframe::egui;
use tl_analysis::CommonChannel;
use tl_widgets::{
    Align, ElementKind, Format, FormatStyle, GraphLine, Orientation, Rgb, Size, Source, Threshold,
    URect, Widget,
};

use super::model::kind_name;
use super::picker::Picker;
use crate::theme::{WARN, icons};
use crate::ui_common::{
    ButtonSize, form_grid, icon_button, icon_text_button, row, section, segmented,
};

/// Width of the label column in the properties grids.
const LABEL_WIDTH: f32 = 90.0;

/// Properties of element `selected` of `w`.
pub fn show(ui: &mut egui::Ui, w: &mut Widget, selected: Option<usize>, picker: &mut Picker) {
    let Some(i) = selected.filter(|&i| i < w.elements.len()) else {
        section(ui, "Properties");
        ui.weak("Select an element on the canvas or in the element list.");
        return;
    };
    let computed: Vec<String> = w.computed.iter().map(|c| c.name.clone()).collect();
    let area = w.size;
    let e = &mut w.elements[i];
    section(ui, kind_name(&e.kind));
    ui.add_space(4.0);
    form_grid(("oe_rect", i), LABEL_WIDTH).show(ui, |ui| rect_rows(ui, &mut e.rect, area));
    ui.separator();
    let mut f = Fields {
        picker,
        computed: &computed,
        element: i,
    };
    match &mut e.kind {
        k @ ElementKind::Label { .. } => label_props(ui, i, k),
        k @ ElementKind::Value { .. } => value_props(ui, &mut f, k),
        k @ ElementKind::Bar { .. } => bar_props(ui, &mut f, k),
        k @ ElementKind::Graph { .. } => graph_props(ui, &mut f, k),
        k @ ElementKind::ShiftLights { .. } => lights_props(ui, &mut f, k),
        k @ ElementKind::SteeringWheel { .. } => wheel_props(ui, &mut f, k),
    }
    warnings(ui, &w.elements[i].kind, &computed);
}

/// Text, size, weight, alignment and colour of a label.
fn label_props(ui: &mut egui::Ui, i: usize, kind: &mut ElementKind) {
    let ElementKind::Label {
        text,
        px,
        bold,
        color,
        align,
    } = kind
    else {
        return;
    };
    form_grid(("oe_label", i), LABEL_WIDTH).show(ui, |ui| {
        row(ui, "Text", |ui| ui.text_edit_singleline(text));
        text_rows(ui, px, bold, align, color);
    });
}

/// A value: source, format, text style and colours by value.
fn value_props(ui: &mut egui::Ui, f: &mut Fields, kind: &mut ElementKind) {
    let ElementKind::Value {
        source,
        format,
        px,
        bold,
        align,
        color,
        thresholds,
    } = kind
    else {
        return;
    };
    let i = f.element;
    form_grid(("oe_value", i), LABEL_WIDTH).show(ui, |ui| {
        f.source_row(ui, "Source", 0, source);
        format_rows(ui, format, i);
        text_rows(ui, px, bold, align, color);
    });
    thresholds_list(ui, thresholds, i);
}

/// A bar: source, range, direction, colours and colours by value.
fn bar_props(ui: &mut egui::Ui, f: &mut Fields, kind: &mut ElementKind) {
    let ElementKind::Bar {
        source,
        min,
        max,
        orientation,
        color,
        background,
        thresholds,
    } = kind
    else {
        return;
    };
    let i = f.element;
    form_grid(("oe_bar", i), LABEL_WIDTH).show(ui, |ui| {
        f.source_row(ui, "Source", 0, source);
        row(ui, "Range", |ui| range(ui, min, max));
        row(ui, "Direction", |ui| {
            segmented(ui, orientation, |s| {
                s.option(Orientation::Horizontal, "Horizontal");
                s.option(Orientation::Vertical, "Vertical");
            })
        });
        row(ui, "Fill colour", |ui| rgb(ui, color));
        row(ui, "Background", |ui| rgb(ui, background));
    });
    thresholds_list(ui, thresholds, i);
}

/// A graph: time span, range, grid lines and the lines.
fn graph_props(ui: &mut egui::Ui, f: &mut Fields, kind: &mut ElementKind) {
    let ElementKind::Graph {
        sources,
        seconds,
        min,
        max,
        grid: lines,
    } = kind
    else {
        return;
    };
    form_grid(("oe_graph", f.element), LABEL_WIDTH).show(ui, |ui| {
        row(ui, "Time span", |ui| {
            ui.add(
                egui::DragValue::new(seconds)
                    .range(1.0..=90.0)
                    .speed(0.2)
                    .suffix(" s"),
            )
        });
        row(ui, "Range", |ui| range(ui, min, max));
        row(ui, "", |ui| ui.checkbox(lines, "Grid lines"));
    });
    f.graph_lines(ui, sources);
}

/// Shift lights: sources, light count, thresholds and colours.
fn lights_props(ui: &mut egui::Ui, f: &mut Fields, kind: &mut ElementKind) {
    let ElementKind::ShiftLights {
        source,
        max_source,
        count,
        first_pct,
        last_pct,
        flash_pct,
        colors,
        off,
    } = kind
    else {
        return;
    };
    let i = f.element;
    form_grid(("oe_lights", i), LABEL_WIDTH).show(ui, |ui| {
        f.source_row(ui, "Source", 0, source);
        row(ui, "", |ui| {
            let mut divide = max_source.is_some();
            if ui
                .checkbox(&mut divide, "Divide by a maximum")
                .on_hover_text("Off: the source is already 0..100 %")
                .changed()
            {
                *max_source = divide.then_some(Source::Common(CommonChannel::MaxRpm));
            }
        });
        if let Some(m) = max_source {
            f.source_row(ui, "Maximum", 1, m);
        }
        row(ui, "Lights", |ui| {
            ui.add(egui::DragValue::new(count).range(1..=30))
        });
        for (label, v, help) in [
            ("First light at", first_pct, "The first light comes on here"),
            ("Last light at", last_pct, "All lights are on from here"),
            ("Flash at", flash_pct, "All lights flash from here"),
        ] {
            ui.label(label).on_hover_text(help);
            ui.add(
                egui::DragValue::new(v)
                    .range(0.0..=150.0)
                    .speed(0.2)
                    .suffix(" %"),
            );
            ui.end_row();
        }
        row(ui, "Off colour", |ui| rgb(ui, off));
    });
    colour_list(ui, colors, i);
}

/// A steering wheel: sources, lock and colours.
fn wheel_props(ui: &mut egui::Ui, f: &mut Fields, kind: &mut ElementKind) {
    let ElementKind::SteeringWheel {
        source,
        lock_source,
        lock_deg,
        color,
        marker,
        rim_width,
    } = kind
    else {
        return;
    };
    form_grid(("oe_wheel", f.element), LABEL_WIDTH).show(ui, |ui| {
        f.source_row(ui, "Steering", 0, source);
        row(ui, "", |ui| {
            let mut from_source = lock_source.is_some();
            if ui
                .checkbox(&mut from_source, "Lock from a source")
                .on_hover_text(
                    "On: the lock comes from the game, else from the per-car table in \
                     Settings. Off, or no value: the default lock below.",
                )
                .changed()
            {
                *lock_source = from_source.then_some(Source::Common(CommonChannel::SteeringLock));
            }
        });
        if let Some(l) = lock_source {
            f.source_row(ui, "Lock", 1, l);
        }
        ui.label("Default lock (°)")
            .on_hover_text("Lock-to-lock rotation when the source gives none");
        ui.add(
            egui::DragValue::new(lock_deg)
                .range(90.0..=1440.0)
                .speed(2.0),
        );
        ui.end_row();
        row(ui, "Colour", |ui| rgb(ui, color));
        row(ui, "Marker colour", |ui| rgb(ui, marker));
        row(ui, "Rim width", |ui| {
            ui.add(egui::DragValue::new(rim_width).range(1.0..=20.0).speed(0.1))
        });
    });
}

/// Edits a colour.
fn rgb(ui: &mut egui::Ui, c: &mut Rgb) -> egui::Response {
    let mut v = [c.0, c.1, c.2];
    let r = egui::color_picker::color_edit_button_srgb(ui, &mut v);
    *c = Rgb(v[0], v[1], v[2]);
    r
}

/// Min and max side by side.
fn range(ui: &mut egui::Ui, min: &mut f32, max: &mut f32) {
    ui.horizontal(|ui| {
        ui.add(egui::DragValue::new(min).speed(0.1).prefix("min "));
        ui.add(egui::DragValue::new(max).speed(0.1).prefix("max "));
    });
}

/// Position and size inside the widget.
fn rect_rows(ui: &mut egui::Ui, r: &mut URect, area: Size) {
    row(ui, "Position", |ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut r.x)
                    .range(0.0..=area.w)
                    .speed(0.5)
                    .prefix("x "),
            );
            ui.add(
                egui::DragValue::new(&mut r.y)
                    .range(0.0..=area.h)
                    .speed(0.5)
                    .prefix("y "),
            );
        });
    });
    row(ui, "Size", |ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut r.w)
                    .range(1.0..=area.w)
                    .speed(0.5)
                    .prefix("w "),
            );
            ui.add(
                egui::DragValue::new(&mut r.h)
                    .range(1.0..=area.h)
                    .speed(0.5)
                    .prefix("h "),
            );
        });
    });
}

/// Text size, weight, alignment and colour.
fn text_rows(ui: &mut egui::Ui, px: &mut f32, bold: &mut bool, align: &mut Align, color: &mut Rgb) {
    row(ui, "Text size", |ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(px)
                    .range(4.0..=200.0)
                    .speed(0.2)
                    .suffix(" px"),
            );
            ui.checkbox(bold, "Bold");
        });
    });
    row(ui, "Align", |ui| {
        segmented(ui, align, |s| {
            s.option(Align::Left, "Left");
            s.option(Align::Center, "Centre");
            s.option(Align::Right, "Right");
        });
    });
    row(ui, "Colour", |ui| rgb(ui, color));
}

fn style_label(s: FormatStyle) -> &'static str {
    match s {
        FormatStyle::Number => "Number",
        FormatStyle::Gear => "Gear (R, N, 1...)",
        FormatStyle::Time => "Time (m:ss.mmm)",
        FormatStyle::Delta => "Time difference (+0.12)",
    }
}

/// How the value becomes text.
fn format_rows(ui: &mut egui::Ui, f: &mut Format, i: usize) {
    row(ui, "Format", |ui| {
        egui::ComboBox::from_id_salt(("oe_style", i))
            .selected_text(style_label(f.style))
            .show_ui(ui, |ui| {
                for s in [
                    FormatStyle::Number,
                    FormatStyle::Gear,
                    FormatStyle::Time,
                    FormatStyle::Delta,
                ] {
                    ui.selectable_value(&mut f.style, s, style_label(s));
                }
            });
    });
    row(ui, "Decimals", |ui| {
        ui.add(egui::DragValue::new(&mut f.decimals).range(0..=6))
    });
    row(ui, "Prefix", |ui| {
        ui.add(egui::TextEdit::singleline(&mut f.prefix).desired_width(120.0))
    });
    row(ui, "Suffix", |ui| {
        ui.add(egui::TextEdit::singleline(&mut f.suffix).desired_width(120.0))
    });
}

/// Colours by value: add, edit, remove.
fn thresholds_list(ui: &mut egui::Ui, list: &mut Vec<Threshold>, i: usize) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Colour by value");
        if ui
            .add(icon_text_button(icons::ADD, "Add").size(ButtonSize::Row))
            .clicked()
        {
            let at = list.last().map_or(0.0, |t| t.at + 10.0);
            list.push(Threshold {
                at,
                color: Rgb(0xff, 0x30, 0x30),
            });
        }
    });
    if list.is_empty() {
        ui.weak("The colour above is used for every value.");
        return;
    }
    let mut remove = None;
    egui::Grid::new(("oe_thresholds", i))
        .num_columns(3)
        .show(ui, |ui| {
            for (k, t) in list.iter_mut().enumerate() {
                ui.add(egui::DragValue::new(&mut t.at).speed(0.1).prefix("from "));
                rgb(ui, &mut t.color);
                if ui
                    .add(icon_button(icons::REMOVE, "Remove").size(ButtonSize::Row))
                    .clicked()
                {
                    remove = Some(k);
                }
                ui.end_row();
            }
        });
    if let Some(k) = remove {
        list.remove(k);
    }
}

/// Gradient stops of shift lights (at least one stays).
fn colour_list(ui: &mut egui::Ui, colors: &mut Vec<Rgb>, i: usize) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Colours, left to right");
        if ui
            .add(icon_text_button(icons::ADD, "Add").size(ButtonSize::Row))
            .clicked()
        {
            colors.push(colors.last().copied().unwrap_or(Rgb::WHITE));
        }
    });
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        for (k, c) in colors.iter_mut().enumerate() {
            ui.push_id(("oe_colour", i, k), |ui| {
                rgb(ui, c);
                if ui
                    .add(icon_button(icons::REMOVE, "Remove").size(ButtonSize::Row))
                    .clicked()
                {
                    remove = Some(k);
                }
            });
        }
    });
    if let Some(k) = remove
        && colors.len() > 1
    {
        colors.remove(k);
    }
}

/// Context for rows with a source picker.
struct Fields<'a> {
    picker: &'a mut Picker,
    computed: &'a [String],
    element: usize,
}

impl Fields<'_> {
    fn source_row(&mut self, ui: &mut egui::Ui, label: &str, slot: usize, source: &mut Source) {
        row(ui, label, |ui| {
            self.picker
                .source_combo(ui, ("oe_source", self.element, slot), source, self.computed)
        });
    }

    /// Lines of a graph: source, colour, width; add and remove.
    fn graph_lines(&mut self, ui: &mut egui::Ui, lines: &mut Vec<GraphLine>) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Lines");
            if ui
                .add(icon_text_button(icons::ADD, "Add").size(ButtonSize::Row))
                .clicked()
            {
                lines.push(GraphLine {
                    source: Source::Common(CommonChannel::Speed),
                    color: Rgb::WHITE,
                    width: 1.5,
                });
            }
        });
        let mut remove = None;
        for (k, line) in lines.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                self.picker.source_combo(
                    ui,
                    ("oe_line", self.element, k),
                    &mut line.source,
                    self.computed,
                );
                rgb(ui, &mut line.color);
                ui.add(
                    egui::DragValue::new(&mut line.width)
                        .range(0.5..=8.0)
                        .speed(0.05)
                        .suffix(" px"),
                );
                if ui
                    .add(icon_button(icons::REMOVE, "Remove").size(ButtonSize::Row))
                    .clicked()
                {
                    remove = Some(k);
                }
            });
        }
        if let Some(k) = remove {
            lines.remove(k);
        }
    }
}

/// Notes on sources that cannot show anything.
fn warnings(ui: &mut egui::Ui, kind: &ElementKind, computed: &[String]) {
    let mut sources: Vec<&Source> = Vec::new();
    match kind {
        ElementKind::Label { .. } => {}
        ElementKind::Value { source, .. } | ElementKind::Bar { source, .. } => sources.push(source),
        ElementKind::Graph { sources: lines, .. } => {
            sources.extend(lines.iter().map(|l| &l.source))
        }
        ElementKind::ShiftLights {
            source, max_source, ..
        } => {
            sources.push(source);
            sources.extend(max_source.iter());
        }
        ElementKind::SteeringWheel {
            source,
            lock_source,
            ..
        } => {
            sources.push(source);
            sources.extend(lock_source.iter());
        }
    }
    for s in sources {
        if let Source::Computed(n) = s
            && !computed.contains(n)
        {
            ui.colored_label(WARN, format!("There is no computed channel '{n}'."));
        }
    }
}
