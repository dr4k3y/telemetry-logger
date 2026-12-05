use std::sync::atomic::Ordering;
use std::time::Instant;

use tl_logger::overlay_process::{OverlayProcess, format_exit_code};

use super::App;
use tl_win::ui::ThreadTimer;

impl App {
    /// Run the overlay program exactly while an overlay is switched on.
    pub(super) fn update_overlay(&mut self) {
        let wanted = self.config.overlays.any_enabled();
        if !wanted {
            self.overlay_retry = None;
            if let Some(o) = self.overlay.take() {
                self.log.line("overlay stopped");
                o.stop();
            }
            return;
        }
        if self.overlay.as_mut().is_some_and(OverlayProcess::running) {
            return;
        }
        self.overlay_retry = None;
        let (exited, waker) = (self.overlay_exited.clone(), self.waker.clone());
        let on_exit = move || {
            exited.store(true, Ordering::Release);
            waker.wake();
        };
        match OverlayProcess::start(&self.config_path, self.sim, on_exit) {
            Ok(o) => {
                self.log.line(&format!("overlay started (pid {})", o.id()));
                self.overlay = Some(o);
            }
            Err(e) => self.log.line(&format!("cannot start the overlay: {e:#}")),
        }
    }

    /// The overlay exited without being asked to: start it again a little
    /// later, unless it keeps exiting.
    pub(super) fn on_overlay_exit(&mut self) {
        // None: stopped on purpose (switched off).
        let Some(mut o) = self.overlay.take() else {
            return;
        };
        if o.running() {
            // An older overlay exited; this one was started since.
            self.overlay = Some(o);
            return;
        }
        let code = o.exit_code();
        let now = Instant::now();
        match self.overlay_policy.after_exit(code, now) {
            Some(after) => {
                self.log.line(&format!(
                    "overlay exited (code {}), starting it again in {} s",
                    format_exit_code(code),
                    after.as_secs()
                ));
                let ms = u32::try_from(after.as_millis()).unwrap_or(u32::MAX);
                match ThreadTimer::start(ms) {
                    Ok(t) => self.overlay_retry = Some((now + after, t)),
                    Err(e) => self.log.line(&format!("cannot start a timer: {e}")),
                }
            }
            None => self.log.line(&format!(
                "overlay exited (code {}) and keeps exiting; it starts again when the settings change",
                format_exit_code(code)
            )),
        }
    }
}
