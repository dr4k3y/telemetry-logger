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
use crate::source::{Source, TimingValue};
use crate::widget::{ElementKind, Widget};

/// Samples per second of the graph histories.
pub const SAMPLE_HZ: f32 = 20.0;
/// Highest engine speed of the sample car.
pub const SAMPLE_MAX_RPM: f32 = 8000.0;

/// Most values one history keeps (90 s at [`SAMPLE_HZ`]).
const MAX_HISTORY: usize = 1800;
/// Fewest values one history keeps.
const MIN_HISTORY: usize = 2;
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

/// Past values of one graph source, oldest first.
struct History {
    source: Source,
    values: Vec<f32>,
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
}

impl SampleValues {
    /// Sample values for `widget` at time 0. Invalid computed channels have
    /// no value. Histories are as long as the widget's graphs need at
    /// [`SAMPLE_HZ`].
    pub fn new(widget: &Widget) -> Self {
        let (compiled, _errors) = widget.compile();
        let n = compiled.order().len();
        let mut histories: Vec<History> = Vec::new();
        for e in &widget.elements {
            let ElementKind::Graph {
                sources, seconds, ..
            } = &e.kind
            else {
                continue;
            };
            let len = ((seconds * SAMPLE_HZ).ceil().max(MIN_HISTORY as f32)).min(MAX_HISTORY as f32)
                as usize;
            for line in sources {
                match histories.iter_mut().find(|h| h.source == line.source) {
                    Some(h) if h.values.len() < len => h.values.resize(len, f32::NAN),
                    Some(_) => {}
                    None => histories.push(History {
                        source: line.source.clone(),
                        values: vec![f32::NAN; len],
                    }),
                }
            }
        }
        let mut v = Self {
            t: 0.0,
            compiled,
            computed: vec![None; n],
            scratch: vec![None; n],
            histories,
        };
        v.set_time(0.0);
        v
    }

    /// Moves the values to time `t` (seconds) and fills the histories with
    /// the values of the last samples up to `t`. Does not allocate.
    pub fn set_time(&mut self, t: f64) {
        self.t = t;
        eval_computed(&self.compiled, t, &mut self.computed);
        for h in &mut self.histories {
            let last = h.values.len() - 1;
            for (i, slot) in h.values.iter_mut().enumerate() {
                let ti = t - (last - i) as f64 / f64::from(SAMPLE_HZ);
                let v = match &h.source {
                    Source::Computed(name) => {
                        eval_computed(&self.compiled, ti, &mut self.scratch);
                        computed_value(&self.compiled, &self.scratch, name)
                    }
                    other => sample(other, ti),
                };
                *slot = v.unwrap_or(f32::NAN);
            }
        }
    }

    /// The time the values are for.
    pub fn time(&self) -> f64 {
        self.t
    }
}

impl Values for SampleValues {
    fn get(&self, s: &Source) -> Option<f32> {
        match s {
            Source::Computed(name) => computed_value(&self.compiled, &self.computed, name),
            other => sample(other, self.t),
        }
    }

    fn history(&self, s: &Source) -> &[f32] {
        self.histories
            .iter()
            .find(|h| &h.source == s)
            .map_or(&[], |h| h.values.as_slice())
    }
}

/// Evaluates every computed channel at time `t` into `out`, in order.
fn eval_computed(compiled: &CompiledWidget, t: f64, out: &mut [Option<f32>]) {
    let order = compiled.order();
    for i in 0..order.len().min(out.len()) {
        let (done, rest) = out.split_at_mut(i);
        let done: &[Option<f32>] = done;
        rest[0] = order[i].1.eval(&|s: &Source| match s {
            Source::Computed(name) => {
                let k = order[..i].iter().position(|(n, _)| n == name)?;
                done[k]
            }
            other => sample(other, t),
        });
    }
}

fn computed_value(compiled: &CompiledWidget, values: &[Option<f32>], name: &str) -> Option<f32> {
    let i = compiled.order().iter().position(|(n, _)| n == name)?;
    values.get(i).copied().flatten()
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
    use crate::widget::{Computed, Element, GraphLine};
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
}
