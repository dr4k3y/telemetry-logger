//! `tl-dev sim`: stands in for Assetto Corsa Rally by publishing synthetic
//! telemetry under the same shared memory names, following a script of
//! phases. Lets the logger be tested end to end without the game.
//!
//! Mimics what was measured on ACR build 26756580 (see `docs/acr-shared-memory.md`):
//! - driving: physics at ~333 Hz, graphics at the frame rate, `status` stays 0,
//!   only the `current_time` string is filled (not `i_current_time`),
//! - pause: the physics counter keeps running but the page is zeroed, graphics stops,
//! - menu: the static page is cleared and nothing updates,
//! - restart: packet counters and stage time/distance start over,
//! - finish: the stage clock stops while the car rolls on and graphics keep
//!   coming (how the decoder and the overlay recognise the finish line).

use std::time::Duration;

use anyhow::{Context, Result, bail};
use tl_acr::{Graphics, Names, Page, Physics, Static};
use tl_win::time::duration_to_qpc;
use tl_win::{HiResTimer, OwnedMapping, qpc_frequency, qpc_now};
use zerocopy::{FromZeros, IntoBytes};

pub const DEFAULT_SCRIPT: &str = "menu:3,live:Stage A:20,pause:3,live:Stage A:10,restart:2,live:Stage A:8,menu:8,live:Stage B:10,menu:3";

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Menu(f64),
    Pause(f64),
    /// Pause for the given time, then restart the stage.
    Restart(f64),
    Replay(f64),
    /// Drive for `secs`; `pace` scales the speed (1.05 = 5 % faster).
    Live {
        stage: String,
        secs: f64,
        pace: f64,
    },
    /// Drive `length` metres of the stage at `pace`, cross the finish line
    /// and roll on for a few seconds with the clock stopped.
    Run {
        stage: String,
        length: f64,
        pace: f64,
    },
}

/// Rolling on after the finish line (more than the decoder's 2 s).
const FINISH_ROLL_S: f64 = 3.0;

impl Step {
    fn secs(&self) -> f64 {
        match self {
            Step::Menu(s) | Step::Pause(s) | Step::Restart(s) | Step::Replay(s) => *s,
            Step::Live { secs, .. } => *secs,
            // Ends at the finish line, see `run`.
            Step::Run { .. } => f64::INFINITY,
        }
    }
}

fn parse_script(script: &str) -> Result<Vec<Step>> {
    script
        .split(',')
        .map(|item| {
            let parts: Vec<&str> = item.trim().split(':').collect();
            let secs = |s: &str| {
                s.parse::<f64>()
                    .with_context(|| format!("bad duration in {item:?}"))
            };
            Ok(match parts.as_slice() {
                ["menu", s] => Step::Menu(secs(s)?),
                ["pause", s] => Step::Pause(secs(s)?),
                ["restart", s] => Step::Restart(secs(s)?),
                ["replay", s] => Step::Replay(secs(s)?),
                ["live", stage, s] => Step::Live {
                    stage: stage.to_string(),
                    secs: secs(s)?,
                    pace: 1.0,
                },
                ["live", stage, s, pace] => Step::Live {
                    stage: stage.to_string(),
                    secs: secs(s)?,
                    pace: secs(pace)?,
                },
                ["run", stage, len] => Step::Run {
                    stage: stage.to_string(),
                    length: secs(len)?,
                    pace: 1.0,
                },
                ["run", stage, len, pace] => Step::Run {
                    stage: stage.to_string(),
                    length: secs(len)?,
                    pace: secs(pace)?,
                },
                _ => bail!(
                    "bad script step {item:?} (menu:S, pause:S, restart:S, replay:S, live:STAGE:S[:PACE], run:STAGE:METRES[:PACE])"
                ),
            })
        })
        .collect()
}

fn set_wstr(dst: &mut [u16], s: &str) {
    dst.fill(0);
    let max = dst.len() - 1; // keep the terminating NUL
    for (d, c) in dst.iter_mut().take(max).zip(s.encode_utf16()) {
        *d = c;
    }
}

struct Game {
    /// Holds our PID for the logger (only for simulator names).
    _pid_map: Option<OwnedMapping>,
    physics_map: OwnedMapping,
    graphics_map: OwnedMapping,
    static_map: OwnedMapping,
    physics: Physics,
    graphics: Graphics,
    statics: Static,
    /// Fill `status`/`i_current_time` like ACC instead of leaving them at 0.
    acc_status: bool,
    /// Stage clock (s); stops at the finish line.
    stage_time: f64,
    /// Seconds driven on the current stage (drives the speed profile).
    drive_time: f64,
    clock_running: bool,
    pace: f64,
    distance: f64,
}

impl Game {
    fn create(acc_status: bool, names: Names) -> Result<Self> {
        let create = |p: Page| {
            let name = p.mapping_name_for(names);
            OwnedMapping::create(name, p.size())
                .with_context(|| format!("cannot create {name} (already in use?)"))
        };
        let pid_map = if names == Names::Simulator {
            let mut m = OwnedMapping::create(tl_acr::SIM_PID_MAPPING, 4)
                .context("cannot create the simulator PID mapping (another simulator running?)")?;
            m.write_i32(0, std::process::id() as i32);
            Some(m)
        } else {
            None
        };
        Ok(Self {
            _pid_map: pid_map,
            physics_map: create(Page::Physics)?,
            graphics_map: create(Page::Graphics)?,
            static_map: create(Page::Static)?,
            physics: Physics::new_zeroed(),
            graphics: Graphics::new_zeroed(),
            statics: Static::new_zeroed(),
            acc_status,
            stage_time: 0.0,
            drive_time: 0.0,
            clock_running: true,
            pace: 1.0,
            distance: 0.0,
        })
    }

    fn loaded_stage(&self) -> String {
        tl_acr::wstr(&self.statics.track)
    }

    /// Load `stage` (or clear the static page for the menu) and start it over.
    fn load_stage(&mut self, stage: Option<&str>) {
        self.statics = Static::new_zeroed();
        if let Some(stage) = stage {
            set_wstr(&mut self.statics.car_model, "Sim Rally Car");
            set_wstr(&mut self.statics.track, stage);
            set_wstr(&mut self.statics.player_name, "Sim Driver");
            self.statics.max_rpm = 8000;
            self.statics.track_spline_length = 10_000.0;
        }
        self.static_map.write(0, self.statics.as_bytes());
        self.restart_stage();
    }

    fn restart_stage(&mut self) {
        self.stage_time = 0.0;
        self.drive_time = 0.0;
        self.clock_running = true;
        self.distance = 0.0;
        self.physics.packet_id = 0;
        self.graphics.packet_id = 0;
    }

    fn publish_physics(&mut self) {
        let bytes = self.physics.as_bytes();
        // Payload first, packet id last, like a careful producer.
        self.physics_map.write(4, &bytes[4..]);
        self.physics_map.write_i32(0, self.physics.packet_id);
    }

    /// One physics step of `dt` seconds while driving.
    fn step_physics(&mut self, dt: f64) {
        if self.clock_running {
            self.stage_time += dt;
        }
        self.drive_time += dt;
        let t = self.drive_time;
        let speed = (80.0 + 40.0 * (t / 5.0).sin()) * self.pace;
        self.distance += speed / 3.6 * dt;

        let p = &mut self.physics;
        p.packet_id = p.packet_id.wrapping_add(1);
        p.speed_kmh = speed as f32;
        p.rpms = (4500.0 + 2500.0 * (t * 1.3).sin()) as i32;
        p.gear = 2 + ((speed / 30.0) as i32).clamp(0, 5);
        p.gas = (0.5 + 0.5 * (t * 0.7).sin()) as f32;
        p.brake = (0.5 - 0.5 * (t * 0.7).sin()).max(0.0) as f32 * 0.3;
        p.steer_angle = (0.3 * (t * 0.9).sin()) as f32;
        p.acc_g = [
            (0.8 * (t * 0.9).sin()) as f32,
            (0.4 * (t * 0.7).cos()) as f32,
            1.0,
        ];
        p.air_temp = 273.15 + 25.0;
        p.road_temp = 273.15 + 30.0;
        p.water_temp = 273.15 + 85.0 + (t / 60.0).min(5.0) as f32;
        p.tyre_core_temperature = [273.15 + 60.0 + (t / 10.0).min(30.0) as f32; 4];
        p.tyre_temp = p.tyre_core_temperature;
        p.brake_temp = [273.15 + 300.0 + (150.0 * (t * 0.7).cos()) as f32; 4];
        p.wheel_load = [3700.0, 3700.0, 3100.0, 3100.0];
        p.fuel = 80.0 - (t * 0.01) as f32;
        p.ignition_on = 1;
        p.is_engine_running = 1;
        self.publish_physics();
    }

    /// Paused: the counter keeps running, everything else is zero.
    fn step_paused(&mut self) {
        let id = self.physics.packet_id.wrapping_add(1);
        self.physics = Physics::new_zeroed();
        self.physics.packet_id = id;
        self.publish_physics();
    }

    fn write_graphics(&mut self, acc_status: i32) {
        let ms = (self.stage_time * 1000.0) as i64;
        let time = format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000);
        let g = &mut self.graphics;
        g.packet_id = g.packet_id.wrapping_add(1);
        set_wstr(&mut g.current_time, &time);
        if self.acc_status {
            g.status = acc_status;
            g.session = 4;
            g.i_current_time = ms as i32;
        }
        g.distance_traveled = self.distance as f32;
        let a = self.distance / 500.0;
        g.car_coordinates[0] = [(500.0 * a.cos()) as f32, 0.0, (500.0 * a.sin()) as f32];
        let bytes = self.graphics.as_bytes();
        self.graphics_map.write(4, &bytes[4..]);
        self.graphics_map.write_i32(0, self.graphics.packet_id);
    }
}

pub fn run(
    script: &str,
    physics_hz: f64,
    graphics_hz: f64,
    repeat: bool,
    acc_status: bool,
    names: Names,
) -> Result<()> {
    let steps = parse_script(script)?;
    let mut game = Game::create(acc_status, names)?;
    let timer = HiResTimer::new()?;
    let freq = qpc_frequency();
    let physics_period = duration_to_qpc(Duration::from_secs_f64(1.0 / physics_hz));
    let graphics_every = (physics_hz / graphics_hz).round().max(1.0) as u64;
    let dt = 1.0 / physics_hz;
    println!(
        "simulating ACR ({names:?} mapping names): physics {physics_hz} Hz, graphics every {graphics_every} steps"
    );

    loop {
        for step in &steps {
            println!("  {step:?}");
            match step {
                Step::Menu(_) => {
                    game.load_stage(None);
                    game.step_paused();
                }
                Step::Live { stage, pace, .. } | Step::Run { stage, pace, .. } => {
                    if game.loaded_stage() != *stage {
                        game.load_stage(Some(stage));
                    }
                    game.pace = *pace;
                }
                _ => {}
            }
            let mut finish_at: Option<i64> = None;
            let end = qpc_now().saturating_add((step.secs() * freq as f64) as i64);
            let mut next = qpc_now();
            let mut n: u64 = 0;
            while qpc_now() < end && finish_at.is_none_or(|t| qpc_now() < t) {
                match step {
                    Step::Run { length, .. } => {
                        game.step_physics(dt);
                        if finish_at.is_none() && game.distance >= *length {
                            // Finish line: the clock stops, the car rolls on.
                            game.clock_running = false;
                            finish_at = Some(qpc_now() + (FINISH_ROLL_S * freq as f64) as i64);
                            println!("    finished in {:.3} s", game.stage_time);
                        }
                        if n.is_multiple_of(graphics_every) {
                            game.write_graphics(2);
                        }
                    }
                    Step::Live { .. } => {
                        game.step_physics(dt);
                        if n.is_multiple_of(graphics_every) {
                            game.write_graphics(2);
                        }
                    }
                    Step::Pause(_) | Step::Restart(_) => game.step_paused(),
                    Step::Replay(_) => {
                        if n.is_multiple_of(graphics_every) {
                            game.write_graphics(1);
                        }
                    }
                    Step::Menu(_) => {}
                }
                n += 1;
                next += physics_period;
                let wait = next - qpc_now();
                if wait > 0 {
                    timer.sleep(Duration::from_nanos(
                        (wait as u128 * 1_000_000_000 / freq as u128) as u64,
                    ))?;
                }
            }
            if let Step::Restart(_) = step {
                game.restart_stage();
            }
        }
        if !repeat {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_script() {
        let steps = parse_script(DEFAULT_SCRIPT).unwrap();
        assert_eq!(steps.len(), 9);
        assert_eq!(
            steps[1],
            Step::Live {
                stage: "Stage A".into(),
                secs: 20.0,
                pace: 1.0
            }
        );
        assert_eq!(steps[4], Step::Restart(2.0));
        assert!(parse_script("drive:5").is_err());
        assert_eq!(
            parse_script("run:Stage A:800:1.05").unwrap(),
            vec![Step::Run {
                stage: "Stage A".into(),
                length: 800.0,
                pace: 1.05
            }]
        );
    }
}
