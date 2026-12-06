//! The overlay's widget settings: the delta, the enabled custom widgets, the
//! output folders and the steering lock table, read from the config file.

use tl_settings::Config;
use tl_settings::applog::AppLog;
use tl_settings::overlay_config::{CustomWidgetConfig, WidgetId};
use tl_widgets::{CompiledWidget, SampleValues, Widget};

use super::{App, DELTA_REDRAW_EVERY_S};
use crate::slots::{Slot, reconcile};

/// An enabled custom widget with its checked formulas.
pub(super) struct Custom {
    pub(super) cfg: CustomWidgetConfig,
    pub(super) compiled: CompiledWidget,
    /// Values for edit mode and the preview.
    pub(super) sample: SampleValues,
}

impl Custom {
    fn new(cfg: CustomWidgetConfig, log: &mut AppLog) -> Self {
        let (compiled, errors) = cfg.widget.compile();
        for e in errors {
            log.line(&format!(
                "widget '{}': computed channel {e} (left out)",
                cfg.widget.name
            ));
        }
        Self {
            sample: SampleValues::new(&cfg.widget),
            compiled,
            cfg,
        }
    }

    pub(super) fn widget(&self) -> &Widget {
        &self.cfg.widget
    }
}

impl App {
    pub(super) fn reload_settings(&mut self) {
        match Config::load(&self.opts.config) {
            Ok(c) => {
                let overlays = c.overlays.clamped();
                self.delta = overlays.delta;
                self.steering_locks = overlays.steering_locks;
                let log = &mut self.log;
                self.custom = overlays
                    .widgets
                    .into_iter()
                    .filter(|w| w.widget.enabled)
                    .map(|cfg| Custom::new(cfg, log))
                    .collect();
                self.output = c.output_config();
            }
            Err(e) => self.log.line(&format!("cannot read the settings: {e:#}")),
        }
        // The user may have edited the table while driving.
        self.refresh_steering_lock();
        // The widgets may have changed: work out their needs again.
        self.needs_for = None;
        let wanted: Vec<WidgetId> = std::iter::once(WidgetId::Delta)
            .chain(self.custom.iter().map(|c| WidgetId::Custom(c.widget().id)))
            .collect();
        let (log, edit) = (&mut self.log, self.edit);
        reconcile(
            &mut self.slots,
            &wanted,
            |s: &Slot| s.id,
            |id| match Slot::new(id, DELTA_REDRAW_EVERY_S) {
                Ok(mut s) => {
                    s.window.set_interactive(edit);
                    Some(s)
                }
                Err(e) => {
                    log.line(&format!("cannot create an overlay window: {e}"));
                    None
                }
            },
        );
        for slot in &mut self.slots {
            if let WidgetId::Custom(n) = slot.id
                && let Some(c) = self.custom.iter().find(|c| c.widget().id == n)
            {
                slot.redraw_every_s = 1.0 / f64::from(c.widget().redraw_hz.max(1));
            }
            slot.invalidate();
        }
        // A changed file is read again: it may be a new recording.
        self.loader.reload();
        self.request_reference();
    }
}
