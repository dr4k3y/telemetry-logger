//! Le Mans Ultimate tools.
//!
//! - `tl-dev lmu-sim`: publishes synthetic LMU shared memory under a
//!   simulator name (`Local\tlsim_LMU_Data`) so the logger and viewer can be
//!   tested without the game: laps around a circular track with an out lap
//!   from the pits, a pause and the garage monitor.
//! - `tl-dev lmu-probe`: measures the real game's interface read-only:
//!   telemetry and scoring update rates, torn copies, game state, and the
//!   type and state of the data events (queried without waiting, so other
//!   tools never lose a wake-up).

use std::f64::consts::TAU;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tl_lmu::layout::{
    LAYOUT_SIZE, MAX_VEHICLES, SCORING_OFFSET, Scoring, TELEMETRY_OFFSET, Telemetry,
    VehicleScoring, telemetry_offset, vehicle_scoring_offset,
};
use tl_lmu::{Names, cstr};
use tl_win::time::duration_to_qpc;
use tl_win::{HiResTimer, OwnedMapping, SharedMapping, qpc_frequency, qpc_now};
use zerocopy::{FromBytes, FromZeros, IntoBytes};

pub const DEFAULT_SIM_SCRIPT: &str = "menu:3,live:60,pause:3,live:30,menu:5";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// At the garage monitor (no car).
    Menu(f64),
    Pause(f64),
    Live(f64),
}

fn parse_script(script: &str) -> Result<Vec<Step>> {
    script
        .split(',')
        .map(|item| {
            let (kind, secs) = item
                .trim()
                .split_once(':')
                .with_context(|| format!("bad step {item:?}"))?;
            let s: f64 = secs
                .parse()
                .with_context(|| format!("bad duration in {item:?}"))?;
            Ok(match kind {
                "menu" => Step::Menu(s),
                "pause" => Step::Pause(s),
                "live" => Step::Live(s),
                _ => bail!("bad step {item:?} (menu:S, pause:S, live:S)"),
            })
        })
        .collect()
}

fn set_str(dst: &mut [u8], s: &str) {
    dst.fill(0);
    let max = dst.len() - 1;
    for (d, b) in dst.iter_mut().take(max).zip(s.bytes()) {
        *d = b;
    }
}

const TRACK_LENGTH: f64 = 2000.0;
/// The out lap starts this far around the track (pit exit).
const PIT_EXIT: f64 = 1700.0;
const PLAYER_ID: i32 = 7;

/// The simulated car on a circular track.
struct Car {
    et: f64,
    /// Total distance since leaving the pits, from PIT_EXIT.
    driven: f64,
    lap: i32,
    lap_start_et: f64,
    last_lap_time: f64,
    best_lap_time: f64,
}

impl Car {
    fn lap_dist(&self) -> f64 {
        (PIT_EXIT + self.driven) % TRACK_LENGTH
    }

    /// Speed (m/s) varies around the lap: three slow corners. Laps differ in
    /// pace by up to 1.5 %, so lap times (and the overlay's delta) change.
    fn speed(&self) -> f64 {
        let a = self.lap_dist() / TRACK_LENGTH * TAU;
        let pace = 1.0 + 0.01 * (f64::from(self.lap.rem_euclid(4)) - 1.5);
        (60.0 + 25.0 * (3.0 * a).cos()) * pace
    }

    fn advance(&mut self, dt: f64) {
        let before = self.lap_dist();
        self.et += dt;
        self.driven += self.speed() * dt;
        if self.lap_dist() < before {
            // Crossed the line: interpolate the crossing time.
            let lap_time = self.et - self.lap_start_et;
            if self.lap > 0 {
                self.last_lap_time = lap_time;
                if self.best_lap_time <= 0.0 || lap_time < self.best_lap_time {
                    self.best_lap_time = lap_time;
                }
            }
            self.lap += 1;
            self.lap_start_et = self.et;
        }
    }
}

pub fn sim(script: &str, telemetry_hz: f64, scoring_hz: f64, repeat: bool) -> Result<()> {
    let steps = parse_script(script)?;
    let mut map = OwnedMapping::create(Names::Simulator.mapping(), LAYOUT_SIZE)
        .context("cannot create the simulator mapping (another simulator running?)")?;
    let mut pid = OwnedMapping::create(tl_lmu::SIM_PID_MAPPING, 4)?;
    pid.write_i32(0, std::process::id() as i32);
    let timer = HiResTimer::new()?;
    println!("LMU simulator: {script} (telemetry {telemetry_hz} Hz, scoring {scoring_hz} Hz)");

    let radius = TRACK_LENGTH / TAU;
    let mut car = Car {
        et: 0.0,
        driven: 0.0,
        lap: 0,
        lap_start_et: 0.0,
        last_lap_time: 0.0,
        best_lap_time: 0.0,
    };
    let mut telem = Telemetry::new_zeroed();
    set_str(&mut telem.vehicle_name, "Sim Racing #7");
    set_str(&mut telem.track_name, "Sim Circuit");
    set_str(&mut telem.vehicle_model, "Sim Hypercar");
    telem.id = PLAYER_ID;
    let mut scoring = Scoring::new_zeroed();
    set_str(&mut scoring.track_name, "Sim Circuit");
    set_str(&mut scoring.player_name, "Sim Driver");
    scoring.session = 1;
    scoring.lap_dist = TRACK_LENGTH;
    scoring.num_vehicles = 1;
    let mut veh = VehicleScoring::new_zeroed();
    veh.id = PLAYER_ID;
    veh.is_player = 1;
    set_str(&mut veh.vehicle_name, "Sim Racing #7");
    set_str(&mut veh.vehicle_class, "Hypercar");
    map.write(
        tl_lmu::layout::GAME_VERSION_OFFSET,
        &1_000_i32.to_le_bytes(),
    );

    let freq = qpc_frequency() as f64;
    let telem_period = 1.0 / telemetry_hz;
    let scoring_every = (telemetry_hz / scoring_hz).round().max(1.0) as u64;
    loop {
        for step in &steps {
            let (secs, label) = match step {
                Step::Menu(s) => (*s, "menu (garage monitor)"),
                Step::Pause(s) => (*s, "pause"),
                Step::Live(s) => (*s, "live"),
            };
            println!("{label} for {secs} s");
            let has_vehicle = !matches!(step, Step::Menu(_));
            let live = matches!(step, Step::Live(_));
            scoring.in_realtime = u8::from(has_vehicle);
            // A single-player pause in the game keeps the phase at 5 (green
            // flag) and just stops updating the data.
            scoring.game_phase = 5;
            map.write(TELEMETRY_OFFSET, &[1, 0, u8::from(has_vehicle), 0]);
            let start = qpc_now();
            let mut n: u64 = 0;
            while (qpc_now() - start) as f64 / freq < secs {
                if live {
                    car.advance(telem_period);
                    let a = car.lap_dist() / TRACK_LENGTH * TAU;
                    let v = car.speed();
                    telem.delta_time = telem_period;
                    telem.elapsed_time = car.et;
                    telem.lap_number = car.lap;
                    telem.lap_start_et = car.lap_start_et;
                    telem.pos.x = radius * a.cos();
                    telem.pos.z = radius * a.sin();
                    telem.local_vel.z = -v;
                    telem.local_accel.x = v * v / radius;
                    telem.engine_rpm = 4000.0 + v * 90.0;
                    telem.gear = (1 + (v / 15.0) as i32).min(7);
                    telem.unfiltered_throttle = if (3.0 * a).cos() > -0.3 { 1.0 } else { 0.2 };
                    telem.unfiltered_brake = if (3.0 * a).sin() > 0.8 { 0.9 } else { 0.0 };
                    telem.unfiltered_steering = 0.3 + 0.2 * (3.0 * a).sin();
                    telem.fuel = 90.0 - car.driven / 2000.0;
                    for (i, w) in telem.wheel.iter_mut().enumerate() {
                        w.temperature = [360.0 + i as f64; 3];
                        w.tire_load = 4000.0 + 500.0 * (3.0 * a).sin();
                        w.pressure = 170.0;
                    }
                    map.write(telemetry_offset(0), telem.as_bytes());
                    if n.is_multiple_of(scoring_every) {
                        scoring.current_et = car.et;
                        veh.lap_dist = car.lap_dist();
                        veh.total_laps = car.lap as i16;
                        veh.lap_start_et = car.lap_start_et;
                        veh.last_lap_time = car.last_lap_time;
                        veh.best_lap_time = car.best_lap_time;
                        veh.pos = telem.pos;
                        map.write(SCORING_OFFSET, scoring.as_bytes());
                        map.write(vehicle_scoring_offset(0), veh.as_bytes());
                    }
                } else if n.is_multiple_of(scoring_every) {
                    map.write(SCORING_OFFSET, scoring.as_bytes());
                }
                n += 1;
                let next =
                    start + duration_to_qpc(Duration::from_secs_f64(n as f64 * telem_period));
                let wait = (next - qpc_now()) as f64 / freq;
                if wait > 0.0 {
                    let _ = timer.sleep(Duration::from_secs_f64(wait));
                }
            }
        }
        if !repeat {
            break;
        }
    }
    map.write(TELEMETRY_OFFSET, &[0, 0, 0, 0]);
    println!("done");
    Ok(())
}

/// Event type and state, queried without waiting (`NtQueryEvent`).
mod events {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::OpenEventW;

    /// `EVENT_QUERY_STATE`: query only; no right to wait on or change the event.
    const EVENT_QUERY_STATE: u32 = 0x0001;

    #[repr(C)]
    struct EventBasicInformation {
        event_type: u32,
        event_state: i32,
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryEvent(
            handle: HANDLE,
            class: u32,
            info: *mut EventBasicInformation,
            len: u32,
            ret_len: *mut u32,
        ) -> i32;
    }

    pub struct QueryEvent(HANDLE);

    impl QueryEvent {
        pub fn open(name: &str) -> Option<Self> {
            let w = tl_win::wide(name);
            // SAFETY: NUL-terminated name; query access only.
            let h = unsafe { OpenEventW(EVENT_QUERY_STATE, 0, w.as_ptr()) };
            (!h.is_null()).then_some(Self(h))
        }

        /// (manual reset, signalled)
        pub fn query(&self) -> Option<(bool, bool)> {
            let mut info = EventBasicInformation {
                event_type: 0,
                event_state: 0,
            };
            let mut len = 0;
            // SAFETY: valid handle with EVENT_QUERY_STATE; `info` matches
            // EventBasicInformation (class 0).
            let status = unsafe {
                NtQueryEvent(
                    self.0,
                    0,
                    &mut info,
                    size_of::<EventBasicInformation>() as u32,
                    &mut len,
                )
            };
            // NotificationEvent (0) = manual reset, SynchronizationEvent (1) = auto reset.
            (status >= 0).then_some((info.event_type == 0, info.event_state != 0))
        }
    }

    impl Drop for QueryEvent {
        fn drop(&mut self) {
            // SAFETY: handle owned by this value.
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

pub fn probe(seconds: u64, poll_us: u64, sim: bool) -> Result<()> {
    let names = if sim { Names::Simulator } else { Names::Game };
    if !sim && tl_win::find_process(tl_lmu::PROCESS_NAME)?.is_none() {
        bail!("{} is not running", tl_lmu::PROCESS_NAME);
    }
    let map = SharedMapping::open_read(names.mapping(), LAYOUT_SIZE).with_context(|| {
        format!(
            "cannot open {} (is Settings > Gameplay > Enable Plugins on?)",
            names.mapping()
        )
    })?;
    let hold = events::QueryEvent::open("LMU_Data_HoldEvent");
    let data = events::QueryEvent::open("LMU_Data_DataEvent");
    for (name, e) in [("HoldEvent", &hold), ("DataEvent", &data)] {
        match e.as_ref().and_then(|e| e.query()) {
            Some((manual, _)) => println!(
                "LMU_Data_{name}: {}",
                if manual {
                    "manual reset"
                } else {
                    "auto reset (waiting on it would take wake-ups from other tools)"
                }
            ),
            None => println!("LMU_Data_{name}: not found"),
        }
    }

    let timer = HiResTimer::new()?;
    let freq = qpc_frequency() as f64;
    let poll = Duration::from_micros(poll_us);
    let start = Instant::now();
    let mut last_print = Instant::now();
    let (mut telem_times, mut scoring_times) = (Vec::new(), Vec::new());
    let (mut last_telem_et, mut last_scoring_et) = (None, None);
    let (mut torn, mut copies) = (0u64, 0u64);
    let (mut data_signalled, mut samples) = (0u64, 0u64);
    let mut buf = vec![0u8; size_of::<Telemetry>()];
    let mut buf2 = vec![0u8; size_of::<Telemetry>()];
    while start.elapsed() < Duration::from_secs(seconds) {
        let now = qpc_now();
        let [_active, idx, has_vehicle, _] = map.read_u32(TELEMETRY_OFFSET).to_le_bytes();
        if has_vehicle != 0 && usize::from(idx) < MAX_VEHICLES {
            let off = telemetry_offset(usize::from(idx));
            let et = map.read_u64(off + 12);
            if last_telem_et != Some(et) {
                last_telem_et = Some(et);
                telem_times.push(now);
                map.copy_range_to(off, &mut buf);
                map.copy_range_to(off, &mut buf2);
                copies += 1;
                torn += u64::from(buf != buf2);
            }
        }
        let set = map.read_u64(SCORING_OFFSET + 68);
        if last_scoring_et != Some(set) {
            last_scoring_et = Some(set);
            scoring_times.push(now);
        }
        if let Some((_, on)) = data.as_ref().and_then(|e| e.query()) {
            samples += 1;
            data_signalled += u64::from(on);
        }

        if last_print.elapsed() >= Duration::from_secs(1) {
            last_print = Instant::now();
            let mut s = [0u8; size_of::<Scoring>()];
            map.copy_range_to(SCORING_OFFSET, &mut s);
            let s = Scoring::read_from_bytes(&s).expect("size");
            let t = Telemetry::read_from_bytes(&buf).expect("size");
            let (et, lap, gear, rpm, speed) = (
                t.elapsed_time,
                t.lap_number,
                t.gear,
                t.engine_rpm,
                -t.local_vel.z * 3.6,
            );
            println!(
                "{:>4.0}s  telem {:>5}  scoring {:>4}  phase {} realtime {} vehicle {}  {} / {}  ET {:.2} lap {} gear {} {:.0} rpm {:.0} km/h",
                start.elapsed().as_secs_f64(),
                telem_times.len(),
                scoring_times.len(),
                s.game_phase,
                s.in_realtime,
                has_vehicle,
                cstr(&t.vehicle_model),
                cstr(&s.track_name),
                et,
                lap,
                gear,
                rpm,
                speed
            );
        }
        let _ = timer.sleep(poll);
    }

    let report = |name: &str, times: &[i64]| {
        let mut iv: Vec<f64> = times
            .windows(2)
            .map(|w| (w[1] - w[0]) as f64 / freq * 1e3)
            .collect();
        iv.sort_by(f64::total_cmp);
        let secs = times
            .last()
            .zip(times.first())
            .map_or(0.0, |(b, a)| (b - a) as f64 / freq);
        println!(
            "{name:<9} {:>6} updates, {:>6.1} /s; interval ms min {:.2} median {:.2} p99 {:.2} max {:.2}",
            times.len(),
            if secs > 0.0 {
                (times.len() - 1) as f64 / secs
            } else {
                0.0
            },
            percentile(&iv, 0.0),
            percentile(&iv, 0.5),
            percentile(&iv, 0.99),
            percentile(&iv, 1.0)
        );
    };
    println!();
    report("telemetry", &telem_times);
    report("scoring", &scoring_times);
    println!("torn telemetry copies: {torn} of {copies}");
    if samples > 0 {
        println!(
            "DataEvent signalled in {:.1} % of polls",
            data_signalled as f64 * 100.0 / samples as f64
        );
    }
    Ok(())
}
