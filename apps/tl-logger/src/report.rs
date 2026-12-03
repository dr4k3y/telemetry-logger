//! Human-readable description of status changes, shared by the console
//! output and the tray app's log file.

use tl_capture::{CaptureState, Phase, StatusSnapshot};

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
            "  saved   {} ({} frames, {:.2} MB, {} dropped)",
            f.display(),
            new.frames_written,
            new.bytes_written as f64 / 1e6,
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

fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Live => "live (recording)",
        Phase::Paused => "paused (nothing written)",
        Phase::Menu => "in menu (nothing written)",
        Phase::Replay => "in replay (nothing written)",
    }
}
