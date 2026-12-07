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
mod tests;
