use tl_analysis::CommonChannel;

use super::*;

fn full_widget() -> Widget {
    let rpm = Source::Common(CommonChannel::Rpm);
    let load = Source::Channel {
        game: "acr".into(),
        name: "wheel_load FL".into(),
    };
    let th = vec![
        Threshold {
            at: 0.0,
            color: Rgb(0, 255, 0),
        },
        Threshold {
            at: 50.0,
            color: Rgb(255, 0, 0),
        },
    ];
    let el = |kind| Element {
        rect: URect {
            x: 1.0,
            y: 2.0,
            w: 30.0,
            h: 12.5,
        },
        kind,
    };
    Widget {
        id: 7,
        name: "Test".into(),
        enabled: false,
        games: vec!["acr".into()],
        size: Size { w: 300.0, h: 90.0 },
        background: Rgba(1, 2, 3, 4),
        radius: 8.0,
        redraw_hz: 30,
        computed: vec![Computed {
            name: "balance".into(),
            formula: "throttle - brake".into(),
        }],
        elements: vec![
            el(ElementKind::Label {
                text: "RPM".into(),
                px: 12.0,
                bold: true,
                color: Rgb(9, 9, 9),
                align: Align::Center,
            }),
            el(ElementKind::Value {
                source: rpm.clone(),
                format: Format {
                    decimals: 1,
                    prefix: "<".into(),
                    suffix: " rpm".into(),
                    style: FormatStyle::Delta,
                },
                px: 20.0,
                bold: true,
                align: Align::Right,
                color: Rgb(5, 6, 7),
                thresholds: th.clone(),
            }),
            el(ElementKind::Bar {
                source: Source::Computed("balance".into()),
                min: -1.0,
                max: 1.0,
                orientation: Orientation::Vertical,
                color: Rgb(1, 1, 1),
                background: Rgb(2, 2, 2),
                thresholds: th,
            }),
            el(ElementKind::Graph {
                sources: vec![
                    GraphLine {
                        source: load,
                        color: Rgb(3, 3, 3),
                        width: 2.0,
                    },
                    GraphLine {
                        source: Source::Timing(TimingValue::Delta),
                        color: Rgb(4, 4, 4),
                        width: 1.5,
                    },
                ],
                seconds: 5.0,
                min: -10.0,
                max: 10.0,
                grid: true,
            }),
            el(ElementKind::ShiftLights {
                source: rpm,
                max_source: None,
                count: 8,
                first_pct: 60.0,
                last_pct: 90.0,
                flash_pct: 97.0,
                colors: vec![Rgb(0, 255, 0), Rgb(255, 0, 0)],
                off: Rgb(10, 10, 10),
            }),
            el(ElementKind::SteeringWheel {
                source: Source::Common(CommonChannel::Steering),
                lock_source: None,
                lock_deg: 720.0,
                color: Rgb(1, 2, 3),
                marker: Rgb(4, 5, 6),
                rim_width: 3.5,
            }),
            el(ElementKind::SteeringWheel {
                source: Source::Computed("balance".into()),
                lock_source: Some(Source::Common(CommonChannel::SteeringLock)),
                lock_deg: 540.0,
                color: Rgb::WHITE,
                marker: Rgb(0xff, 0x60, 0x20),
                rim_width: 4.0,
            }),
        ],
    }
}

#[test]
fn toml_round_trip() {
    let w = full_widget();
    let text = toml::to_string_pretty(&w).unwrap();
    let back: Widget = toml::from_str(&text).unwrap();
    assert_eq!(w, back, "{text}");
}

#[test]
fn minimal_widget_gets_defaults() {
    let w: Widget = toml::from_str("id = 3\nname = \"x\"").unwrap();
    assert_eq!(w.id, 3);
    assert_eq!(w.name, "x");
    assert!(w.enabled);
    assert!(w.games.is_empty());
    assert_eq!(w.redraw_hz, 20);
    assert!(w.elements.is_empty());
    assert!(w.shows_for("anything"));
}

#[test]
fn unknown_keys_are_ignored() {
    let text = r##"
id = 1
name = "x"
future = true
[[elements]]
kind = "label"
text = "hi"
extra = 5
"##;
    let w: Widget = toml::from_str(text).unwrap();
    assert_eq!(w.elements.len(), 1);
    assert!(matches!(&w.elements[0].kind, ElementKind::Label { text, .. } if text == "hi"));
}

#[test]
fn shift_lights_defaults() {
    let text = "[[elements]]\nkind = \"shift_lights\"\n";
    let w: Widget = toml::from_str(text).unwrap();
    let ElementKind::ShiftLights {
        source, max_source, ..
    } = &w.elements[0].kind
    else {
        panic!("wrong kind");
    };
    assert_eq!(*source, Source::Common(CommonChannel::Rpm));
    assert_eq!(*max_source, Some(Source::Common(CommonChannel::MaxRpm)));
}

#[test]
fn steering_wheel_defaults() {
    let text = "[[elements]]\nkind = \"steering_wheel\"\n";
    let w: Widget = toml::from_str(text).unwrap();
    assert_eq!(
        w.elements[0].kind,
        ElementKind::SteeringWheel {
            source: Source::Common(CommonChannel::Steering),
            lock_source: Some(Source::Common(CommonChannel::SteeringLock)),
            lock_deg: 540.0,
            color: Rgb::WHITE,
            marker: Rgb(0xff, 0x60, 0x20),
            rim_width: 4.0,
        }
    );
    assert_eq!(
        w.sources(),
        vec![
            Source::Common(CommonChannel::Steering),
            Source::Common(CommonChannel::SteeringLock)
        ]
    );
    // An empty lock source means none, and only the fields given change.
    let text = "[[elements]]\nkind = \"steering_wheel\"\nlock_source = \"\"\nlock_deg = 900.0\n";
    let w: Widget = toml::from_str(text).unwrap();
    let ElementKind::SteeringWheel {
        lock_source,
        lock_deg,
        rim_width,
        ..
    } = &w.elements[0].kind
    else {
        panic!("wrong kind");
    };
    assert_eq!((lock_source, *lock_deg, *rim_width), (&None, 900.0, 4.0));
    assert_eq!(w.sources(), vec![Source::Common(CommonChannel::Steering)]);
}

#[test]
fn source_text_round_trip() {
    let all = [
        Source::Common(CommonChannel::MaxRpm),
        Source::Channel {
            game: "acr".into(),
            name: "wheel_load FL".into(),
        },
        Source::Channel {
            game: "lmu".into(),
            name: "a:b c".into(),
        },
        Source::Computed("balance".into()),
        Source::Timing(TimingValue::RunTime),
    ];
    for s in all {
        let text = s.to_string();
        assert_eq!(text.parse::<Source>().unwrap(), s, "{text}");
    }
    assert_eq!(Source::Common(CommonChannel::Rpm).to_string(), "common:rpm");
    for bad in [
        "rpm",
        "common:nope",
        "channel:acr",
        "channel::x",
        "timing:x",
        "x:y",
    ] {
        assert!(bad.parse::<Source>().is_err(), "{bad}");
    }
}

#[test]
fn bad_colour_is_an_error() {
    for bad in ["red", "#12345", "#gg0000", "123456", "#1234567"] {
        let text = format!("id = 1\nbackground = \"{bad}\"");
        assert!(toml::from_str::<Widget>(&text).is_err(), "{bad}");
    }
    assert_eq!("#ff8000".parse::<Rgb>().unwrap(), Rgb(255, 128, 0));
    assert_eq!(Rgba(255, 128, 0, 16).to_string(), "#ff800010");
}

#[test]
fn sources_are_unique_and_games_filter() {
    let mut w = full_widget();
    let n = w.sources().len();
    let dup = w.elements[1].clone();
    w.elements.push(dup);
    assert_eq!(w.sources().len(), n);
    assert!(w.sources().contains(&Source::Computed("balance".into())));
    assert!(w.shows_for("acr"));
    assert!(!w.shows_for("lmu"));
}
