//! Human-readable description of status changes, shared by the console
//! output and the tray app's log file.

use tl_capture::{CaptureState, Phase, StatusSnapshot};
use tl_games::Game;

/// Status of every watched game.
pub type Statuses = [(&'static Game, StatusSnapshot)];

/// What changed in each game's status, as `(game, line)` pairs. A game
/// missing from `old` is compared against the default (empty) status.
pub fn changes_by_game(old: &Statuses, new: &Statuses) -> Vec<(&'static Game, String)> {
    let empty = StatusSnapshot::default();
    new.iter()
        .flat_map(|(game, s)| {
            let before = old
                .iter()
                .find(|(g, _)| g.id == game.id)
                .map_or(&empty, |(_, s)| s);
            changes(before, s)
                .into_iter()
                .map(move |line| (*game, line))
        })
        .collect()
}

/// Lines describing what changed between two status snapshots.
pub fn changes(old: &StatusSnapshot, new: &StatusSnapshot) -> Vec<String> {
    let mut out = Vec::new();
    if new.state != old.state {
        out.push(format!("[{:?}]", new.state));
    }
    if new.state == CaptureState::Recording
        && old.state == CaptureState::Recording
        && new.phase != old.phase
        && let Some(p) = new.phase
    {
        out.push(format!("  game {}", phase_name(p)));
    }
    if new.current_file != old.current_file
        && let Some(f) = &new.current_file
    {
        out.push(format!("  writing {}", f.display()));
    }
    if new.last_file != old.last_file
        && let Some(f) = &new.last_file
    {
        out.push(format!(
            "  saved   {} ({} frames, {}, {} dropped)",
            f.display(),
            new.frames_written,
            format_mb(new.bytes_written, 2),
            new.dropped_frames
        ));
    }
    if new.warning != old.warning
        && let Some(w) = &new.warning
    {
        out.push(format!("  WARNING: {w}"));
    }
    if new.error != old.error
        && let Some(e) = &new.error
    {
        out.push(format!("  ERROR: {e}"));
    }
    out
}

/// Megabytes (10^6 bytes) with `decimals` decimal places, e.g. `1.5 MB`.
pub fn format_mb(bytes: u64, decimals: usize) -> String {
    format!("{:.*} MB", decimals, bytes as f64 / 1e6)
}

fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Live => "live (recording)",
        Phase::Paused => "paused (nothing written)",
        Phase::Menu => "in menu (nothing written)",
        Phase::Replay => "in replay (nothing written)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn status(state: CaptureState) -> StatusSnapshot {
        StatusSnapshot {
            state,
            ..StatusSnapshot::default()
        }
    }

    #[test]
    fn describes_what_changed() {
        let old = status(CaptureState::Attached);
        assert!(changes(&old, &old).is_empty());

        let mut new = status(CaptureState::Recording);
        new.current_file = Some(PathBuf::from("a.tlr.part"));
        new.warning = Some("low disk space".into());
        assert_eq!(
            changes(&old, &new),
            [
                "[Recording]",
                "  writing a.tlr.part",
                "  WARNING: low disk space"
            ]
        );

        let mut paused = new.clone();
        paused.phase = Some(Phase::Paused);
        assert_eq!(changes(&new, &paused), ["  game paused (nothing written)"]);

        let mut saved = status(CaptureState::Attached);
        saved.last_file = Some(PathBuf::from("a.tlr"));
        saved.frames_written = 10;
        saved.bytes_written = 2_000_000;
        saved.error = Some("disk full".into());
        let lines = changes(&paused, &saved);
        assert_eq!(lines[0], "[Attached]");
        assert_eq!(lines[1], "  saved   a.tlr (10 frames, 2.00 MB, 0 dropped)");
        assert_eq!(lines[2], "  ERROR: disk full");
    }

    #[test]
    fn megabytes_with_decimals() {
        assert_eq!(format_mb(1_500_000, 1), "1.5 MB");
        assert_eq!(format_mb(2_000_000, 2), "2.00 MB");
        assert_eq!(format_mb(0, 2), "0.00 MB");
    }

    #[test]
    fn changes_are_matched_by_game() {
        let (acr, lmu) = (tl_games::get("acr").unwrap(), tl_games::get("lmu").unwrap());
        let old = [(acr, status(CaptureState::Attached))];
        let new = [
            (lmu, status(CaptureState::Waiting)),
            (acr, status(CaptureState::Attached)),
        ];
        // ACR did not change; LMU is new and compared with the default (Waiting).
        assert!(changes_by_game(&old, &new).is_empty());
        let new = [(acr, status(CaptureState::Recording))];
        let lines = changes_by_game(&old, &new);
        assert_eq!(lines.len(), 1);
        assert_eq!((lines[0].0.id, lines[0].1.as_str()), ("acr", "[Recording]"));
    }
}
