//! Numeric channels of the telemetry record for analysis, with readable
//! names, units and conversions (Kelvin to °C, fractions to %, radians to °).

use core::mem::{offset_of, size_of};

use tl_analysis::units::{RAD_TO_DEG, WHEELS, ZERO_CELSIUS_K};
use tl_analysis::{Channel, ValueKind};

use crate::TELEMETRY_PAGE;
use crate::layout::{Telemetry, Vec3, Wheel};

const MS2_TO_G: f32 = 1.0 / 9.806_65;

struct Builder(Vec<Channel>);

impl Builder {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        group: &'static str,
        name: String,
        offset: usize,
        kind: ValueKind,
        unit: &'static str,
        scale: f32,
        add: f32,
    ) {
        self.0.push(Channel {
            page: TELEMETRY_PAGE,
            group,
            name,
            offset,
            kind,
            unit,
            scale,
            add,
        });
    }

    /// One `f64` value.
    fn f64(&mut self, name: &'static str, offset: usize, unit: &'static str, scale: f32, add: f32) {
        self.add(
            name,
            name.to_string(),
            offset,
            ValueKind::F64,
            unit,
            scale,
            add,
        );
    }

    /// One `f32` value.
    fn f32(&mut self, name: &'static str, offset: usize, unit: &'static str, scale: f32, add: f32) {
        self.add(
            name,
            name.to_string(),
            offset,
            ValueKind::F32,
            unit,
            scale,
            add,
        );
    }

    /// A vector: `name x`, `name y`, `name z`.
    fn vec3(&mut self, name: &'static str, offset: usize, unit: &'static str, scale: f32) {
        for (axis, part) in [
            ("x", offset_of!(Vec3, x)),
            ("y", offset_of!(Vec3, y)),
            ("z", offset_of!(Vec3, z)),
        ] {
            self.add(
                name,
                format!("{name} {axis}"),
                offset + part,
                ValueKind::F64,
                unit,
                scale,
                0.0,
            );
        }
    }

    /// A wheel value for FL, FR, RL, RR; `field` is its offset in [`Wheel`].
    fn wheel(
        &mut self,
        name: &'static str,
        field: usize,
        unit: &'static str,
        scale: f32,
        add: f32,
    ) {
        for (i, w) in WHEELS.iter().enumerate() {
            self.add(
                name,
                format!("{name} {w}"),
                offset_of!(Telemetry, wheel) + i * size_of::<Wheel>() + field,
                ValueKind::F64,
                unit,
                scale,
                add,
            );
        }
    }
}

macro_rules! t {
    ($f:ident) => {
        offset_of!(Telemetry, $f)
    };
}
macro_rules! w {
    ($f:ident) => {
        offset_of!(Wheel, $f)
    };
}

/// All channels of the telemetry record.
pub fn telemetry_channels() -> Vec<Channel> {
    let mut b = Builder(Vec::new());
    // Driving: forward speed is -z in the local frame (+z points backwards).
    b.add(
        "speed_kmh",
        "speed_kmh".into(),
        t!(local_vel) + offset_of!(Vec3, z),
        ValueKind::F64,
        "km/h",
        -3.6,
        0.0,
    );
    b.f64("engine_rpm", t!(engine_rpm), "rpm", 1.0, 0.0);
    b.add(
        "gear",
        "gear".into(),
        t!(gear),
        ValueKind::I32,
        "",
        1.0,
        0.0,
    );
    b.f64("throttle", t!(unfiltered_throttle), "%", 100.0, 0.0);
    b.f64("brake", t!(unfiltered_brake), "%", 100.0, 0.0);
    b.f64("steering", t!(unfiltered_steering), "%", 100.0, 0.0);
    // The same input as published, -1 (left) to 1 (right): the common
    // steering channel of overlay widgets uses this range in every game.
    b.f64("steering_input", t!(unfiltered_steering), "", 1.0, 0.0);
    // Lock-to-lock rotation of the wheel the driver sees, in degrees.
    b.f32(
        "steering_wheel_range",
        t!(visual_steering_wheel_range),
        "°",
        1.0,
        0.0,
    );
    b.f64("clutch", t!(unfiltered_clutch), "%", 100.0, 0.0);
    b.f64("filtered_throttle", t!(filtered_throttle), "%", 100.0, 0.0);
    b.f64("filtered_brake", t!(filtered_brake), "%", 100.0, 0.0);
    b.f64("filtered_steering", t!(filtered_steering), "%", 100.0, 0.0);
    b.f64("filtered_clutch", t!(filtered_clutch), "%", 100.0, 0.0);
    b.f64(
        "steering_shaft_torque",
        t!(steering_shaft_torque),
        "Nm",
        1.0,
        0.0,
    );
    // Engine and hybrid.
    b.f64("engine_torque", t!(engine_torque), "Nm", 1.0, 0.0);
    b.f64("engine_max_rpm", t!(engine_max_rpm), "rpm", 1.0, 0.0);
    b.f64("clutch_rpm", t!(clutch_rpm), "rpm", 1.0, 0.0);
    b.f64("engine_water_temp", t!(engine_water_temp), "°C", 1.0, 0.0);
    b.f64("engine_oil_temp", t!(engine_oil_temp), "°C", 1.0, 0.0);
    b.f64(
        "turbo_boost_pressure",
        t!(turbo_boost_pressure),
        "",
        1.0,
        0.0,
    );
    b.f64("fuel", t!(fuel), "l", 1.0, 0.0);
    b.f64(
        "battery_charge",
        t!(battery_charge_fraction),
        "%",
        100.0,
        0.0,
    );
    b.f64(
        "electric_motor_torque",
        t!(electric_boost_motor_torque),
        "Nm",
        1.0,
        0.0,
    );
    b.f64(
        "electric_motor_rpm",
        t!(electric_boost_motor_rpm),
        "rpm",
        1.0,
        0.0,
    );
    b.f64(
        "electric_motor_temp",
        t!(electric_boost_motor_temperature),
        "°C",
        1.0,
        0.0,
    );
    b.add(
        "regen",
        "regen".into(),
        t!(regen),
        ValueKind::F32,
        "kW",
        1.0,
        0.0,
    );
    b.add("soc", "soc".into(), t!(soc), ValueKind::F32, "", 1.0, 0.0);
    b.add(
        "virtual_energy",
        "virtual_energy".into(),
        t!(virtual_energy),
        ValueKind::F32,
        "",
        1.0,
        0.0,
    );
    // Driver aids and settings.
    for (name, off) in [
        ("abs_active", t!(abs_active)),
        ("tc_active", t!(tc_active)),
        ("tc", t!(tc)),
        ("tc_slip", t!(tc_slip)),
        ("tc_cut", t!(tc_cut)),
        ("abs", t!(abs)),
        ("motor_map", t!(motor_map)),
        ("migration", t!(migration)),
        ("front_anti_sway", t!(front_anti_sway)),
        ("rear_anti_sway", t!(rear_anti_sway)),
        ("speed_limiter_active", t!(speed_limiter_active)),
        ("lap_invalidated", t!(lap_invalidated)),
        ("track_limits_steps", t!(track_limits_steps)),
    ] {
        b.add(name, name.into(), off, ValueKind::U8, "", 1.0, 0.0);
    }
    b.f64("rear_brake_bias", t!(rear_brake_bias), "%", 100.0, 0.0);
    b.f64("delta_best", t!(delta_best), "s", 1.0, 0.0);
    b.add(
        "lap_number",
        "lap_number".into(),
        t!(lap_number),
        ValueKind::I32,
        "",
        1.0,
        0.0,
    );
    // Chassis and aero.
    b.vec3("local_vel", t!(local_vel), "m/s", 1.0);
    b.vec3("local_accel", t!(local_accel), "g", MS2_TO_G);
    b.vec3("local_rot", t!(local_rot), "°/s", RAD_TO_DEG);
    b.f64(
        "front_ride_height",
        t!(front_ride_height),
        "mm",
        1000.0,
        0.0,
    );
    b.f64("rear_ride_height", t!(rear_ride_height), "mm", 1000.0, 0.0);
    b.f64(
        "front_wing_height",
        t!(front_wing_height),
        "mm",
        1000.0,
        0.0,
    );
    b.f64("front_downforce", t!(front_downforce), "N", 1.0, 0.0);
    b.f64("rear_downforce", t!(rear_downforce), "N", 1.0, 0.0);
    b.f64("drag", t!(drag), "N", 1.0, 0.0);
    b.f64(
        "front_3rd_deflection",
        t!(front_3rd_deflection),
        "mm",
        1000.0,
        0.0,
    );
    b.f64(
        "rear_3rd_deflection",
        t!(rear_3rd_deflection),
        "mm",
        1000.0,
        0.0,
    );
    b.vec3("pos", t!(pos), "m", 1.0);
    // Wheels.
    b.wheel(
        "suspension_deflection",
        w!(suspension_deflection),
        "mm",
        1000.0,
        0.0,
    );
    b.wheel("ride_height", w!(ride_height), "mm", 1000.0, 0.0);
    b.wheel("susp_force", w!(susp_force), "N", 1.0, 0.0);
    b.wheel("brake_temp", w!(brake_temp), "°C", 1.0, 0.0);
    b.wheel("brake_pressure", w!(brake_pressure), "%", 100.0, 0.0);
    b.wheel("wheel_rotation", w!(rotation), "rad/s", 1.0, 0.0);
    b.wheel("camber", w!(camber), "°", RAD_TO_DEG, 0.0);
    b.wheel("toe", w!(toe), "°", RAD_TO_DEG, 0.0);
    b.wheel("lateral_force", w!(lateral_force), "N", 1.0, 0.0);
    b.wheel("longitudinal_force", w!(longitudinal_force), "N", 1.0, 0.0);
    b.wheel("tire_load", w!(tire_load), "N", 1.0, 0.0);
    b.wheel("grip_fract", w!(grip_fract), "", 1.0, 0.0);
    b.wheel("tire_pressure", w!(pressure), "kPa", 1.0, 0.0);
    b.wheel("tire_wear", w!(wear), "%", 100.0, 0.0);
    // Tyre temperatures: left, centre, right; Kelvin in the game.
    for (i, name) in ["tire_temp_l", "tire_temp_c", "tire_temp_r"]
        .into_iter()
        .enumerate()
    {
        b.wheel(
            name,
            w!(temperature) + i * 8,
            "°C",
            1.0,
            -(ZERO_CELSIUS_K as f32),
        );
    }
    b.wheel(
        "tire_carcass_temp",
        w!(tire_carcass_temperature),
        "°C",
        1.0,
        -(ZERO_CELSIUS_K as f32),
    );
    for (i, name) in [
        "tire_inner_temp_l",
        "tire_inner_temp_c",
        "tire_inner_temp_r",
    ]
    .into_iter()
    .enumerate()
    {
        b.wheel(
            name,
            w!(tire_inner_layer_temperature) + i * 8,
            "°C",
            1.0,
            -(ZERO_CELSIUS_K as f32),
        );
    }
    b.wheel(
        "vertical_tire_deflection",
        w!(vertical_tire_deflection),
        "mm",
        1000.0,
        0.0,
    );
    b.wheel("lateral_patch_vel", w!(lateral_patch_vel), "m/s", 1.0, 0.0);
    b.wheel(
        "longitudinal_patch_vel",
        w!(longitudinal_patch_vel),
        "m/s",
        1.0,
        0.0,
    );
    b.wheel(
        "lateral_ground_vel",
        w!(lateral_ground_vel),
        "m/s",
        1.0,
        0.0,
    );
    b.wheel(
        "longitudinal_ground_vel",
        w!(longitudinal_ground_vel),
        "m/s",
        1.0,
        0.0,
    );
    b.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerocopy::{FromZeros, IntoBytes};

    #[test]
    fn names_and_conversions() {
        let ch = telemetry_channels();
        let find = |n: &str| ch.iter().find(|c| c.name == n).unwrap().clone();
        let mut t = Telemetry::new_zeroed();
        t.local_vel.z = -50.0;
        t.engine_rpm = 7000.0;
        t.gear = 3;
        t.unfiltered_throttle = 0.25;
        t.wheel[2].temperature[1] = 353.15;
        t.wheel[3].ride_height = 0.05;
        t.tc_active = 1;
        t.regen = 120.0;
        t.local_accel.x = 9.806_65;
        let raw = t.as_bytes();

        assert_eq!(find("speed_kmh").value(raw), 180.0);
        assert_eq!(find("engine_rpm").value(raw), 7000.0);
        assert_eq!(find("gear").value(raw), 3.0);
        assert_eq!(find("throttle").value(raw), 25.0);
        assert!((find("tire_temp_c RL").value(raw) - 80.0).abs() < 1e-3);
        assert!((find("ride_height RR").value(raw) - 50.0).abs() < 1e-3);
        assert_eq!(find("tc_active").value(raw), 1.0);
        assert_eq!(find("regen").value(raw), 120.0);
        assert!((find("local_accel x").value(raw) - 1.0).abs() < 1e-6);
        // Unique names (the viewer selects channels by name).
        let mut names: Vec<&str> = ch.iter().map(|c| c.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ch.len());
    }
}
