//! Where an element gets its value from.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Deserialize, Deserializer};
use serde::{Serialize, Serializer};
use tl_analysis::CommonChannel;

/// Lap timing values every game can provide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimingValue {
    Delta,
    Predicted,
    RunTime,
    Reference,
}

impl TimingValue {
    pub const ALL: [TimingValue; 4] =
        [Self::Delta, Self::Predicted, Self::RunTime, Self::Reference];

    pub fn key(self) -> &'static str {
        match self {
            Self::Delta => "delta",
            Self::Predicted => "predicted",
            Self::RunTime => "run_time",
            Self::Reference => "reference",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == key)
    }
}

/// A value an element displays.
///
/// Text form (used in settings files), always with an explicit prefix:
///
/// - `common:rpm` - a [`CommonChannel`] by its key,
/// - `channel:acr:wheel_load FL` - a game channel; the game id ends at the
///   first `:` after the prefix, the rest is the channel name (spaces and
///   colons allowed),
/// - `computed:balance` - a computed channel of the widget,
/// - `timing:delta` - a [`TimingValue`] by its key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    Common(CommonChannel),
    Channel { game: String, name: String },
    Computed(String),
    Timing(TimingValue),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Common(c) => write!(f, "common:{}", c.key()),
            Self::Channel { game, name } => write!(f, "channel:{game}:{name}"),
            Self::Computed(n) => write!(f, "computed:{n}"),
            Self::Timing(t) => write!(f, "timing:{}", t.key()),
        }
    }
}

impl FromStr for Source {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let (prefix, rest) = s
            .split_once(':')
            .ok_or_else(|| format!("source {s:?} needs a prefix such as 'common:'"))?;
        match prefix {
            "common" => CommonChannel::from_key(rest)
                .map(Self::Common)
                .ok_or_else(|| format!("unknown common channel {rest:?}")),
            "channel" => match rest.split_once(':') {
                Some((game, name)) if !game.is_empty() && !name.is_empty() => Ok(Self::Channel {
                    game: game.to_string(),
                    name: name.to_string(),
                }),
                _ => Err(format!("source {s:?} must look like 'channel:game:name'")),
            },
            "computed" if !rest.is_empty() => Ok(Self::Computed(rest.to_string())),
            "computed" => Err("computed source has no name".to_string()),
            "timing" => TimingValue::from_key(rest)
                .map(Self::Timing)
                .ok_or_else(|| format!("unknown timing value {rest:?}")),
            _ => Err(format!("unknown source prefix {prefix:?}")),
        }
    }
}

impl Serialize for Source {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(de::Error::custom)
    }
}
