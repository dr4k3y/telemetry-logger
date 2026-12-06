//! The right panel: every setting of the selected element.

use eframe::egui::{self, Color32};
use tl_analysis::CommonChannel;
use tl_widgets::{
    Align, ElementKind, Format, FormatStyle, GraphLine, Orientation, Rgb, Size, Source, Threshold,
    URect, Widget,
};

use super::model::kind_name;
use super::picker::Picker;

const WARN: Color32 = Color32::from_rgb(0xff, 0xc8, 0x50);

/// Properties of element `selected` of `w`.
pub fn show(ui: &mut egui::Ui, w: &mut Widget, selected: Option<usize>, picker: &mut Picker) {
    let Some(i) = selected.filter(|&i| i < w.elements.len()) else {
        ui.heading("Properties");
        ui.weak("Select an element on the canvas or in the element list.");
        return;
    };
    let computed: Vec<String> = w.computed.iter().map(|c| c.name.clone()).collect();
    let area = w.size;
    let e = &mut w.elements[i];
    ui.heading(kind_name(&e.kind));
    ui.add_space(4.0);
    grid(("oe_rect", i)).show(ui, |ui| rect_rows(ui, &mut e.rect, area));
    ui.separator();
    let mut f = Fields {
        picker,
        computed: &computed,
        element: i,
    };
    match &mut e.kind {
        ElementKind::Label {
            text,
            px,
            bold,
            color,
            align,
        } => label_props(ui, i, text, px, bold, align, color),
        ElementKind::Value {
            source,
            format,
            px,
            bold,
            align,
            color,
            thresholds,
        } => value_props(
            ui,
            &mut f,
            source,
            format,
            (px, bold, align, color),
            thresholds,
        ),
        ElementKind::Bar {
            source,
            min,
            max,
            orientation,
            color,
            background,
            thresholds,
        } => bar_props(
            ui,
            &mut f,
            source,
            (min, max),
            orientation,
            (color, background),
            thresholds,
        ),
        ElementKind::Graph {
            sources,
            seconds,
            min,
            max,
            grid: lines,
        } => graph_props(ui, &mut f, sources, seconds, (min, max), lines),
        ElementKind::ShiftLights {
            source,
            max_source,
            count,
            first_pct,
            last_pct,
            flash_pct,
            colors,
            off,
        } => lights_props(
            ui,
            &mut f,
            source,
            max_source,
            count,
            [first_pct, last_pct, flash_pct],
            (colors, off),
        ),
        ElementKind::SteeringWheel {
            source,
            lock_source,
            lock_deg,
            color,
            marker,
            rim_width,
        } => wheel_props(
            ui,
            &mut f,
            source,
            lock_source,
            lock_deg,
            (color, marker),
            rim_width,
        ),
    }
    warnings(ui, &w.elements[i].kind, &computed);
}

/// Text, size, weight, alignment and colour of a label.
fn label_props(
    ui: &mut egui::Ui,
    i: usize,
    text: &mut String,
    px: &mut f32,
    bold: &mut bool,
    align: &mut Align,
    color: &mut Rgb,
) {
    grid(("oe_label", i)).show(ui, |ui| {
        ui.label("Text");
        ui.text_edit_singleline(text);
        ui.end_row();
        text_rows(ui, px, bold, align, color);
    });
}

/// A value: source, format, text style and colours by value.
fn value_props(
    ui: &mut egui::Ui,
    f: &mut Fields,
    source: &mut Source,
    format: &mut Format,
    (px, bold, align, color): (&mut f32, &mut bool, &mut Align, &mut Rgb),
    thresholds: &mut Vec<Threshold>,
) {
    let i = f.element;
    grid(("oe_value", i)).show(ui, |ui| {
        f.source_row(ui, "Source", 0, source);
        format_rows(ui, format, i);
        text_rows(ui, px, bold, align, color);
    });
    thresholds_list(ui, thresholds, i);
}

/// A bar: source, range, direction, colours and colours by value.
fn bar_props(
    ui: &mut egui::Ui,
    f: &mut Fields,
    source: &mut Source,
    (min, max): (&mut f32, &mut f32),
    orientation: &mut Orientation,
    (color, background): (&mut Rgb, &mut Rgb),
    thresholds: &mut Vec<Threshold>,
) {
    let i = f.element;
    grid(("oe_bar", i)).show(ui, |ui| {
        f.source_row(ui, "Source", 0, source);
        ui.label("Range");
        range(ui, min, max);
        ui.end_row();
        ui.label("Direction");
        ui.horizontal(|ui| {
            ui.selectable_value(orientation, Orientation::Horizontal, "Horizontal");
            ui.selectable_value(orientation, Orientation::Vertical, "Vertical");
        });
        ui.end_row();
        ui.label("Fill colour");
        rgb(ui, color);
        ui.end_row();
        ui.label("Background");
        rgb(ui, background);
        ui.end_row();
    });
    thresholds_list(ui, thresholds, i);
}

/// A graph: time span, range, grid lines and the lines.
fn graph_props(
    ui: &mut egui::Ui,
    f: &mut Fields,
    sources: &mut Vec<GraphLine>,
    seconds: &mut f32,
    (min, max): (&mut f32, &mut f32),
    lines: &mut bool,
) {
    grid(("oe_graph", f.element)).show(ui, |ui| {
        ui.label("Time span");
        ui.add(
            egui::DragValue::new(seconds)
                .range(1.0..=90.0)
                .speed(0.2)
                .suffix(" s"),
        );
        ui.end_row();
        ui.label("Range");
        range(ui, min, max);
        ui.end_row();
        ui.label("");
        ui.checkbox(lines, "Grid lines");
        ui.end_row();
    });
    f.graph_lines(ui, sources);
}

/// Shift lights: sources, light count, thresholds and colours.
fn lights_props(
    ui: &mut egui::Ui,
    f: &mut Fields,
    source: &mut Source,
    max_source: &mut Option<Source>,
    count: &mut u8,
    pcts: [&mut f32; 3],
    (colors, off): (&mut Vec<Rgb>, &mut Rgb),
) {
    let i = f.element;
    let [first_pct, last_pct, flash_pct] = pcts;
    grid(("oe_lights", i)).show(ui, |ui| {
        f.source_row(ui, "Source", 0, source);
        ui.label("");
        let mut divide = max_source.is_some();
        if ui
            .checkbox(&mut divide, "Divide by a maximum")
            .on_hover_text("Off: the source is already 0..100 %")
            .changed()
        {
            *max_source = divide.then_some(Source::Common(CommonChannel::MaxRpm));
        }
        ui.end_row();
        if let Some(m) = max_source {
            f.source_row(ui, "Maximum", 1, m);
        }
        ui.label("Lights");
        ui.add(egui::DragValue::new(count).range(1..=30));
        ui.end_row();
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
        ui.label("Off colour");
        rgb(ui, off);
        ui.end_row();
    });
    colour_list(ui, colors, i);
}

/// A steering wheel: sources, lock and colours.
fn wheel_props(
    ui: &mut egui::Ui,
    f: &mut Fields,
    source: &mut Source,
    lock_source: &mut Option<Source>,
    lock_deg: &mut f32,
    (color, marker): (&mut Rgb, &mut Rgb),
    rim_width: &mut f32,
) {
    grid(("oe_wheel", f.element)).show(ui, |ui| {
        f.source_row(ui, "Steering", 0, source);
        ui.label("");
        let mut from_source = lock_source.is_some();
        if ui
            .checkbox(&mut from_source, "Lock from a source")
            .on_hover_text(
                "On: the lock comes from the game, else from the per-car table in                          Settings. Off, or no value: the default lock below.",
            )
            .changed()
        {
            *lock_source = from_source.then_some(Source::Common(CommonChannel::SteeringLock));
        }
        ui.end_row();
        if let Some(l) = lock_source {
            f.source_row(ui, "Lock", 1, l);
        }
        ui.label("Default lock (°)")
            .on_hover_text("Lock-to-lock rotation when the source gives none");
        ui.add(egui::DragValue::new(lock_deg).range(90.0..=1440.0).speed(2.0));
        ui.end_row();
        ui.label("Colour");
        rgb(ui, color);
        ui.end_row();
        ui.label("Marker colour");
        rgb(ui, marker);
        ui.end_row();
        ui.label("Rim width");
        ui.add(egui::DragValue::new(rim_width).range(1.0..=20.0).speed(0.1));
        ui.end_row();
    });
}

/// A two-column grid for label and control rows.
fn grid(id: impl std::hash::Hash + std::fmt::Debug) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([10.0, 6.0])
        .min_col_width(90.0)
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
    ui.label("Position");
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
    ui.end_row();
    ui.label("Size");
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
    ui.end_row();
}

/// Text size, weight, alignment and colour.
fn text_rows(ui: &mut egui::Ui, px: &mut f32, bold: &mut bool, align: &mut Align, color: &mut Rgb) {
    ui.label("Text size");
    ui.horizontal(|ui| {
        ui.add(
            egui::DragValue::new(px)
                .range(4.0..=200.0)
                .speed(0.2)
                .suffix(" px"),
        );
        ui.checkbox(bold, "Bold");
    });
    ui.end_row();
    ui.label("Align");
    ui.horizontal(|ui| {
        ui.selectable_value(align, Align::Left, "Left");
        ui.selectable_value(align, Align::Center, "Centre");
        ui.selectable_value(align, Align::Right, "Right");
    });
    ui.end_row();
    ui.label("Colour");
    rgb(ui, color);
    ui.end_row();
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
    ui.label("Format");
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
    ui.end_row();
    ui.label("Decimals");
    ui.add(egui::DragValue::new(&mut f.decimals).range(0..=6));
    ui.end_row();
    ui.label("Prefix");
    ui.add(egui::TextEdit::singleline(&mut f.prefix).desired_width(120.0));
    ui.end_row();
    ui.label("Suffix");
    ui.add(egui::TextEdit::singleline(&mut f.suffix).desired_width(120.0));
    ui.end_row();
}

/// Colours by value: add, edit, remove.
fn thresholds_list(ui: &mut egui::Ui, list: &mut Vec<Threshold>, i: usize) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong("Colour by value");
        if ui.small_button("Add").clicked() {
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
                if ui.small_button("Remove").clicked() {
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
        if ui.small_button("Add").clicked() {
            colors.push(colors.last().copied().unwrap_or(Rgb::WHITE));
        }
    });
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        for (k, c) in colors.iter_mut().enumerate() {
            ui.push_id(("oe_colour", i, k), |ui| {
                rgb(ui, c);
                if ui.small_button("x").on_hover_text("Remove").clicked() {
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
        ui.label(label);
        self.picker
            .source_combo(ui, ("oe_source", self.element, slot), source, self.computed);
        ui.end_row();
    }

    /// Lines of a graph: source, colour, width; add and remove.
    fn graph_lines(&mut self, ui: &mut egui::Ui, lines: &mut Vec<GraphLine>) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Lines");
            if ui.small_button("Add").clicked() {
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
                if ui.small_button("x").on_hover_text("Remove").clicked() {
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
