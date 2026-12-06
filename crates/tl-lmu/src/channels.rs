//! Numeric channels of the telemetry record for analysis, with readable
//! names, units and conversions (Kelvin to °C, fractions to %, radians to °).

use core::mem::{offset_of, size_of};

use tl_analysis::units::{RAD_TO_DEG, WHEELS, ZERO_CELSIUS_K};
use tl_analysis::{Channel, ValueKind};

use crate::TELEMETRY_PAGE;
use crate::layout::{Telemetry, Vec3, Wheel};

const MS2_TO_G: f32 = 1.0 / 9.806_65;

/// Where the values of a [`Spec`] are in the record.
#[derive(Clone, Copy)]
enum Shape {
    /// One value at this offset.
    One(usize),
    /// A vector at this offset: `name x`, `name y`, `name z`.
    Vec3(usize),
    /// One value per wheel (FL, FR, RL, RR) at this offset inside [`Wheel`].
    Wheel(usize),
}

/// One row of [`CHANNELS`]: a channel, or one channel per axis or wheel.
#[derive(Clone, Copy)]
struct Spec {
    /// Name of the channel, or the base name of an axis or wheel group.
    name: &'static str,
    shape: Shape,
    kind: ValueKind,
    unit: &'static str,
    scale: f32,
    add: f32,
}

const fn one(
    name: &'static str,
    offset: usize,
    kind: ValueKind,
    unit: &'static str,
    scale: f32,
) -> Spec {
    Spec {
        name,
        shape: Shape::One(offset),
        kind,
        unit,
        scale,
        add: 0.0,
    }
}

/// One `f64` value.
const fn f64v(name: &'static str, offset: usize, unit: &'static str, scale: f32) -> Spec {
    one(name, offset, ValueKind::F64, unit, scale)
}

/// One `f32` value.
const fn f32v(name: &'static str, offset: usize, unit: &'static str, scale: f32) -> Spec {
    one(name, offset, ValueKind::F32, unit, scale)
}

/// One `i32` value.
const fn i32v(name: &'static str, offset: usize, unit: &'static str, scale: f32) -> Spec {
    one(name, offset, ValueKind::I32, unit, scale)
}

/// One `u8` flag.
const fn u8v(name: &'static str, offset: usize) -> Spec {
    one(name, offset, ValueKind::U8, "", 1.0)
}

/// A vector of three `f64` values.
const fn vec3(name: &'static str, offset: usize, unit: &'static str, scale: f32) -> Spec {
    Spec {
        name,
        shape: Shape::Vec3(offset),
        kind: ValueKind::F64,
        unit,
        scale,
        add: 0.0,
    }
}

/// An `f64` value for each wheel; `field` is its offset in [`Wheel`].
const fn wheel(name: &'static str, field: usize, unit: &'static str, scale: f32) -> Spec {
    Spec {
        name,
        shape: Shape::Wheel(field),
        kind: ValueKind::F64,
        unit,
        scale,
        add: 0.0,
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

/// The channels of the telemetry record, in the order they are listed.
static CHANNELS: &[Spec] = &[
    // Driving: forward speed is -z in the local frame (+z points backwards).
    f64v(
        "speed_kmh",
        t!(local_vel) + offset_of!(Vec3, z),
        "km/h",
        -3.6,
    ),
    f64v("engine_rpm", t!(engine_rpm), "rpm", 1.0),
    i32v("gear", t!(gear), "", 1.0),
    f64v("throttle", t!(unfiltered_throttle), "%", 100.0),
    f64v("brake", t!(unfiltered_brake), "%", 100.0),
    f64v("steering", t!(unfiltered_steering), "%", 100.0),
    // The same input as published, -1 (left) to 1 (right): the common
    // steering channel of overlay widgets uses this range in every game.
    f64v("steering_input", t!(unfiltered_steering), "", 1.0),
    // Lock-to-lock rotation of the wheel the driver sees, in degrees.
    f32v(
        "steering_wheel_range",
        t!(visual_steering_wheel_range),
        "°",
        1.0,
    ),
    f64v("clutch", t!(unfiltered_clutch), "%", 100.0),
    f64v("filtered_throttle", t!(filtered_throttle), "%", 100.0),
    f64v("filtered_brake", t!(filtered_brake), "%", 100.0),
    f64v("filtered_steering", t!(filtered_steering), "%", 100.0),
    f64v("filtered_clutch", t!(filtered_clutch), "%", 100.0),
    f64v(
        "steering_shaft_torque",
        t!(steering_shaft_torque),
        "Nm",
        1.0,
    ),
    // Engine and hybrid.
    f64v("engine_torque", t!(engine_torque), "Nm", 1.0),
    f64v("engine_max_rpm", t!(engine_max_rpm), "rpm", 1.0),
    f64v("clutch_rpm", t!(clutch_rpm), "rpm", 1.0),
    f64v("engine_water_temp", t!(engine_water_temp), "°C", 1.0),
    f64v("engine_oil_temp", t!(engine_oil_temp), "°C", 1.0),
    f64v("turbo_boost_pressure", t!(turbo_boost_pressure), "", 1.0),
    f64v("fuel", t!(fuel), "l", 1.0),
    f64v("battery_charge", t!(battery_charge_fraction), "%", 100.0),
    f64v(
        "electric_motor_torque",
        t!(electric_boost_motor_torque),
        "Nm",
        1.0,
    ),
    f64v(
        "electric_motor_rpm",
        t!(electric_boost_motor_rpm),
        "rpm",
        1.0,
    ),
    f64v(
        "electric_motor_temp",
        t!(electric_boost_motor_temperature),
        "°C",
        1.0,
    ),
    f32v("regen", t!(regen), "kW", 1.0),
    f32v("soc", t!(soc), "", 1.0),
    f32v("virtual_energy", t!(virtual_energy), "", 1.0),
    // Driver aids and settings.
    u8v("abs_active", t!(abs_active)),
    u8v("tc_active", t!(tc_active)),
    u8v("tc", t!(tc)),
    u8v("tc_slip", t!(tc_slip)),
    u8v("tc_cut", t!(tc_cut)),
    u8v("abs", t!(abs)),
    u8v("motor_map", t!(motor_map)),
    u8v("migration", t!(migration)),
    u8v("front_anti_sway", t!(front_anti_sway)),
    u8v("rear_anti_sway", t!(rear_anti_sway)),
    u8v("speed_limiter_active", t!(speed_limiter_active)),
    u8v("lap_invalidated", t!(lap_invalidated)),
    u8v("track_limits_steps", t!(track_limits_steps)),
    f64v("rear_brake_bias", t!(rear_brake_bias), "%", 100.0),
    f64v("delta_best", t!(delta_best), "s", 1.0),
    i32v("lap_number", t!(lap_number), "", 1.0),
    // Chassis and aero.
    vec3("local_vel", t!(local_vel), "m/s", 1.0),
    vec3("local_accel", t!(local_accel), "g", MS2_TO_G),
    vec3("local_rot", t!(local_rot), "°/s", RAD_TO_DEG),
    f64v("front_ride_height", t!(front_ride_height), "mm", 1000.0),
    f64v("rear_ride_height", t!(rear_ride_height), "mm", 1000.0),
    f64v("front_wing_height", t!(front_wing_height), "mm", 1000.0),
    f64v("front_downforce", t!(front_downforce), "N", 1.0),
    f64v("rear_downforce", t!(rear_downforce), "N", 1.0),
    f64v("drag", t!(drag), "N", 1.0),
    f64v(
        "front_3rd_deflection",
        t!(front_3rd_deflection),
        "mm",
        1000.0,
    ),
    f64v("rear_3rd_deflection", t!(rear_3rd_deflection), "mm", 1000.0),
    vec3("pos", t!(pos), "m", 1.0),
    // Wheels.
    wheel(
        "suspension_deflection",
        w!(suspension_deflection),
        "mm",
        1000.0,
    ),
    wheel("ride_height", w!(ride_height), "mm", 1000.0),
    wheel("susp_force", w!(susp_force), "N", 1.0),
    wheel("brake_temp", w!(brake_temp), "°C", 1.0),
    wheel("brake_pressure", w!(brake_pressure), "%", 100.0),
    wheel("wheel_rotation", w!(rotation), "rad/s", 1.0),
    wheel("camber", w!(camber), "°", RAD_TO_DEG),
    wheel("toe", w!(toe), "°", RAD_TO_DEG),
    wheel("lateral_force", w!(lateral_force), "N", 1.0),
    wheel("longitudinal_force", w!(longitudinal_force), "N", 1.0),
    wheel("tire_load", w!(tire_load), "N", 1.0),
    wheel("grip_fract", w!(grip_fract), "", 1.0),
    wheel("tire_pressure", w!(pressure), "kPa", 1.0),
    wheel("tire_wear", w!(wear), "%", 100.0),
    // Tyre temperatures: left, centre, right; Kelvin in the game.
    Spec {
        add: -(ZERO_CELSIUS_K as f32),
        ..wheel("tire_temp_l", w!(temperature), "°C", 1.0)
    },
    Spec {
        add: -(ZERO_CELSIUS_K as f32),
        ..wheel("tire_temp_c", w!(temperature) + 8, "°C", 1.0)
    },
    Spec {
        add: -(ZERO_CELSIUS_K as f32),
        ..wheel("tire_temp_r", w!(temperature) + 16, "°C", 1.0)
    },
    Spec {
        add: -(ZERO_CELSIUS_K as f32),
        ..wheel("tire_carcass_temp", w!(tire_carcass_temperature), "°C", 1.0)
    },
    Spec {
        add: -(ZERO_CELSIUS_K as f32),
        ..wheel(
            "tire_inner_temp_l",
            w!(tire_inner_layer_temperature),
            "°C",
            1.0,
        )
    },
    Spec {
        add: -(ZERO_CELSIUS_K as f32),
        ..wheel(
            "tire_inner_temp_c",
            w!(tire_inner_layer_temperature) + 8,
            "°C",
            1.0,
        )
    },
    Spec {
        add: -(ZERO_CELSIUS_K as f32),
        ..wheel(
            "tire_inner_temp_r",
            w!(tire_inner_layer_temperature) + 16,
            "°C",
            1.0,
        )
    },
    wheel(
        "vertical_tire_deflection",
        w!(vertical_tire_deflection),
        "mm",
        1000.0,
    ),
    wheel("lateral_patch_vel", w!(lateral_patch_vel), "m/s", 1.0),
    wheel(
        "longitudinal_patch_vel",
        w!(longitudinal_patch_vel),
        "m/s",
        1.0,
    ),
    wheel("lateral_ground_vel", w!(lateral_ground_vel), "m/s", 1.0),
    wheel(
        "longitudinal_ground_vel",
        w!(longitudinal_ground_vel),
        "m/s",
        1.0,
    ),
];

/// All channels of the telemetry record, from [`CHANNELS`].
pub fn telemetry_channels() -> Vec<Channel> {
    let mut out = Vec::new();
    for spec in CHANNELS {
        let mut push = |name: String, offset: usize| {
            out.push(Channel {
                page: TELEMETRY_PAGE,
                group: spec.name,
                name,
                offset,
                kind: spec.kind,
                unit: spec.unit,
                scale: spec.scale,
                add: spec.add,
            });
        };
        match spec.shape {
            Shape::One(offset) => push(spec.name.to_string(), offset),
            Shape::Vec3(offset) => {
                for (axis, part) in [
                    ("x", offset_of!(Vec3, x)),
                    ("y", offset_of!(Vec3, y)),
                    ("z", offset_of!(Vec3, z)),
                ] {
                    push(format!("{} {axis}", spec.name), offset + part);
                }
            }
            Shape::Wheel(field) => {
                for (i, w) in WHEELS.iter().enumerate() {
                    push(
                        format!("{} {w}", spec.name),
                        offset_of!(Telemetry, wheel) + i * size_of::<Wheel>() + field,
                    );
                }
            }
        }
    }
    out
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

    /// The whole output, one `Debug` line per channel in order: names, groups,
    /// offsets, types, units, scales and offsets of the values.
    fn dump() -> String {
        telemetry_channels()
            .iter()
            .map(|c| format!("{c:?}\n"))
            .collect()
    }

    #[test]
    fn output_matches_snapshot() {
        // Git may check the file out with CRLF line ends.
        let snapshot = include_str!("channels/snapshot.txt").replace("\r\n", "\n");
        assert_eq!(dump(), snapshot);
    }
}
