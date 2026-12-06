//! Animated sample values for showing a widget without a running game
//! (placing overlays, previews in the viewer).
//!
//! Every source gets a plausible value from the time `t` in seconds: the car
//! runs up through six gears again and again, throttle and brake take turns,
//! game channels and timing values follow slow sines. Computed channels are
//! evaluated from those with the widget's own formulas. Graph sources get a
//! history made of the same functions at earlier times, so graphs move too.

use std::f64::consts::TAU;

use tl_analysis::CommonChannel;

use crate::compile::CompiledWidget;
use crate::draw::Values;
use crate::eval::{
    History, computed_index, computed_value, eval_in_order, graph_histories, history_of, time_back,
    update_histories, whole_steps,
};
use crate::source::{Source, TimingValue};
use crate::widget::Widget;

/// Samples per second of the graph histories.
pub const SAMPLE_HZ: f32 = 20.0;
/// Highest engine speed of the sample car.
pub const SAMPLE_MAX_RPM: f32 = 8000.0;

const IDLE_RPM: f32 = 2000.0;
const TOP_SPEED: f32 = 250.0;
const GEARS: f64 = 6.0;
/// Seconds from idle to the limiter in one gear.
const GEAR_S: f64 = 1.5;
/// Period of one throttle and brake cycle.
const PEDAL_S: f64 = 6.0;
const STEERING_S: f64 = 4.0;
/// Period of the slow sines of game channels and timing values.
const SLOW_S: f64 = 10.0;
const DELTA_S: f64 = 8.0;
/// Seconds of the sample reference time.
const REFERENCE_S: f64 = 120.0;
/// The sample run time restarts after this many seconds.
const RUN_S: f64 = 100.0;

/// Where the values of one history come from, found once in
/// [`SampleValues::new`].
enum Slot {
    /// A leaf source, sampled at the time of each value.
    Leaf(Source),
    /// A computed channel: its place in the evaluation order, if it has one.
    Computed(Option<usize>),
}

/// Sample values for one widget. See the module docs.
pub struct SampleValues {
    t: f64,
    compiled: CompiledWidget,
    /// Current values of the computed channels, in `compiled.order()`.
    computed: Vec<Option<f32>>,
    /// The same for an earlier time, while filling histories.
    scratch: Vec<Option<f32>>,
    histories: Vec<History>,
    /// One per history.
    slots: Vec<Slot>,
}

impl SampleValues {
    /// Sample values for `widget` at time 0. Invalid computed channels have
    /// no value. Histories are as long as the widget's graphs need at
    /// [`SAMPLE_HZ`].
    pub fn new(widget: &Widget) -> Self {
        let (compiled, _errors) = widget.compile();
        let n = compiled.order().len();
        let histories = graph_histories(widget, SAMPLE_HZ);
        let slots = histories
            .iter()
            .map(|h| match &h.source {
                Source::Computed(name) => Slot::Computed(computed_index(compiled.order(), name)),
                other => Slot::Leaf(other.clone()),
            })
            .collect();
        let mut v = Self {
            t: 0.0,
            compiled,
            computed: vec![None; n],
            scratch: vec![None; n],
            histories,
            slots,
        };
        v.set_time(0.0);
        v
    }

    /// Moves the values to time `t` (seconds) and fills the histories with
    /// the values of the last samples up to `t`. Does not allocate.
    ///
    /// A move forward by whole samples ([`SAMPLE_HZ`]) keeps the older
    /// values and makes only the new ones; any other move makes all of
    /// them. The kept values were made for times that can differ from the
    /// new grid by float rounding, which is far below what shows.
    pub fn set_time(&mut self, t: f64) {
        let hz = f64::from(SAMPLE_HZ);
        let steps = whole_steps(self.t, t, hz);
        self.t = t;
        let order = self.compiled.order();
        eval_in_order(order, &|s| sample(s, t), &mut self.computed);
        let Self {
            histories,
            scratch,
            slots,
            ..
        } = self;
        // The `back` whose computed channels are in `scratch`.
        let mut evaluated = None;
        update_histories(histories, steps, &mut |back, h| {
            let ti = time_back(t, back, hz);
            match &slots[h] {
                Slot::Leaf(source) => sample(source, ti),
                Slot::Computed(k) => {
                    if evaluated != Some(back) {
                        eval_in_order(order, &|s| sample(s, ti), scratch);
                        evaluated = Some(back);
                    }
                    scratch[(*k)?]
                }
            }
        });
    }

    /// The time the values are for.
    pub fn time(&self) -> f64 {
        self.t
    }
}

impl Values for SampleValues {
    fn get(&self, s: &Source) -> Option<f32> {
        match s {
            Source::Computed(name) => computed_value(self.compiled.order(), &self.computed, name),
            other => sample(other, self.t),
        }
    }

    fn history(&self, s: &Source) -> &[f32] {
        history_of(&self.histories, s)
    }
}

/// The sample value of a leaf source at time `t`.
fn sample(s: &Source, t: f64) -> Option<f32> {
    let v = match s {
        Source::Common(c) => common(*c, t),
        Source::Channel { name, .. } => slow(t, phase_of(name)),
        Source::Computed(_) => return None,
        Source::Timing(timing) => match timing {
            TimingValue::Delta => sample_delta(t),
            TimingValue::Predicted => (REFERENCE_S + f64::from(sample_delta(t))) as f32,
            TimingValue::RunTime => t.rem_euclid(RUN_S) as f32,
            TimingValue::Reference => REFERENCE_S as f32,
        },
    };
    v.is_finite().then_some(v)
}

/// Sample delta, within plus and minus half a second.
fn sample_delta(t: f64) -> f32 {
    (0.5 * (TAU * t / DELTA_S).sin()) as f32
}

fn common(c: CommonChannel, t: f64) -> f32 {
    // 0..6: the gear below it and how far up the rev range it is.
    let run = (t / GEAR_S).rem_euclid(GEARS);
    // `rem_euclid` can round up to `GEARS` for tiny negative inputs.
    let run = if run < GEARS { run } else { 0.0 };
    let gear = run.floor();
    let revs = (run - gear) as f32;
    let pedal = (TAU * t / PEDAL_S).sin() as f32;
    match c {
        CommonChannel::Speed => TOP_SPEED * (run / GEARS) as f32,
        CommonChannel::Gear => gear as f32 + 1.0,
        CommonChannel::Rpm => IDLE_RPM + (SAMPLE_MAX_RPM - IDLE_RPM) * revs,
        CommonChannel::MaxRpm => SAMPLE_MAX_RPM,
        CommonChannel::Throttle => 100.0 * pedal.max(0.0),
        CommonChannel::Brake => 100.0 * (-pedal).max(0.0),
        CommonChannel::Clutch => 0.0,
        CommonChannel::Steering => (TAU * t / STEERING_S).sin() as f32,
        CommonChannel::Fuel => 40.0,
        CommonChannel::WaterTemp => 90.0,
        CommonChannel::SteeringLock => 540.0,
    }
}

/// A slow sine from 0 to 100, shifted by `phase` (radians).
fn slow(t: f64, phase: f64) -> f32 {
    (50.0 + 50.0 * (TAU * t / SLOW_S + phase).sin()) as f32
}

/// A phase that differs between names, so channels do not move together.
fn phase_of(name: &str) -> f64 {
    let sum = name
        .bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
    f64::from(sum % 628) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::{Computed, Element, ElementKind, GraphLine};
    use crate::{Rgb, URect};

    fn com(c: CommonChannel) -> Source {
        Source::Common(c)
    }

    fn graph(source: Source, seconds: f32) -> Element {
        Element {
            rect: URect::default(),
            kind: ElementKind::Graph {
                sources: vec![GraphLine {
                    source,
                    color: Rgb::WHITE,
                    width: 1.0,
                }],
                seconds,
                min: 0.0,
                max: 100.0,
                grid: false,
            },
        }
    }

    fn widget(computed: &[(&str, &str)], elements: Vec<Element>) -> Widget {
        Widget {
            computed: computed
                .iter()
                .map(|(n, f)| Computed {
                    name: n.to_string(),
                    formula: f.to_string(),
                })
                .collect(),
            elements,
            ..Widget::default()
        }
    }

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
}
