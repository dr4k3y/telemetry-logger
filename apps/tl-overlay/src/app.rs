//! The overlay's message loop: polls the running game, keeps the delta and
//! shows it in a click-through window.
//!
//! The thread sleeps in `GetMessageW` between ticks of a thread timer: every
//! 2 s while no game runs, every 250 ms in menus and pauses and every 50 ms
//! (20 Hz) while driving. The window is redrawn only when what it shows
//! changes, and new values at most 10 times per second.

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tl_capture::OutputConfig;
use tl_live::{DeltaView, FollowEvent, LiveFollower, LiveSource, RefSource};
use tl_settings::Config;
use tl_settings::applog::AppLog;
use tl_settings::overlay_config::{DeltaOverlay, ReferenceMode, fractions, place};
use tl_win::ProcessWatch;
use tl_win::overlay::{Canvas, Monitor, OverlayWindow, WindowEvent, monitors};
use tl_win::ui::{LoopEvent, NamedEvent, ThreadTimer, Waker, run_message_loop};

use crate::reference::{Loader, Request};
use crate::widgets::{
    self,
    delta::{self, DeltaFrame},
};

const IDLE_MS: u32 = 2000;
const MENU_MS: u32 = 250;
const DRIVING_MS: u32 = 50;
const EDIT_MS: u32 = 100;
/// How long the sample values are shown after "test overlay".
const PREVIEW: Duration = Duration::from_secs(10);
/// How often the window is put on top again while shown.
const TOPMOST_EVERY_S: f64 = 2.0;
/// Scale step of Ctrl + mouse wheel in edit mode.
const SCALE_STEP: f32 = 0.1;
/// Values are redrawn at most this often (10 Hz); a change of what is shown
/// (appearing, the result at the finish, edit mode) is drawn at once.
const REDRAW_EVERY_S: f64 = 0.1;
/// How often the monitor list (positions, DPI) is read again.
const MONITORS_EVERY_S: f64 = 2.0;
/// Used when the system reports no monitor.
const FALLBACK_MONITOR: Monitor = Monitor {
    rect: tl_win::overlay::Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    },
    dpi: 96,
    primary: true,
};

/// How the program was started.
pub struct Options {
    pub config: PathBuf,
    pub sim: bool,
    /// Exit when this process (the logger) ends.
    pub parent: Option<u32>,
    /// Show sample values, then exit (unless started by the logger).
    pub preview: bool,
    /// Start in edit mode, exit when done (unless started by the logger).
    pub edit: bool,
}

/// Flags set by the event watcher threads.
#[derive(Default, Clone)]
struct Flags {
    settings: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    preview: Arc<AtomicBool>,
    edit: Arc<AtomicBool>,
    edit_end: Arc<AtomicBool>,
}

impl Flags {
    fn take(flag: &AtomicBool) -> bool {
        flag.swap(false, Ordering::AcqRel)
    }
}

pub struct App {
    opts: Options,
    log: AppLog,
    flags: Flags,
    parent: Option<ProcessWatch>,
    epoch: Instant,

    cfg: DeltaOverlay,
    output: OutputConfig,

    follower: LiveFollower,
    loader: Loader,

    window: OverlayWindow,
    canvas: Option<Canvas>,
    shown: Option<(DeltaFrame, i32, i32)>,
    /// When the window was last drawn.
    drawn_at: f64,
    monitors: Vec<Monitor>,
    next_monitors: f64,
    next_topmost: f64,
    timer: Option<(u32, ThreadTimer)>,
    preview_until: Option<Instant>,
    edit: bool,
    /// Edit mode or preview was asked for on the command line.
    one_shot: bool,
}

pub fn run(opts: Options) -> Result<()> {
    let waker = Waker::for_current_thread();
    let flags = Flags::default();
    for (name, flag) in [
        (tl_settings::OVERLAY_SETTINGS_EVENT, &flags.settings),
        (tl_settings::OVERLAY_QUIT_EVENT, &flags.quit),
        (tl_settings::OVERLAY_PREVIEW_EVENT, &flags.preview),
        (tl_settings::OVERLAY_EDIT_EVENT, &flags.edit),
        (tl_settings::OVERLAY_EDIT_END_EVENT, &flags.edit_end),
    ] {
        NamedEvent::watch(name, flag.clone(), waker.clone())
            .with_context(|| format!("cannot create event {name}"))?;
    }
    tl_win::overlay::use_per_monitor_dpi();
    let mut log = AppLog::open(AppLog::path_for("overlay"));
    log.line(&format!(
        "started {} (config {})",
        env!("CARGO_PKG_VERSION"),
        opts.config.display()
    ));
    let sources: Vec<Box<dyn LiveSource>> = tl_games::GAMES
        .iter()
        .filter_map(|g| (g.live)(opts.sim))
        .collect();
    let mut app = App {
        parent: opts.parent.and_then(|pid| ProcessWatch::open(pid).ok()),
        one_shot: opts.parent.is_none() && (opts.preview || opts.edit),
        preview_until: opts.preview.then(|| Instant::now() + PREVIEW),
        edit: false,
        opts,
        log,
        flags,
        epoch: Instant::now(),
        cfg: DeltaOverlay::default(),
        output: OutputConfig::default(),
        follower: LiveFollower::new(sources, f64::from(IDLE_MS) / 1000.0),
        loader: {
            let waker = waker.clone();
            Loader::start(move || waker.wake())?
        },
        window: OverlayWindow::new("Telemetry overlay")?,
        canvas: None,
        shown: None,
        drawn_at: f64::MIN,
        monitors: Vec::new(),
        next_monitors: 0.0,
        next_topmost: 0.0,
        timer: None,
    };
    app.reload_settings();
    if app.opts.edit {
        app.set_edit(true);
    }
    if app.tick().is_continue() {
        run_message_loop(&waker, |_event: LoopEvent| app.tick());
    }
    app.log.line("exiting");
    Ok(())
}

impl App {
    fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// Handle everything that may have happened, then wait for the next tick.
    fn tick(&mut self) -> ControlFlow<()> {
        if Flags::take(&self.flags.quit) || self.parent.as_ref().is_some_and(|p| p.has_exited()) {
            return ControlFlow::Break(());
        }
        if Flags::take(&self.flags.settings) {
            self.reload_settings();
        }
        if Flags::take(&self.flags.preview) {
            self.preview_until = Some(Instant::now() + PREVIEW);
        }
        if Flags::take(&self.flags.edit) {
            self.set_edit(true);
        }
        if Flags::take(&self.flags.edit_end) {
            self.set_edit(false);
        }
        for e in self.window.take_events() {
            self.on_window_event(e);
        }
        if let Some(loaded) = self.loader.try_recv() {
            self.log.line(&loaded.note);
            self.follower.tracker_mut().set_saved(loaded.saved);
        }
        self.poll_game();

        if self.preview_until.is_some_and(|t| Instant::now() >= t) {
            self.preview_until = None;
        }
        if self.one_shot && !self.edit && self.preview_until.is_none() {
            return ControlFlow::Break(());
        }
        self.render();
        self.schedule();
        ControlFlow::Continue(())
    }

    fn reload_settings(&mut self) {
        match Config::load(&self.opts.config) {
            Ok(c) => {
                self.cfg = c.overlays.delta.clamped();
                self.output = c.output_config();
            }
            Err(e) => self.log.line(&format!("cannot read the settings: {e:#}")),
        }
        // A changed file is read again: it may be a new recording.
        self.loader.reload();
        self.request_reference();
        self.shown = None;
    }

    /// Ask for the saved reference the settings and the session call for.
    fn request_reference(&mut self) {
        let req = match self.cfg.reference {
            ReferenceMode::Session => Request::None,
            ReferenceMode::File => match &self.cfg.reference_file {
                Some(p) => Request::File(p.clone()),
                None => Request::None,
            },
            ReferenceMode::Folder => {
                match (self.follower.game(), self.follower.tracker().stage()) {
                    (Some(game), Some(stage)) => Request::Folder {
                        dir: self.output.recordings_dir(game),
                        stage: stage.to_string(),
                    },
                    // Until the stage is known.
                    _ => return,
                }
            }
        };
        self.loader.request(req);
    }

    fn poll_game(&mut self) {
        let now = self.now();
        let log = &mut self.log;
        let mut session_changed = false;
        self.follower.poll(now, |e| match e {
            FollowEvent::Attached { game } => log.line(&format!("{game} running")),
            FollowEvent::Exited { game } => log.line(&format!("{game} exited")),
            FollowEvent::Session { stage } => {
                log.line(&format!(
                    "session: {}",
                    stage.as_deref().unwrap_or("unknown stage")
                ));
                session_changed = true;
            }
            FollowEvent::Completed {
                time,
                reference,
                new_best,
            } => log.line(&format!(
                "run completed in {time:.3} s (reference {}){}",
                reference.map_or("none".into(), |t| format!("{t:.3} s")),
                if new_best { ", new best" } else { "" }
            )),
        });
        if session_changed {
            self.request_reference();
        }
    }

    fn set_edit(&mut self, on: bool) {
        self.edit = on;
        self.window.set_interactive(on);
        self.shown = None;
        self.log
            .line(if on { "edit mode on" } else { "edit mode off" });
    }

    fn on_window_event(&mut self, e: WindowEvent) {
        match e {
            WindowEvent::Moved { x, y } => {
                let Some((frame, ..)) = &self.shown else {
                    return;
                };
                let size = (frame.width, frame.height);
                let all = monitors();
                self.monitors.clone_from(&all);
                let centre = (x + size.0 / 2, y + size.1 / 2);
                let index = all
                    .iter()
                    .position(|m| m.rect.contains(centre.0, centre.1))
                    .unwrap_or(0);
                let Some(m) = all.get(index) else { return };
                let (fx, fy) = fractions(area(m), size, (x, y));
                self.cfg.placement.monitor = index;
                self.cfg.placement.x = fx;
                self.cfg.placement.y = fy;
                self.save_placement();
            }
            WindowEvent::Scale(step) => {
                self.cfg.placement.scale = (self.cfg.placement.scale + step as f32 * SCALE_STEP)
                    .clamp(
                        *tl_settings::overlay_config::SCALE_RANGE.start(),
                        *tl_settings::overlay_config::SCALE_RANGE.end(),
                    );
                self.save_placement();
            }
            WindowEvent::Done => self.set_edit(false),
        }
        self.shown = None;
    }

    fn save_placement(&mut self) {
        match tl_settings::overlay_config::save_delta_placement(
            &self.opts.config,
            self.cfg.placement,
        ) {
            Ok(()) => {
                // The logger reloads too, and starts the overlay if this one
                // was only started for placing it.
                let _ = tl_settings::notify_settings_changed();
                // Our own reload would only read back what we just wrote.
                self.flags.settings.store(false, Ordering::Release);
            }
            Err(e) => self.log.line(&format!("cannot save the position: {e:#}")),
        }
    }

    /// What to show now, if anything.
    fn view(&self) -> Option<DeltaView> {
        if self.edit || self.preview_until.is_some() {
            return Some(sample_view());
        }
        (self.cfg.enabled && self.follower.is_active() && self.follower.driving())
            .then(|| *self.follower.tracker().view())
    }

    fn render(&mut self) {
        let Some(view) = self.view() else {
            self.window.hide();
            self.shown = None;
            return;
        };
        let now = self.now();
        if now >= self.next_monitors {
            self.next_monitors = now + MONITORS_EVERY_S;
            self.monitors = monitors();
        }
        let monitor = self
            .monitors
            .get(self.cfg.placement.monitor)
            .or_else(|| self.monitors.first())
            .copied()
            .unwrap_or(FALLBACK_MONITOR);
        let unit = self.cfg.unit_px(monitor.dpi);
        let frame = delta::frame(&view, &self.cfg, unit, self.edit);
        let (x, y) = place(
            area(&monitor),
            (frame.width, frame.height),
            self.cfg.placement.x,
            self.cfg.placement.y,
        );
        let same_place = |f: &DeltaFrame, sx: i32, sy: i32| {
            (sx, sy) == (x, y) && f.width == frame.width && f.height == frame.height
        };
        let unchanged = match &self.shown {
            Some((f, sx, sy)) if *f == frame && (*sx, *sy) == (x, y) => true,
            // Only the values moved on: not more often than REDRAW_EVERY_S.
            Some((f, sx, sy)) if same_place(f, *sx, *sy) && f.edit == frame.edit => {
                now - self.drawn_at < REDRAW_EVERY_S
            }
            _ => false,
        };
        if unchanged {
            self.keep_on_top();
            return;
        }
        let fits = self
            .canvas
            .as_ref()
            .is_some_and(|c| (c.width(), c.height()) == (frame.width, frame.height));
        if !fits {
            match Canvas::new(frame.width, frame.height) {
                Ok(c) => self.canvas = Some(c),
                Err(e) => {
                    self.log.line(&format!("cannot draw: {e}"));
                    return;
                }
            }
        }
        let Some(canvas) = self.canvas.as_mut() else {
            return;
        };
        widgets::paint_list(&delta::display_list(&frame), canvas);
        canvas.finish(
            self.cfg.opacity.max(if self.edit { 0.9 } else { 0.0 }),
            delta::corner_px(&frame),
        );
        self.window.present(canvas, x, y);
        self.shown = Some((frame, x, y));
        self.drawn_at = now;
        self.keep_on_top();
    }

    fn keep_on_top(&mut self) {
        let now = self.now();
        if now >= self.next_topmost {
            self.next_topmost = now + TOPMOST_EVERY_S;
            self.window.reassert_topmost();
        }
    }

    /// Set the timer for the next tick.
    fn schedule(&mut self) {
        let ms = tick_ms(
            self.edit || self.preview_until.is_some(),
            self.follower.driving(),
            self.cfg.enabled,
            self.follower.is_active(),
        );
        if self.timer.as_ref().is_some_and(|(p, _)| *p == ms) {
            return;
        }
        self.timer = None;
        match ThreadTimer::start(ms) {
            Ok(t) => self.timer = Some((ms, t)),
            Err(e) => self.log.line(&format!("cannot start a timer: {e}")),
        }
    }
}

/// Tick interval of the message loop: edit mode and preview, then driving,
/// then menus and pauses while a game runs, else idle.
fn tick_ms(edit_or_preview: bool, driving: bool, enabled: bool, active: bool) -> u32 {
    if edit_or_preview {
        EDIT_MS
    } else if driving && enabled {
        DRIVING_MS
    } else if active {
        MENU_MS
    } else {
        IDLE_MS
    }
}

fn area(m: &Monitor) -> tl_settings::overlay_config::Area {
    (m.rect.left, m.rect.top, m.rect.width(), m.rect.height())
}

/// Values shown while placing the overlay or testing it.
fn sample_view() -> DeltaView {
    DeltaView {
        delta: Some(-0.42),
        predicted: Some(199.99),
        reference: Some((200.41, RefSource::Session)),
        final_delta: None,
        new_best: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_interval_follows_the_state() {
        // Edit mode or preview wins over everything.
        assert_eq!(tick_ms(true, true, true, true), EDIT_MS);
        // Driving with the overlay enabled: the fast tick.
        assert_eq!(tick_ms(false, true, true, true), DRIVING_MS);
        // Driving but disabled: menu rate while a game runs.
        assert_eq!(tick_ms(false, true, false, true), MENU_MS);
        // No game: idle.
        assert_eq!(tick_ms(false, false, true, false), IDLE_MS);
    }
}
