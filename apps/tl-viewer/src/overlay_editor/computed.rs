//! The "Computed channels" list: names, formulas with their parse result
//! and sample value, inserting channels, renaming with references.

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Color32, Pos2, RichText, Stroke, Vec2};
use tl_analysis::CommonChannel;
use tl_widgets::{
    CompileError, Computed, ElementKind, Func, MISSING, Source, TimingValue, Values, Widget,
};

use super::picker::{Picker, formula_text};

const ERROR: Color32 = Color32::from_rgb(0xff, 0x70, 0x70);

/// Why `name` cannot name a computed channel of `w` other than channel
/// `index`, if it cannot.
pub fn name_problem(w: &Widget, index: usize, name: &str) -> Option<String> {
    let mut chars = name.chars();
    let ident = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    let problem = if !ident {
        "use only letters, digits and '_', starting with a letter or '_'"
    } else if CommonChannel::from_key(name).is_some() {
        "a common channel has this name"
    } else if TimingValue::from_key(name).is_some() {
        "a timing value has this name"
    } else if Func::from_name(name).is_some() {
        "a function has this name"
    } else if w
        .computed
        .iter()
        .enumerate()
        .any(|(i, c)| i != index && c.name == name)
    {
        "another computed channel has this name"
    } else {
        return None;
    };
    Some(format!("'{name}' cannot be used: {problem}."))
}

/// A name for a new computed channel that no other channel uses.
pub fn unique_name(w: &Widget) -> String {
    (1..)
        .map(|n| format!("channel{n}"))
        .find(|n| w.computed.iter().all(|c| &c.name != n))
        .unwrap_or_default()
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `formula` with every use of the computed channel `old` written as `new`.
/// Game channels in braces, numbers and function names are left alone.
pub fn replace_name(formula: &str, old: &str, new: &str) -> String {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c == '{' {
            // A game channel: copied up to and including the closing brace.
            i = chars[i..]
                .iter()
                .position(|&c| c == '}')
                .map_or(chars.len(), |n| i + n + 1);
        } else if c.is_ascii_digit() || c == '.' {
            // A number, with its exponent and anything stuck to it.
            i += 1;
            while i < chars.len() {
                let d = chars[i];
                let sign = matches!(d, '+' | '-') && matches!(chars[i - 1], 'e' | 'E');
                if d.is_ascii_digit() || d == '.' || is_name_char(d) || sign {
                    i += 1;
                } else {
                    break;
                }
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            while i < chars.len() && is_name_char(chars[i]) {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            let call = chars[i..].iter().find(|c| !c.is_whitespace()) == Some(&'(');
            if name == old && !call {
                out.push_str(new);
                continue;
            }
        } else {
            i += 1;
        }
        out.extend(&chars[start..i]);
    }
    out
}

/// Rename computed channel `index` of `w` to `new`, and every formula and
/// element source that uses it.
pub fn rename_computed(w: &mut Widget, index: usize, new: &str) {
    let Some(c) = w.computed.get_mut(index) else {
        return;
    };
    let old = std::mem::replace(&mut c.name, new.to_string());
    for c in &mut w.computed {
        c.formula = replace_name(&c.formula, &old, new);
    }
    let fix = |s: &mut Source| {
        if matches!(s, Source::Computed(n) if *n == old) {
            *s = Source::Computed(new.to_string());
        }
    };
    for e in &mut w.elements {
        match &mut e.kind {
            ElementKind::Label { .. } => {}
            ElementKind::Value { source, .. } | ElementKind::Bar { source, .. } => fix(source),
            ElementKind::Graph { sources, .. } => {
                sources.iter_mut().for_each(|l| fix(&mut l.source))
            }
            ElementKind::ShiftLights {
                source, max_source, ..
            } => {
                fix(source);
                if let Some(m) = max_source {
                    fix(m);
                }
            }
            ElementKind::SteeringWheel {
                source,
                lock_source,
                ..
            } => {
                fix(source);
                if let Some(l) = lock_source {
                    fix(l);
                }
            }
        }
    }
}

/// `text` with the characters `start..end` (character indices, clamped)
/// replaced by `insert`, and the character index just after the insert.
pub fn insert_text(text: &str, start: usize, end: usize, insert: &str) -> (String, usize) {
    let len = text.chars().count();
    let (a, b) = (start.min(end).min(len), start.max(end).min(len));
    let mut out: String = text.chars().take(a).collect();
    out.push_str(insert);
    let cursor = out.chars().count();
    out.extend(text.chars().skip(b));
    (out, cursor)
}

/// Insert `insert` at the cursor (replacing the selection) of the text
/// edit `id`, or at the end when it never had a cursor, and focus it.
fn insert_at_cursor(ctx: &egui::Context, id: egui::Id, text: &mut String, insert: &str) {
    let state = TextEditState::load(ctx, id);
    let len = text.chars().count();
    let (a, b) = state
        .as_ref()
        .and_then(|s| s.cursor.char_range())
        .map_or((len, len), |r| {
            let [x, y] = r.sorted_cursors();
            (x.index.0, y.index.0)
        });
    let (new, cursor) = insert_text(text, a, b, insert);
    *text = new;
    let mut state = state.unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(CCursorRange::one(CCursor::new(cursor))));
    state.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

/// State of the list between frames.
#[derive(Default)]
pub struct ComputedPanel {
    /// Name being typed (channel index and text); applied when the field
    /// loses focus.
    name_edit: Option<(usize, String)>,
    /// Why the last rename was refused.
    message: Option<String>,
}

impl ComputedPanel {
    /// Forget names being typed (another widget was opened, or undo).
    pub fn reset(&mut self) {
        self.name_edit = None;
        self.message = None;
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut Widget,
        errors: &[CompileError],
        values: &dyn Values,
        picker: &mut Picker,
    ) {
        ui.horizontal(|ui| {
            ui.heading("Computed channels");
            if ui
                .button("Add")
                .on_hover_text("A channel calculated from others with a formula")
                .clicked()
            {
                w.computed.push(Computed {
                    name: unique_name(w),
                    formula: "0".into(),
                });
            }
        });
        if w.computed.is_empty() {
            ui.weak("Formulas such as throttle - brake or speed / 3.6.");
        }
        let mut remove = None;
        for i in 0..w.computed.len() {
            ui.separator();
            if self.row(ui, w, i, errors, values, picker) {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            w.computed.remove(i);
            self.name_edit = None;
        }
        if let Some(m) = &self.message {
            ui.colored_label(ERROR, m);
        }
        ui.add_space(4.0);
        ui.small(FORMULA_HELP);
    }

    /// One channel; returns whether it is to be deleted.
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        w: &mut Widget,
        i: usize,
        errors: &[CompileError],
        values: &dyn Values,
        picker: &mut Picker,
    ) -> bool {
        let formula_id = ui.make_persistent_id(("oe_formula", i));
        let mut delete = false;
        ui.horizontal(|ui| {
            let mut name = match &self.name_edit {
                Some((j, text)) if *j == i => text.clone(),
                _ => w.computed[i].name.clone(),
            };
            let r = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .desired_width(110.0)
                    .hint_text("name"),
            );
            if r.has_focus() {
                self.name_edit = Some((i, name.clone()));
            }
            if r.lost_focus() {
                self.name_edit = None;
                self.rename(w, i, name.trim());
            }
            let value = values.get(&Source::Computed(w.computed[i].name.clone()));
            let text = value.map_or_else(|| MISSING.to_string(), |v| format!("{v:.3}"));
            ui.label(RichText::new(format!("= {text}")).monospace())
                .on_hover_text("Current sample value");
            let others: Vec<String> = w
                .computed
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, c)| c.name.clone())
                .collect();
            if let Some(s) = picker.insert_menu(ui, &others) {
                insert_at_cursor(
                    ui.ctx(),
                    formula_id,
                    &mut w.computed[i].formula,
                    &formula_text(&s),
                );
            }
            if ui.small_button("Delete").clicked() {
                delete = true;
            }
        });
        let out = egui::TextEdit::singleline(&mut w.computed[i].formula)
            .id(formula_id)
            .code_editor()
            .desired_width(f32::INFINITY)
            .hint_text("formula, e.g. throttle - brake")
            .show(ui);
        let name = &w.computed[i].name;
        if let Some(e) = errors.iter().find(|e| &e.channel == name) {
            if let Some(col) = e.column {
                underline(ui, &out, &w.computed[i].formula, col);
                ui.colored_label(ERROR, format!("At character {}: {}", col + 1, e.message));
            } else {
                ui.colored_label(ERROR, &e.message);
            }
        }
        delete
    }

    /// Apply a typed name: rename the channel and its uses, or explain why
    /// the name is refused.
    fn rename(&mut self, w: &mut Widget, i: usize, new: &str) {
        if w.computed.get(i).is_none_or(|c| c.name == new) {
            return;
        }
        match name_problem(w, i, new) {
            Some(p) => self.message = Some(p),
            None => {
                rename_computed(w, i, new);
                self.message = None;
            }
        }
    }
}

/// Red line under the character at `col` of a formula field.
fn underline(ui: &egui::Ui, out: &egui::text_edit::TextEditOutput, text: &str, col: usize) {
    let len = text.chars().count();
    let at = out.galley.pos_from_cursor(CCursor::new(col.min(len)));
    let right = if col < len {
        out.galley.pos_from_cursor(CCursor::new(col + 1)).left()
    } else {
        at.left() + 6.0
    };
    let base = out.galley_pos.to_vec2();
    let y = base.y + at.bottom() + 1.0;
    let (x0, x1) = (base.x + at.left(), base.x + right.max(at.left() + 4.0));
    ui.painter()
        .with_clip_rect(out.text_clip_rect.expand2(Vec2::new(0.0, 3.0)))
        .line_segment(
            [Pos2::new(x0, y), Pos2::new(x1, y)],
            Stroke::new(2.0, ERROR),
        );
}

const FORMULA_HELP: &str = "Common channels by name (speed, rpm, max_rpm, throttle, ...), game channels in braces ({acr:wheel_load FL}), other computed channels by name; + - * / and parentheses; abs(x), min(a, b), max(a, b), clamp(x, lo, hi).";

#[cfg(test)]
mod tests {
    use tl_widgets::{Element, GraphLine, Rgb, URect};

    use super::*;

    fn computed(name: &str, formula: &str) -> Computed {
        Computed {
            name: name.into(),
            formula: formula.into(),
        }
    }

    #[test]
    fn replace_name_touches_only_that_name() {
        let f = "bal + bal2 * {acr:bal} - abs(bal) + 1e3 / (bal)";
        assert_eq!(
            replace_name(f, "bal", "balance"),
            "balance + bal2 * {acr:bal} - abs(balance) + 1e3 / (balance)"
        );
        // A computed channel cannot be named like a function, but a call is
        // never a channel either.
        assert_eq!(replace_name("abs(1) + abs", "abs", "x"), "abs(1) + x");
        // Numbers with exponents and junk after them are not names.
        assert_eq!(replace_name("2e3 + e3 + 1e-3", "e3", "y"), "2e3 + y + 1e-3");
        // Unclosed braces and other characters are kept.
        assert_eq!(replace_name("a + {acr:a", "a", "b"), "b + {acr:a");
        assert_eq!(replace_name("", "a", "b"), "");
        assert_eq!(replace_name("ä + a", "a", "b"), "ä + b");
    }

    #[test]
    fn rename_updates_formulas_and_element_sources() {
        let c = |n: &str| Source::Computed(n.into());
        let mut w = Widget {
            computed: vec![
                computed("bal", "throttle - brake"),
                computed("twice", "bal * 2"),
                computed("other", "speed"),
            ],
            ..Widget::default()
        };
        let el = |kind| Element {
            rect: URect::default(),
            kind,
        };
        w.elements.push(el(ElementKind::Value {
            source: c("bal"),
            format: Default::default(),
            px: 16.0,
            bold: false,
            align: Default::default(),
            color: Rgb::WHITE,
            thresholds: Vec::new(),
        }));
        w.elements.push(el(ElementKind::Graph {
            sources: vec![
                GraphLine {
                    source: c("bal"),
                    color: Rgb::WHITE,
                    width: 1.0,
                },
                GraphLine {
                    source: c("other"),
                    color: Rgb::WHITE,
                    width: 1.0,
                },
            ],
            seconds: 10.0,
            min: 0.0,
            max: 1.0,
            grid: false,
        }));
        w.elements.push(el(ElementKind::ShiftLights {
            source: c("twice"),
            max_source: Some(c("bal")),
            count: 5,
            first_pct: 1.0,
            last_pct: 2.0,
            flash_pct: 3.0,
            colors: Vec::new(),
            off: Rgb::BLACK,
        }));
        w.elements.push(el(ElementKind::SteeringWheel {
            source: c("bal"),
            lock_source: Some(c("bal")),
            lock_deg: 540.0,
            color: Rgb::WHITE,
            marker: Rgb::WHITE,
            rim_width: 4.0,
        }));

        rename_computed(&mut w, 0, "balance");

        assert_eq!(w.computed[0], computed("balance", "throttle - brake"));
        assert_eq!(w.computed[1].formula, "balance * 2");
        assert_eq!(w.computed[2], computed("other", "speed"));
        let ElementKind::Value { source, .. } = &w.elements[0].kind else {
            unreachable!()
        };
        assert_eq!(*source, c("balance"));
        let ElementKind::Graph { sources, .. } = &w.elements[1].kind else {
            unreachable!()
        };
        assert_eq!(sources[0].source, c("balance"));
        assert_eq!(sources[1].source, c("other"));
        let ElementKind::ShiftLights {
            source, max_source, ..
        } = &w.elements[2].kind
        else {
            unreachable!()
        };
        assert_eq!(*source, c("twice"));
        assert_eq!(*max_source, Some(c("balance")));
        let ElementKind::SteeringWheel {
            source,
            lock_source,
            ..
        } = &w.elements[3].kind
        else {
            unreachable!()
        };
        assert_eq!(*source, c("balance"));
        assert_eq!(*lock_source, Some(c("balance")));
        // Still a valid widget.
        assert!(w.compile().1.is_empty());
    }

    #[test]
    fn names_are_checked() {
        let w = Widget {
            computed: vec![computed("a", "1"), computed("b", "2")],
            ..Widget::default()
        };
        assert_eq!(name_problem(&w, 0, "a"), None, "its own name");
        assert_eq!(name_problem(&w, 0, "c_1"), None);
        for bad in ["b", "rpm", "delta", "clamp", "1x", "", "a b", "ä"] {
            assert!(name_problem(&w, 0, bad).is_some(), "{bad:?}");
        }
        assert_eq!(unique_name(&w), "channel1");
        let w = Widget {
            computed: vec![computed("channel1", "1")],
            ..Widget::default()
        };
        assert_eq!(unique_name(&w), "channel2");
    }

    #[test]
    fn text_is_inserted_at_the_cursor() {
        assert_eq!(
            insert_text("a + b", 4, 4, "{acr:x}"),
            ("a + {acr:x}b".into(), 11)
        );
        // A selection is replaced, in either direction.
        assert_eq!(insert_text("a + b", 5, 4, "rpm"), ("a + rpm".into(), 7));
        // Out of range: at the end.
        assert_eq!(insert_text("ab", 9, 9, "c"), ("abc".into(), 3));
        // Character indices, not bytes.
        assert_eq!(insert_text("°a", 1, 1, "x"), ("°xa".into(), 2));
    }
}
