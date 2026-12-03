//! Human-readable description of status changes, shared by the console
//! output and the tray app's log file.

use tl_capture::StatusSnapshot;

/// Lines describing what changed between two status snapshots.
pub fn changes(old: &StatusSnapshot, new: &StatusSnapshot) -> Vec<String> {
    let mut out = Vec::new();
    if new.state != old.state {
        out.push(format!("[{:?}]", new.state));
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
