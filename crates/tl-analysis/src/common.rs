//! Channels every game publishes under its own name. Overlay widgets bind to
//! these, so one widget works in every game; each game maps them to its own
//! channel names with [`crate::GameDecoder::common_channel`].

/// A value most games publish, independent of the game's channel names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CommonChannel {
    /// Speed in km/h.
    Speed,
    /// Gear: -1 reverse, 0 neutral, 1 first.
    Gear,
    /// Engine speed in rpm.
    Rpm,
    /// Highest engine speed of the car in rpm.
    MaxRpm,
    /// Throttle pedal, 0..100 %.
    Throttle,
    /// Brake pedal, 0..100 %.
    Brake,
    /// Clutch pedal, 0..100 %.
    Clutch,
    /// Steering input from -1 (full left) to 1 (full right).
    Steering,
    /// Fuel in the tank in litres.
    Fuel,
    /// Engine water temperature in °C.
    WaterTemp,
    /// Lock-to-lock rotation of the steering wheel in degrees.
    SteeringLock,
}

impl CommonChannel {
    pub const ALL: [CommonChannel; 11] = [
        Self::Speed,
        Self::Gear,
        Self::Rpm,
        Self::MaxRpm,
        Self::Throttle,
        Self::Brake,
        Self::Clutch,
        Self::Steering,
        Self::Fuel,
        Self::WaterTemp,
        Self::SteeringLock,
    ];

    /// Name used in settings files and formulas (`max_rpm`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Speed => "speed",
            Self::Gear => "gear",
            Self::Rpm => "rpm",
            Self::MaxRpm => "max_rpm",
            Self::Throttle => "throttle",
            Self::Brake => "brake",
            Self::Clutch => "clutch",
            Self::Steering => "steering",
            Self::Fuel => "fuel",
            Self::WaterTemp => "water_temp",
            Self::SteeringLock => "steering_lock",
        }
    }

    /// The channel with this [`CommonChannel::key`].
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    /// Name shown in the user interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Speed => "Speed",
            Self::Gear => "Gear",
            Self::Rpm => "Engine speed",
            Self::MaxRpm => "Maximum engine speed",
            Self::Throttle => "Throttle",
            Self::Brake => "Brake",
            Self::Clutch => "Clutch",
            Self::Steering => "Steering",
            Self::Fuel => "Fuel",
            Self::WaterTemp => "Water temperature",
            Self::SteeringLock => "Steering lock",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Speed => "km/h",
            Self::Gear | Self::Steering => "",
            Self::Rpm | Self::MaxRpm => "rpm",
            Self::Throttle | Self::Brake | Self::Clutch => "%",
            Self::Fuel => "l",
            Self::WaterTemp => "°C",
            Self::SteeringLock => "°",
        }
    }
}

/// Gear as shown to the driver: `R`, `N`, `1`, `2`, ...
pub fn gear_label(gear: f32) -> String {
    let g = gear.round();
    if !g.is_finite() {
        String::new()
    } else if g < 0.0 {
        "R".into()
    } else if g == 0.0 {
        "N".into()
    } else {
        format!("{g}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_round_trip() {
        for c in CommonChannel::ALL {
            assert_eq!(CommonChannel::from_key(c.key()), Some(c));
            assert_eq!(
                CommonChannel::ALL
                    .iter()
                    .filter(|o| o.key() == c.key())
                    .count(),
                1
            );
        }
        assert_eq!(CommonChannel::from_key("nothing"), None);
    }

    #[test]
    fn gear_labels() {
        assert_eq!(gear_label(-1.0), "R");
        assert_eq!(gear_label(0.0), "N");
        assert_eq!(gear_label(1.0), "1");
        assert_eq!(gear_label(5.9999), "6");
        assert_eq!(gear_label(f32::NAN), "");
    }
}
