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
use tl_live::{DeltaTracker, DeltaView, LiveSource, RefSource};
use tl_logger::Config;
use tl_logger::applog::AppLog;
use tl_logger::overlay_config::{DeltaOverlay, ReferenceMode, fractions, place};
use tl_win::ProcessWatch;
use tl_win::overlay::{Canvas, Monitor, OverlayWindow, WindowEvent, monitors};
use tl_win::ui::{LoopEvent, NamedEvent, ThreadTimer, Waker, run_message_loop};

use crate::reference::{Loader, Request};
use crate::widgets::delta::{self, DeltaFrame};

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
/// How often the game is checked to be still running.
const ALIVE_EVERY_S: f64 = 1.0;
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

    sources: Vec<Box<dyn LiveSource>>,
    active: Option<usize>,
    next_attach: f64,
    next_alive: f64,
    session: Option<u64>,
    driving: bool,
    tracker: DeltaTracker,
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
        (tl_logger::OVERLAY_SETTINGS_EVENT, &flags.settings),
        (tl_logger::OVERLAY_QUIT_EVENT, &flags.quit),
        (tl_logger::OVERLAY_PREVIEW_EVENT, &flags.preview),
        (tl_logger::OVERLAY_EDIT_EVENT, &flags.edit),
        (tl_logger::OVERLAY_EDIT_END_EVENT, &flags.edit_end),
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
        sources,
        active: None,
        next_attach: 0.0,
        next_alive: 0.0,
        session: None,
        driving: false,
        tracker: DeltaTracker::new(),
        loader: Loader::start(waker.clone())?,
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
            self.tracker.set_saved(loaded.saved);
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
                let game = self.active.map(|i| self.sources[i].game_id());
                match (game, self.tracker.stage()) {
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
        let Some(i) = self.active else {
            self.driving = false;
            if now < self.next_attach {
                return;
            }
            self.next_attach = now + f64::from(IDLE_MS) / 1000.0;
            for (i, s) in self.sources.iter_mut().enumerate() {
                if let Ok(true) = s.attach() {
                    self.log.line(&format!("{} running", s.game_id()));
                    self.active = Some(i);
                    self.next_alive = now + ALIVE_EVERY_S;
                    break;
                }
            }
            return;
        };
        let source = &mut self.sources[i];
        if now >= self.next_alive {
            self.next_alive = now + ALIVE_EVERY_S;
            if !source.alive() {
                self.log.line(&format!("{} exited", source.game_id()));
                source.detach();
                self.active = None;
                self.driving = false;
                return;
            }
        }
        let state = source.poll(now);
        if state.driving && !self.driving {
            // The overlay appears again (after a menu, pause or restart):
            // show nothing of the previous run.
            self.tracker.clear_view();
        }
        self.driving = state.driving;
        if let Some(key) = state.session_key
            && self.session != Some(key)
        {
            self.session = Some(key);
            let game = source.game_id();
            let stage = source
                .track()
                .and_then(|t| tl_analysis::stage_key_of(game, &t));
            self.log.line(&format!(
                "session: {}",
                stage.as_deref().unwrap_or("unknown stage")
            ));
            self.tracker.session(key, stage);
            self.request_reference();
        }
        if let Some(c) = state.completed {
            let before = self.tracker.reference().map(|(r, _)| r.total());
            let v = *self.tracker.complete(&c);
            self.log.line(&format!(
                "run completed in {:.3} s (reference {}){}",
                c.time,
                before.map_or("none".into(), |t| format!("{t:.3} s")),
                if v.new_best { ", new best" } else { "" }
            ));
        }
        if let Some(p) = state.run {
            self.tracker.update(&p);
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
                self.cfg.monitor = index;
                self.cfg.x = fx;
                self.cfg.y = fy;
                self.save_placement();
            }
            WindowEvent::Scale(step) => {
                self.cfg.scale = (self.cfg.scale + step as f32 * SCALE_STEP).clamp(
                    *tl_logger::overlay_config::SCALE_RANGE.start(),
                    *tl_logger::overlay_config::SCALE_RANGE.end(),
                );
                self.save_placement();
            }
            WindowEvent::Done => self.set_edit(false),
        }
        self.shown = None;
    }

    fn save_placement(&mut self) {
        let c = &self.cfg;
        match tl_logger::overlay_config::save_delta_placement(
            &self.opts.config,
            c.monitor,
            c.x,
            c.y,
            c.scale,
        ) {
            Ok(()) => {
                // The logger reloads too, and starts the overlay if this one
                // was only started for placing it.
                let _ = tl_logger::notify_settings_changed();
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
        (self.cfg.enabled && self.active.is_some() && self.driving).then(|| *self.tracker.view())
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
            .get(self.cfg.monitor)
            .or_else(|| self.monitors.first())
            .copied()
            .unwrap_or(FALLBACK_MONITOR);
        let unit = self.cfg.scale * monitor.dpi as f32 / 96.0;
        let frame = delta::frame(&view, &self.cfg, unit, self.edit);
        let (x, y) = place(
            area(&monitor),
            (frame.width, frame.height),
            self.cfg.x,
            self.cfg.y,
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
        delta::paint(
            &frame,
            canvas,
            self.cfg.opacity.max(if self.edit { 0.9 } else { 0.0 }),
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
        let ms = if self.edit || self.preview_until.is_some() {
            EDIT_MS
        } else if self.driving && self.cfg.enabled {
            DRIVING_MS
        } else if self.active.is_some() {
            MENU_MS
        } else {
            IDLE_MS
        };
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

fn area(m: &Monitor) -> tl_logger::overlay_config::Area {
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
