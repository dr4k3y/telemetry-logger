//! Every game's live channels: unique names, and common channels that map to
//! a live channel with the matching unit.

use std::collections::HashSet;

use tl_analysis::CommonChannel;
use tl_games::GAMES;

/// Common channels every game must publish.
const REQUIRED: [CommonChannel; 5] = [
    CommonChannel::Speed,
    CommonChannel::Gear,
    CommonChannel::Rpm,
    CommonChannel::Throttle,
    CommonChannel::Brake,
];

#[test]
fn live_channel_names_are_unique() {
    for g in GAMES {
        let live = g.decoder.live_channels();
        let names: HashSet<&str> = live.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.len(), live.len(), "{}", g.id);
    }
}

#[test]
fn common_channels_exist_with_matching_units() {
    for g in GAMES {
        let live = g.decoder.live_channels();
        for c in REQUIRED {
            assert!(g.decoder.common_channel(c).is_some(), "{}: {c:?}", g.id);
        }
        for c in CommonChannel::ALL {
            let Some(name) = g.decoder.common_channel(c) else {
                continue;
            };
            let ch = live
                .iter()
                .find(|l| l.name == name)
                .unwrap_or_else(|| panic!("{}: {name} missing", g.id));
            assert_eq!(ch.unit, c.unit(), "{}: {name}", g.id);
        }
    }
}

#[test]
fn acr_publishes_every_common_channel_but_the_steering_lock() {
    let acr = tl_games::get(tl_acr::GAME_ID).unwrap();
    for c in CommonChannel::ALL {
        assert_eq!(
            acr.decoder.common_channel(c).is_none(),
            c == CommonChannel::SteeringLock,
            "{c:?}"
        );
    }
}
