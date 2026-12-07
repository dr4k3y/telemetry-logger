use eframe::egui::{Pos2, Rect, Shape, Ui, Vec2};

use super::*;
use crate::tests::util::{click_frames, raw_input, run_frame, run_headless, themed_context};
use crate::theme::icons;

const SIZE: Vec2 = Vec2::new(600.0, 400.0);

/// Draws `f` once, then clicks the point it returned, over three frames.
/// Returns what `f` returned in the frame of the click.
fn click<R>(mut f: impl FnMut(&mut Ui) -> (Pos2, R)) -> R {
    let ctx = themed_context();
    let mut at = Pos2::ZERO;
    run_frame(&ctx, raw_input(SIZE, 0.0, Vec::new()), |ui| at = f(ui).0);
    let mut out = None;
    for (i, events) in click_frames(at).into_iter().enumerate() {
        let t = (i + 1) as f64 / 60.0;
        run_frame(&ctx, raw_input(SIZE, t, events), |ui| out = Some(f(ui).1));
    }
    out.expect("drawn")
}

/// Draws `f` in two frames (grids settle in the second) and returns the
/// shapes of the second.
fn draw_twice(mut f: impl FnMut(&mut Ui)) -> Vec<egui::epaint::ClippedShape> {
    let ctx = themed_context();
    run_frame(&ctx, raw_input(SIZE, 0.0, Vec::new()), &mut f);
    run_frame(&ctx, raw_input(SIZE, 1.0 / 60.0, Vec::new()), f).shapes
}

#[test]
fn section_adds_space_only_below_other_widgets_and_underlines() {
    let mut first = Rect::NOTHING;
    let mut top = 0.0;
    let mut above = Rect::NOTHING;
    let mut second = Rect::NOTHING;
    let mut below = Rect::NOTHING;
    let shapes = draw_twice(|ui| {
        top = ui.max_rect().top();
        first = section(ui, "First").rect;
        above = ui.label("text").rect;
        second = section(ui, "Second").rect;
        below = ui.label("text").rect;
    });
    assert_eq!(first.top(), top);
    // Item spacing (S) and the space above a section (M).
    assert_eq!(second.top() - above.bottom(), S + M);
    // Item spacing and the space under the line.
    assert_eq!(below.top() - second.bottom(), S + S);
    let accent_lines = shapes
        .iter()
        .filter(|s| matches!(&s.shape, Shape::LineSegment { stroke, .. } if stroke.color == ACCENT))
        .count();
    assert_eq!(accent_lines, 2);
}

#[test]
fn collapsing_keeps_the_id_of_a_plain_header() {
    let ctx = themed_context();
    run_frame(&ctx, raw_input(SIZE, 0.0, Vec::new()), |ui| {
        egui::CollapsingHeader::new("Advanced")
            .open(Some(true))
            .show(ui, |_| {});
    });
    let mut shown = Vec::new();
    run_frame(&ctx, raw_input(SIZE, 1.0, Vec::new()), |ui| {
        for title in ["Advanced", "Other"] {
            let r = collapsing(title).show(ui, |_| {});
            shown.push(r.body_returned.is_some());
        }
        let r = collapsing("Open").default_open(true).show(ui, |_| {});
        shown.push(r.body_returned.is_some());
    });
    assert_eq!(shown, [true, false, true]);
}

#[test]
fn form_grid_has_the_label_width_and_the_spacing() {
    let mut left = 0.0;
    let (mut a, mut b) = (Rect::NOTHING, Rect::NOTHING);
    // The same rows with no row gap, for the row height.
    let (mut c, mut d) = (Rect::NOTHING, Rect::NOTHING);
    draw_twice(|ui| {
        left = ui.cursor().left();
        form_grid("test_grid", 90.0).show(ui, |ui| {
            a = row(ui, "A", |ui| ui.label("x").rect);
            b = row(ui, "B", |ui| ui.label("y").rect);
        });
        form_grid("test_grid_tight", 90.0)
            .spacing([FORM_SPACING[0], 0.0])
            .show(ui, |ui| {
                c = row(ui, "A", |ui| ui.label("x").rect);
                d = row(ui, "B", |ui| ui.label("y").rect);
            });
    });
    assert_eq!(a.left(), left + 90.0 + FORM_SPACING[0]);
    assert_eq!(b.left(), a.left());
    let gap = (b.top() - a.top()) - (d.top() - c.top());
    assert_eq!(gap, FORM_SPACING[1]);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tab {
    A,
    B,
}

/// Draws a segmented A/B control over `tab` and returns the centre of the
/// option `at` and whether the control reported a change.
fn tabs(ui: &mut Ui, tab: &mut Tab, at: Tab) -> (Pos2, bool) {
    let mut centre = Pos2::ZERO;
    let r = segmented(ui, tab, |s| {
        for (v, label) in [(Tab::A, "A"), (Tab::B, "B")] {
            let rect = s.option(v, label).rect;
            if v == at {
                centre = rect.center();
            }
        }
    });
    (centre, r.changed())
}

#[test]
fn segmented_sets_the_clicked_option() {
    let mut tab = Tab::A;
    assert!(click(|ui| tabs(ui, &mut tab, Tab::B)));
    assert_eq!(tab, Tab::B);
}

#[test]
fn segmented_click_on_the_chosen_option_changes_nothing() {
    let mut tab = Tab::A;
    assert!(!click(|ui| tabs(ui, &mut tab, Tab::A)));
    assert_eq!(tab, Tab::A);
}

/// Draws a confirmation with a short question and returns a point on the
/// Yes button (`yes`) or the No button, and the answer.
fn confirm(ui: &mut Ui, yes: bool, size: ButtonSize) -> (Pos2, Option<bool>) {
    let r = ui.scope(|ui| confirm_inline(ui, "?", "Yes", "No", size));
    // The buttons are the widest and lowest line: Yes on the left, No on the
    // right.
    let rect = r.response.rect;
    let x = if yes {
        rect.left() + 4.0
    } else {
        rect.right() - 4.0
    };
    (Pos2::new(x, rect.bottom() - 4.0), r.inner)
}

#[test]
fn confirm_inline_answers_yes_and_no() {
    for size in [ButtonSize::Normal, ButtonSize::Row] {
        assert_eq!(click(|ui| confirm(ui, true, size)), Some(true), "{size:?}");
        assert_eq!(
            click(|ui| confirm(ui, false, size)),
            Some(false),
            "{size:?}"
        );
    }
}

#[test]
fn confirm_inline_waits_without_a_click() {
    let ctx = themed_context();
    for i in 0..3 {
        let t = f64::from(i) / 60.0;
        run_frame(&ctx, raw_input(SIZE, t, Vec::new()), |ui| {
            assert_eq!(confirm(ui, true, ButtonSize::Normal).1, None);
        });
    }
}

#[test]
fn row_buttons_have_the_small_button_size() {
    run_headless(|ui| {
        let normal = ui.add(danger_button("Delete")).rect.height();
        let rows = [
            ui.add(danger_button("Delete").size(ButtonSize::Row)),
            ui.add(primary_button("Delete").size(ButtonSize::Row)),
            ui.add(icon_text_button(icons::DELETE, "Delete").size(ButtonSize::Row)),
            ui.add(
                icon_button(icons::DELETE, "Delete")
                    .danger()
                    .size(ButtonSize::Row),
            ),
        ];
        let small = ui.small_button("Delete").rect.height();
        for r in rows {
            assert_eq!(r.rect.height(), small);
        }
        assert!(small < normal, "{small} < {normal}");
    });
}

#[test]
fn every_component_draws() {
    run_headless(|ui| {
        ui.add(primary_button("Save"));
        ui.add_enabled(false, icon_button(icons::UNDO, "Undo"));
        ui.add(icon_text_button(icons::OPEN, "Open").primary());
        empty_state(ui, icons::FOLDER, "No recordings");
        status_spinner(ui, "Listing recordings...");
        for m in [
            Message::Info("done".into()),
            Message::Warn("careful".into()),
            Message::Error("failed".into()),
        ] {
            m.show(ui);
        }
    });
}
