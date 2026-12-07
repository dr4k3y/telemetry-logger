use super::*;
use crate::test_util::{com, graph, widget};

#[test]
fn values_stay_in_their_ranges() {
    let mut v = SampleValues::new(&Widget::default());
    let channel = Source::Channel {
        game: "acr".into(),
        name: "wheel_load FL".into(),
    };
    let mut gears = Vec::new();
    for i in 0..2000 {
        v.set_time(f64::from(i) * 0.013 - 3.0);
        let get = |c| v.get(&com(c)).unwrap();
        let in_range = |c, lo: f32, hi: f32| {
            let x = get(c);
            assert!((lo..=hi).contains(&x), "{c:?} = {x} at {}", v.time());
        };
        in_range(CommonChannel::Speed, 0.0, 250.0);
        in_range(CommonChannel::Rpm, 2000.0, 8000.0);
        in_range(CommonChannel::Gear, 1.0, 6.0);
        in_range(CommonChannel::Throttle, 0.0, 100.0);
        in_range(CommonChannel::Brake, 0.0, 100.0);
        in_range(CommonChannel::Steering, -1.0, 1.0);
        assert_eq!(get(CommonChannel::Gear).fract(), 0.0);
        assert!(get(CommonChannel::Throttle) == 0.0 || get(CommonChannel::Brake) == 0.0);
        assert_eq!(get(CommonChannel::MaxRpm), 8000.0);
        assert_eq!(get(CommonChannel::Clutch), 0.0);
        assert_eq!(get(CommonChannel::Fuel), 40.0);
        assert_eq!(get(CommonChannel::WaterTemp), 90.0);
        let x = v.get(&channel).unwrap();
        assert!((0.0..=100.0).contains(&x), "{x}");
        let d = v.get(&Source::Timing(TimingValue::Delta)).unwrap();
        assert!((-0.5..=0.5).contains(&d), "{d}");
        let r = v.get(&Source::Timing(TimingValue::RunTime)).unwrap();
        assert!((0.0..=100.0).contains(&r), "{r}");
        let reference = v.get(&Source::Timing(TimingValue::Reference)).unwrap();
        assert_eq!(reference, 120.0);
        let p = v.get(&Source::Timing(TimingValue::Predicted)).unwrap();
        assert!((p - reference - d).abs() < 1e-3, "{p}");
        gears.push(get(CommonChannel::Gear) as u8);
    }
    // Every gear comes up; the values move.
    gears.sort_unstable();
    gears.dedup();
    assert_eq!(gears, [1, 2, 3, 4, 5, 6]);
    // Unknown computed channels have no value.
    assert_eq!(v.get(&Source::Computed("nope".into())), None);
}

#[test]
fn computed_channels_are_evaluated() {
    let w = widget(
        &[
            ("balance", "throttle - brake"),
            ("twice", "balance * 2"),
            ("broken", "nope + 1"),
        ],
        Vec::new(),
    );
    let mut v = SampleValues::new(&w);
    for t in [0.5, 2.0, 4.0, 5.5] {
        v.set_time(t);
        let throttle = v.get(&com(CommonChannel::Throttle)).unwrap();
        let brake = v.get(&com(CommonChannel::Brake)).unwrap();
        let balance = v.get(&Source::Computed("balance".into())).unwrap();
        assert_eq!(balance, throttle - brake);
        assert_eq!(
            v.get(&Source::Computed("twice".into())),
            Some(balance * 2.0)
        );
        assert_eq!(v.get(&Source::Computed("broken".into())), None);
    }
}

#[test]
fn histories_hold_the_last_samples() {
    let w = widget(
        &[("balance", "throttle - brake")],
        vec![
            graph(com(CommonChannel::Throttle), 2.0),
            graph(Source::Computed("balance".into()), 1.0),
            // The longer of two graphs of the same source wins.
            graph(Source::Computed("balance".into()), 1.5),
            graph(com(CommonChannel::Speed), 0.0),
        ],
    );
    let mut v = SampleValues::new(&w);
    v.set_time(12.3);
    let throttle = v.history(&com(CommonChannel::Throttle));
    assert_eq!(throttle.len(), 40);
    assert_eq!(
        throttle.last().copied(),
        v.get(&com(CommonChannel::Throttle))
    );
    let first = 12.3 - 39.0 / f64::from(SAMPLE_HZ);
    assert_eq!(
        Some(throttle[0]),
        sample(&com(CommonChannel::Throttle), first)
    );
    let balance = v.history(&Source::Computed("balance".into()));
    assert_eq!(balance.len(), 30);
    assert_eq!(
        balance.last().copied(),
        v.get(&Source::Computed("balance".into()))
    );
    assert_eq!(v.history(&com(CommonChannel::Speed)).len(), 2);
    // Sources without a graph have no history.
    assert!(v.history(&com(CommonChannel::Brake)).is_empty());

    // Moving on keeps the buffers.
    let ptr = v.history(&com(CommonChannel::Throttle)).as_ptr();
    v.set_time(20.0);
    assert_eq!(v.history(&com(CommonChannel::Throttle)).as_ptr(), ptr);
}

/// Asserts that `a` and `b` have the same values and histories, up to
/// float rounding of the history times.
fn assert_same(a: &SampleValues, b: &SampleValues, sources: &[Source]) {
    for s in sources {
        let (x, y) = (a.get(s), b.get(s));
        assert_eq!(x, y, "{s:?} at {}", a.time());
        let (hx, hy) = (a.history(s), b.history(s));
        assert_eq!(hx.len(), hy.len(), "{s:?}");
        for (i, (p, q)) in hx.iter().zip(hy).enumerate() {
            let same = (p.is_nan() && q.is_nan()) || (p - q).abs() < 1e-3;
            assert!(same, "{s:?}[{i}] {p} != {q} at {}", a.time());
        }
    }
}

#[test]
fn moving_on_equals_a_full_rebuild() {
    let w = widget(
        &[("balance", "throttle - brake"), ("twice", "balance * 2")],
        vec![
            graph(com(CommonChannel::Throttle), 2.0),
            graph(com(CommonChannel::Speed), 0.5),
            graph(Source::Computed("twice".into()), 1.0),
            graph(Source::Computed("balance".into()), 3.0),
            graph(Source::Computed("nope".into()), 1.0),
            graph(Source::Timing(TimingValue::Delta), 1.0),
        ],
    );
    let sources = [
        com(CommonChannel::Throttle),
        com(CommonChannel::Speed),
        Source::Computed("twice".into()),
        Source::Computed("balance".into()),
        Source::Computed("nope".into()),
        Source::Timing(TimingValue::Delta),
    ];
    let step = 1.0 / f64::from(SAMPLE_HZ);
    // Off the sample grid, so that no value sits on a jump of the
    // sample functions.
    let start = 10.0123;
    let mut moves = vec![start];
    // One step, then several, then more than a history holds.
    moves.extend([start + step, start + 2.0 * step, start + 7.0 * step]);
    moves.push(start + 7.0 * step + 100.0 * step);
    // A jump, a seek back, a part of a step, the same time again.
    moves.extend([42.0777, 3.0321, 3.0321 + 0.3 * step, 3.0321 + 0.3 * step]);
    // Forward steps again, from a negative time too.
    let mut t = 5.0123;
    for _ in 0..30 {
        moves.push(t);
        t += step;
    }
    t = -1.0123;
    for _ in 0..8 {
        moves.push(t);
        t += step;
    }
    let mut v = SampleValues::new(&w);
    for &t in &moves {
        v.set_time(t);
        let mut fresh = SampleValues::new(&w);
        fresh.set_time(t);
        assert_same(&v, &fresh, &sources);
    }
}

#[test]
fn whole_steps_keep_the_older_values() {
    let w = widget(&[], vec![graph(com(CommonChannel::Throttle), 1.0)]);
    let s = com(CommonChannel::Throttle);
    let mut v = SampleValues::new(&w);
    v.set_time(5.0123);
    // Mark an old value: a move of two steps shifts it by two places.
    v.histories[0].values[10] = 12345.0;
    v.set_time(5.0123 + 2.0 / f64::from(SAMPLE_HZ));
    assert_eq!(v.history(&s)[8], 12345.0);
    // Any other move makes everything again.
    v.set_time(5.0123 + 2.5 / f64::from(SAMPLE_HZ));
    assert!(!v.history(&s).contains(&12345.0));
}
