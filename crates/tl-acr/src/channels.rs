//! Numeric channels of the ACR pages for analysis: every scalar element of
//! the physics and graphics pages with a readable name, unit and the
//! conversion from the raw value (e.g. Kelvin to °C).

use crate::field::FieldKind;
use crate::{FieldDesc, Page};

const WHEELS: [&str; 4] = ["FL", "FR", "RL", "RR"];
const AXES: [&str; 3] = ["x", "y", "z"];

/// One numeric value inside a page: `value = raw * scale + add`.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub page: Page,
    /// Struct field the channel belongs to (arrays give several channels).
    pub field: &'static str,
    /// Display name, e.g. `wheel_load FL`.
    pub name: String,
    pub offset: usize,
    pub kind: FieldKind,
    pub unit: &'static str,
    pub scale: f32,
    pub add: f32,
}

impl Channel {
    /// Converted value of this channel in a raw page.
    #[inline]
    pub fn value(&self, page: &[u8]) -> f32 {
        let b = [
            page[self.offset],
            page[self.offset + 1],
            page[self.offset + 2],
            page[self.offset + 3],
        ];
        let raw = match self.kind {
            FieldKind::F32 => f32::from_le_bytes(b),
            FieldKind::I32 => i32::from_le_bytes(b) as f32,
            FieldKind::WChar => f32::NAN,
        };
        raw * self.scale + self.add
    }
}

/// Unit and conversion `(unit, scale, add)` of a field.
fn conversion(page: Page, field: &str) -> (&'static str, f32, f32) {
    const RAD_TO_DEG: f32 = 180.0 / std::f32::consts::PI;
    match (page, field) {
        (_, "speed_kmh") => ("km/h", 1.0, 0.0),
        (_, "rpms" | "current_max_rpm") => ("rpm", 1.0, 0.0),
        (_, "gas" | "brake" | "clutch") => ("%", 100.0, 0.0),
        // ACC encoding: 0 = reverse, 1 = neutral, 2 = first gear.
        (_, "gear") => ("", 1.0, -1.0),
        (_, "velocity" | "local_velocity") => ("m/s", 1.0, 0.0),
        (_, "acc_g") => ("g", 1.0, 0.0),
        (_, "heading" | "pitch" | "roll") => ("°", RAD_TO_DEG, 0.0),
        (_, "local_angular_vel" | "wheel_angular_speed") => ("rad/s", 1.0, 0.0),
        (_, "wheels_pressure") => ("psi", 1.0, 0.0),
        (_, "wheel_load" | "fx" | "fy") => ("N", 1.0, 0.0),
        (_, "mz") => ("Nm", 1.0, 0.0),
        (_, "suspension_travel") => ("mm", 1000.0, 0.0),
        (_, "fuel") => ("l", 1.0, 0.0),
        (_, "distance_traveled" | "car_coordinates") => ("m", 1.0, 0.0),
        // ACR reports physics temperatures in Kelvin.
        (Page::Physics, f) if f.contains("temp") => ("°C", 1.0, -273.15),
        _ => ("", 1.0, 0.0),
    }
}

fn element_names(field: &FieldDesc, count: usize) -> Vec<String> {
    match count {
        1 => vec![field.name.to_string()],
        3 => AXES.iter().map(|a| format!("{} {a}", field.name)).collect(),
        4 => WHEELS
            .iter()
            .map(|w| format!("{} {w}", field.name))
            .collect(),
        12 => WHEELS
            .iter()
            .flat_map(|w| AXES.iter().map(move |a| format!("{} {w} {a}", field.name)))
            .collect(),
        n => (0..n).map(|i| format!("{}[{i}]", field.name)).collect(),
    }
}

/// All numeric channels of a page.
pub fn page_channels(page: Page) -> Vec<Channel> {
    let mut out = Vec::new();
    for f in page.fields() {
        if f.is_padding() || f.kind == FieldKind::WChar {
            continue;
        }
        let count = match f.name {
            // Only the player's car (index 0) is interesting.
            "car_coordinates" => 3,
            // Other per-car arrays.
            _ if f.count > 12 => continue,
            _ => f.count,
        };
        let (unit, scale, add) = conversion(page, f.name);
        for (i, name) in element_names(f, count).into_iter().enumerate() {
            out.push(Channel {
                page,
                field: f.name,
                name,
                offset: f.offset + i * f.kind.size(),
                kind: f.kind,
                unit,
                scale,
                add,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Physics;
    use zerocopy::{FromZeros, IntoBytes};

    #[test]
    fn names_and_conversions() {
        let ch = page_channels(Page::Physics);
        let find = |n: &str| ch.iter().find(|c| c.name == n).unwrap().clone();

        let mut p = Physics::new_zeroed();
        p.wheel_load = [1.0, 2.0, 3.0, 4.0];
        p.tyre_core_temperature[2] = 353.15;
        p.gear = 3;
        p.gas = 0.5;
        p.tyre_contact_point[3][1] = 7.0;
        let raw = p.as_bytes();

        assert_eq!(find("wheel_load RL").value(raw), 3.0);
        assert!((find("tyre_core_temperature RL").value(raw) - 80.0).abs() < 1e-3);
        assert_eq!(find("gear").value(raw), 2.0);
        assert_eq!(find("gas").value(raw), 50.0);
        assert_eq!(find("tyre_contact_point RR y").value(raw), 7.0);
        assert!(ch.iter().all(|c| c.kind != FieldKind::WChar));
    }

    #[test]
    fn graphics_keeps_only_player_coordinates() {
        let ch = page_channels(Page::Graphics);
        let coords: Vec<_> = ch.iter().filter(|c| c.field == "car_coordinates").collect();
        assert_eq!(coords.len(), 3);
        assert!(ch.iter().all(|c| c.field != "car_id"));
    }
}
