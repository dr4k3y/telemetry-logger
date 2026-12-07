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
