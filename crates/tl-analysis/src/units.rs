//! Units and conversions shared by the game crates.

/// 0 °C in Kelvin. Games report temperatures in Kelvin.
pub const ZERO_CELSIUS_K: f64 = 273.15;

/// Radians to degrees.
pub const RAD_TO_DEG: f32 = 180.0 / std::f32::consts::PI;

/// Wheel names in the order the games store them: front left, front right,
/// rear left, rear right.
pub const WHEELS: [&str; 4] = ["FL", "FR", "RL", "RR"];
