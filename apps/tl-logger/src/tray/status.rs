use tl_capture::{CaptureState, Phase, StatusSnapshot};
use tl_games::Game;
use tl_logger::report;

use crate::icons::Look;

/// One line for the tray menu and tooltip. `game` is the game of `s`;
/// `watched` the names of all watched games.
pub(super) fn status_text(game: Option<&Game>, s: &StatusSnapshot, watched: &[&str]) -> String {
    let game = game.map_or("the game", |g| g.name);
    match s.state {
        CaptureState::Recording => {
            let what = match s.phase {
                Some(Phase::Paused) => "paused, nothing written",
                Some(Phase::Menu) => "in menu, nothing written",
                Some(Phase::Replay) => "replay, nothing written",
                Some(Phase::Live) | None => "driving",
            };
            let mut t = format!(
                "Recording {game} ({what}): {}",
                report::format_mb(s.bytes_written, 1)
            );
            if s.dropped_frames > 0 {
                t.push_str(&format!(", {} frames dropped", s.dropped_frames));
            }
            t
        }
        CaptureState::Attached if !s.auto_record => {
            format!("{game} running, automatic recording off")
        }
        CaptureState::Attached => format!("{game} running, waiting for driving"),
        CaptureState::Waiting if !s.auto_record => {
            "Waiting for a game, automatic recording off".to_string()
        }
        CaptureState::Waiting if watched.is_empty() => {
            "No game enabled in the settings".to_string()
        }
        CaptureState::Waiting => format!("Waiting for {}", watched.join(", ")),
        CaptureState::Stopped => "Stopped".to_string(),
    }
}

pub(super) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max - 3).collect();
    t.push_str("...");
    t
}

/// The tray icon for a status: recording, paused, attached or waiting.
pub(super) fn look(s: &StatusSnapshot) -> Look {
    match s.state {
        CaptureState::Recording if s.phase.is_some_and(|p| p != Phase::Live) => Look::RecordingIdle,
        CaptureState::Recording => Look::Recording,
        _ if !s.auto_record => Look::Paused,
        CaptureState::Attached => Look::Attached,
        CaptureState::Waiting | CaptureState::Stopped => Look::Waiting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::TOOLTIP_MAX;

    #[test]
    fn truncates_on_characters() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("ąęśćżźółń-abc", 8), "ąęśćż...");
        assert_eq!(
            truncate(&"x".repeat(200), TOOLTIP_MAX).chars().count(),
            TOOLTIP_MAX
        );
    }

    #[test]
    fn status_lines() {
        let acr = tl_games::get("acr");
        let mut s = StatusSnapshot {
            state: CaptureState::Waiting,
            auto_record: true,
            ..StatusSnapshot::default()
        };
        assert_eq!(
            status_text(None, &s, &[]),
            "No game enabled in the settings"
        );
        assert_eq!(status_text(None, &s, &["A", "B"]), "Waiting for A, B");
        s.state = CaptureState::Recording;
        s.phase = Some(Phase::Paused);
        s.bytes_written = 1_500_000;
        s.dropped_frames = 3;
        assert_eq!(
            status_text(acr, &s, &[]),
            "Recording Assetto Corsa Rally (paused, nothing written): 1.5 MB, 3 frames dropped"
        );
        s.state = CaptureState::Attached;
        s.auto_record = false;
        assert_eq!(
            status_text(acr, &s, &[]),
            "Assetto Corsa Rally running, automatic recording off"
        );
    }

    #[test]
    fn looks_follow_the_state() {
        let mut s = StatusSnapshot {
            state: CaptureState::Waiting,
            auto_record: true,
            ..StatusSnapshot::default()
        };
        assert_eq!(look(&s), Look::Waiting);
        s.state = CaptureState::Stopped;
        assert_eq!(look(&s), Look::Waiting);
        s.state = CaptureState::Attached;
        assert_eq!(look(&s), Look::Attached);
        s.auto_record = false;
        assert_eq!(look(&s), Look::Paused);
        s.state = CaptureState::Recording;
        s.phase = Some(Phase::Live);
        assert_eq!(look(&s), Look::Recording);
        s.phase = Some(Phase::Menu);
        assert_eq!(look(&s), Look::RecordingIdle);
        s.phase = None;
        assert_eq!(look(&s), Look::Recording);
    }
}
