use super::layout::WIDTH;
use super::*;

fn display_list(f: &DeltaFrame) -> DisplayList {
    let mut out = DisplayList::default();
    display_list_into(f, &mut out);
    out
}

fn values(delta: Option<f64>) -> DeltaValues {
    DeltaValues {
        delta,
        predicted: delta.map(|d| 200.0 + d),
        reference: Some((200.0, "file")),
        final_delta: None,
        new_best: false,
    }
}

#[test]
fn deltas_are_signed_and_coloured() {
    assert_eq!(format_delta(0.4249), "+0.42");
    assert_eq!(format_delta(-1.371), "\u{2212}1.37");
    assert_eq!(format_delta(-75.0), "\u{2212}1:15.000");
    let look = DeltaLook::default();
    let f = frame(&values(Some(-0.5)), &look, 1.0, false);
    assert_eq!(f.main_color, GAIN);
    assert_eq!(f.bar, Some(-0.25));
    let (info, _) = f.info.unwrap();
    assert!(info.contains("ref 3:20.000 (file)"), "{info}");
    assert!(info.contains("pred 3:19.500"), "{info}");
    assert_eq!(frame(&values(Some(3.0)), &look, 1.0, false).bar, Some(1.0));
    assert_eq!(frame(&values(None), &look, 1.0, false).main, "--.--");
}

#[test]
fn size_follows_the_shown_parts_and_scale() {
    let mut look = DeltaLook::default();
    let full = frame(&values(Some(0.1)), &look, 1.0, false);
    look.show_bar = false;
    look.show_reference = false;
    look.show_predicted = false;
    look.show_final = false;
    let bare = frame(&values(Some(0.1)), &look, 1.0, false);
    assert!(bare.height < full.height);
    assert!(bare.info.is_none() && bare.bar.is_none());
    let big = frame(&values(Some(0.1)), &look, 2.0, false);
    assert_eq!(big.width, 2 * bare.width);
}

#[test]
fn no_empty_info_line() {
    let nothing = DeltaValues::default();
    let look = DeltaLook {
        show_reference: false,
        ..DeltaLook::default()
    };
    let f = frame(&nothing, &look, 1.0, false);
    assert_eq!(f.info, None);
    // The size stays the same, so the overlay does not jump.
    let shown = frame(&nothing, &DeltaLook::default(), 1.0, false);
    assert_eq!((f.width, f.height), (shown.width, shown.height));
}

#[test]
fn result_at_the_finish() {
    let look = DeltaLook::default();
    let mut v = values(Some(-0.8));
    v.final_delta = Some(-0.8);
    v.new_best = true;
    let f = frame(&v, &look, 1.0, false);
    assert_eq!(f.main_color, BEST);
    assert!(f.info.unwrap().0.starts_with("new best"));
    // The first finished run has no reference to compare with.
    let first = DeltaValues {
        reference: Some((200.0, "session")),
        new_best: true,
        ..DeltaValues::default()
    };
    assert_eq!(frame(&first, &look, 1.0, false).main, "BEST");
    // Without the result, nothing is shown until the next run.
    let off = DeltaLook {
        show_final: false,
        ..look
    };
    assert_eq!(frame(&v, &off, 1.0, false).main, "--.--");
}

#[test]
fn size_is_known_before_the_frame() {
    let mut look = DeltaLook::default();
    for unit in [1.0, 1.25, 1.5, 2.0, 0.85] {
        for (bar, reference) in [(true, true), (false, true), (true, false), (false, false)] {
            look.show_bar = bar;
            look.show_reference = reference;
            look.show_predicted = reference;
            look.show_final = reference;
            for edit in [false, true] {
                let f = frame(&values(Some(0.3)), &look, unit, edit);
                assert_eq!(size_px(&look, unit), (f.width, f.height));
            }
        }
    }
}

#[test]
fn display_list_follows_the_layout() {
    let look = DeltaLook::default();
    let f = frame(&DeltaValues::SAMPLE, &look, 1.0, false);
    let list = display_list(&f);
    let r = |x: f32, y: f32, w: f32, h: f32| PxRect { x, y, w, h };
    let rect = |r: PxRect, c: Rgb| DrawOp::Rect {
        r,
        color: c.into(),
        radius: 0.0,
    };
    let text = |r: PxRect, t: &str, px: f32, bold: bool, c: Rgb| DrawOp::Text {
        r,
        text: t.into(),
        px,
        bold,
        color: c.into(),
        align: Align::Center,
    };
    let inner = WIDTH - 2.0 * PAD;
    let bar_y = PAD + MAIN_H + BAR_GAP;
    let mid = PAD + inner / 2.0;
    // -0.42 s of a 2 s range fills 21 % of the half bar.
    let len = (inner / 2.0 * 0.21).round();
    let height = bar_y + BAR_H + INFO_H + PAD;
    assert_eq!((list.width, list.height), (f.width, f.height));
    assert_eq!((list.width, list.height), (WIDTH as i32, height as i32));
    assert_eq!(
        list.ops,
        vec![
            rect(r(0.0, 0.0, WIDTH, height), BACKGROUND),
            text(r(PAD, PAD, inner, MAIN_H), "\u{2212}0.42", 40.0, true, GAIN),
            rect(r(PAD, bar_y, inner, BAR_H), BAR_BACK),
            rect(r(mid - len, bar_y, len, BAR_H), GAIN),
            rect(r(mid, bar_y - 2.0, 1.0, BAR_H + 4.0), TEXT),
            text(
                r(PAD, bar_y + BAR_H, inner, INFO_H),
                "ref 3:20.410 (session)   pred 3:19.990",
                13.0,
                false,
                DIM
            ),
        ]
    );
    assert_eq!(corner_px(&f), 8);
}

#[test]
fn display_list_scales_and_shows_the_edit_frame() {
    let look = DeltaLook::default();
    let f = frame(&DeltaValues::SAMPLE, &look, 1.5, true);
    let list = display_list(&f);
    assert_eq!(corner_px(&f), 12);
    // Background, then the edit frame 3 px wide.
    let edges: Vec<PxRect> = list.ops[1..5]
        .iter()
        .map(|op| match op {
            DrawOp::Rect { r, color, .. } => {
                assert_eq!(*color, EDIT.into());
                *r
            }
            other => panic!("{other:?}"),
        })
        .collect();
    let (w, h) = (f.width as f32, f.height as f32);
    assert_eq!(
        edges[0],
        PxRect {
            x: 0.0,
            y: 0.0,
            w,
            h: 3.0
        }
    );
    assert_eq!(
        edges[3],
        PxRect {
            x: w - 3.0,
            y: 0.0,
            w: 3.0,
            h
        }
    );
    // Everything on whole pixels, as the old painting was.
    for op in &list.ops {
        let r = match op {
            DrawOp::Rect { r, .. } | DrawOp::Text { r, .. } => r,
            other => panic!("{other:?}"),
        };
        assert!([r.x, r.y, r.w, r.h].iter().all(|v| v.fract() == 0.0));
    }
    let main = list.ops.iter().find_map(|op| match op {
        DrawOp::Text { text, px, .. } if *px == 60.0 => Some(text.as_str()),
        _ => None,
    });
    assert_eq!(main, Some("\u{2212}0.42"));
}
