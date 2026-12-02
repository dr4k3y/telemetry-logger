//! `tl-dev sim`: stands in for Assetto Corsa Rally by publishing synthetic
//! telemetry under the same shared memory names, following a script of
//! phases (menu, driving a stage, pause, ...). Lets the logger be tested
//! end to end without the game.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use tl_acr::{Graphics, Page, Physics, Static};
use tl_win::time::duration_to_qpc;
use tl_win::{HiResTimer, OwnedMapping, qpc_frequency, qpc_now};
use zerocopy::{FromZeros, IntoBytes};

pub const DEFAULT_SCRIPT: &str =
    "menu:3,live:Stage A:20,pause:3,live:Stage A:10,menu:8,live:Stage B:10,menu:3";

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Menu(f64),
    Pause(f64),
    Replay(f64),
    Live { stage: String, secs: f64 },
}

impl Step {
    fn secs(&self) -> f64 {
        match self {
            Step::Menu(s) | Step::Pause(s) | Step::Replay(s) => *s,
            Step::Live { secs, .. } => *secs,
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
                ["replay", s] => Step::Replay(secs(s)?),
                ["live", stage, s] => Step::Live {
                    stage: stage.to_string(),
                    secs: secs(s)?,
                },
                _ => bail!("bad script step {item:?} (menu:S, pause:S, replay:S, live:STAGE:S)"),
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
    physics_map: OwnedMapping,
    graphics_map: OwnedMapping,
    static_map: OwnedMapping,
    physics: Physics,
    graphics: Graphics,
    statics: Static,
    /// Seconds driven on the current stage.
    stage_time: f64,
    distance: f64,
}

impl Game {
    fn create() -> Result<Self> {
        let create = |p: Page| {
            OwnedMapping::create(p.mapping_name(), p.size()).with_context(|| {
                format!(
                    "cannot create {} (is a real game running?)",
                    p.mapping_name()
                )
            })
        };
        Ok(Self {
            physics_map: create(Page::Physics)?,
            graphics_map: create(Page::Graphics)?,
            static_map: create(Page::Static)?,
            physics: Physics::new_zeroed(),
            graphics: Graphics::new_zeroed(),
            statics: Static::new_zeroed(),
            stage_time: 0.0,
            distance: 0.0,
        })
    }

    fn load_stage(&mut self, stage: Option<&str>) {
        self.statics = Static::new_zeroed();
        if let Some(stage) = stage {
            set_wstr(&mut self.statics.sm_version, "1.9");
            set_wstr(&mut self.statics.ac_version, "sim");
            set_wstr(&mut self.statics.car_model, "Sim Rally Car");
            set_wstr(&mut self.statics.track, stage);
            self.statics.max_rpm = 8000;
            self.statics.max_fuel = 80.0;
        }
        self.static_map.write(0, self.statics.as_bytes());
        self.stage_time = 0.0;
        self.distance = 0.0;
    }

    /// One physics step of `dt` seconds.
    fn step_physics(&mut self, dt: f64) {
        self.stage_time += dt;
        let t = self.stage_time;
        let speed = 80.0 + 40.0 * (t / 5.0).sin();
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
        p.water_temp = 273.15 + 85.0 + (t / 60.0).min(5.0) as f32;
        p.tyre_core_temperature = [273.15 + 60.0 + (t / 10.0).min(30.0) as f32; 4];
        p.brake_temp = [273.15 + 300.0 + (150.0 * (t * 0.7).cos()) as f32; 4];
        p.wheel_load = [3700.0, 3700.0, 3100.0, 3100.0];
        p.fuel = 80.0 - (t * 0.01) as f32;

        // Write the payload first and the packet id last, like a careful producer.
        let bytes = self.physics.as_bytes();
        self.physics_map.write(4, &bytes[4..]);
        self.physics_map.write_i32(0, self.physics.packet_id);
    }

    /// `acc_status`: fill `status`/`i_current_time` like ACC. Off by default,
    /// because ACR leaves them at 0 and only writes the `current_time` string.
    fn write_graphics(&mut self, status: i32, acc_status: bool) {
        let ms = (self.stage_time * 1000.0) as i64;
        let time = format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000);
        let g = &mut self.graphics;
        g.packet_id = g.packet_id.wrapping_add(1);
        set_wstr(&mut g.current_time, &time);
        if acc_status {
            g.status = status;
            g.session = 4;
            g.i_current_time = ms as i32;
        }
        g.distance_traveled = self.distance as f32;
        let a = self.distance / 500.0;
        g.car_coordinates[0] = [(500.0 * a.cos()) as f32, 0.0, (500.0 * a.sin()) as f32];
        g.active_cars = 1;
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
) -> Result<()> {
    let steps = parse_script(script)?;
    let mut game = Game::create()?;
    let timer = HiResTimer::new()?;
    let freq = qpc_frequency();
    let physics_period = duration_to_qpc(Duration::from_secs_f64(1.0 / physics_hz));
    let graphics_every = (physics_hz / graphics_hz).round().max(1.0) as u64;
    let dt = 1.0 / physics_hz;
    println!("simulating ACR: physics {physics_hz} Hz, graphics every {graphics_every} steps");

    loop {
        for step in &steps {
            println!("  {step:?}");
            let status = match step {
                Step::Menu(_) => {
                    game.load_stage(None);
                    0
                }
                Step::Replay(_) => 1,
                Step::Pause(_) => 3,
                Step::Live { stage, .. } => {
                    let current = tl_acr::wstr(&game.statics.track);
                    if current != *stage {
                        game.load_stage(Some(stage));
                    }
                    2
                }
            };
            let end = qpc_now() + (step.secs() * freq as f64) as i64;
            let mut next = qpc_now();
            let mut n: u64 = 0;
            while qpc_now() < end {
                if status == 2 {
                    game.step_physics(dt);
                }
                if n % graphics_every == 0 {
                    game.write_graphics(status, acc_status);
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
        assert_eq!(steps.len(), 7);
        assert_eq!(
            steps[1],
            Step::Live {
                stage: "Stage A".into(),
                secs: 20.0
            }
        );
        assert!(parse_script("drive:5").is_err());
    }
}
