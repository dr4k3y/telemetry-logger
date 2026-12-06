//! The overlay's message loop: polls the running game, keeps the delta,
//! reads the values custom widgets need and shows every widget in its own
//! click-through window ([`Slot`]).
//!
//! The thread sleeps in `GetMessageW` between ticks of a thread timer: every
//! 2 s while no game runs, every 250 ms in menus and pauses, and while
//! driving at the rate of the fastest shown widget (the delta: 50 ms, a
//! custom widget: its redraw rate, at most 30 Hz). A full tick runs only on
//! the timer or a wake; other window messages only collect what the windows
//! report. A window is redrawn only when what it shows changes, and new
//! values at most at its redraw rate (the delta: 10 times per second).

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tl_analysis::{Channel, CommonChannel};
use tl_capture::OutputConfig;
use tl_live::{
    DeltaView, FollowEvent, LiveFollower, LiveSource, LiveValues, RefSource, TimingSnapshot,
};
use tl_settings::Config;
use tl_settings::applog::AppLog;
use tl_settings::overlay_config::{
    CustomWidgetConfig, DeltaOverlay, Placement, ReferenceMode, SteeringLock, WidgetId, fractions,
    place, save_widget_placement, steering_lock_in, unit_px,
};
use tl_widgets::delta as delta_widget;
use tl_widgets::{CompiledWidget, SampleValues, Values, Widget, build_into};
use tl_win::ProcessWatch;
use tl_win::overlay::{Monitor, WindowEvent, monitors};
use tl_win::ui::{LoopEvent, NamedEvent, ThreadTimer, Waker, run_message_loop};

use crate::reference::{Loader, Request};
use crate::slots::{Slot, reconcile};
use crate::widgets::delta;

const IDLE_MS: u32 = 2000;
const MENU_MS: u32 = 250;
/// Tick while driving with the delta shown.
const DRIVING_MS: u32 = 50;
const EDIT_MS: u32 = 100;
/// Fastest tick for custom widgets while driving.
const MAX_WIDGET_HZ: u8 = 30;
/// How long the sample values are shown after "test overlay".
const PREVIEW: Duration = Duration::from_secs(10);
/// How often the windows are put on top again while shown.
const TOPMOST_EVERY_S: f64 = 2.0;
/// Scale step of Ctrl + mouse wheel in edit mode.
const SCALE_STEP: f32 = 0.1;
/// The delta's values are redrawn at most this often (10 Hz); a change of
/// size or position (appearing, edit mode) is drawn at once.
const DELTA_REDRAW_EVERY_S: f64 = 0.1;
/// Shift lights blink: the phase flips this often (4 times per second).
const PHASE_S: f64 = 0.25;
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

/// An enabled custom widget with its checked formulas.
struct Custom {
    cfg: CustomWidgetConfig,
    compiled: CompiledWidget,
    /// Values for edit mode and the preview.
    sample: SampleValues,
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

    fn widget(&self) -> &Widget {
        &self.cfg.widget
    }
}

pub struct App {
    opts: Options,
    log: AppLog,
    flags: Flags,
    parent: Option<ProcessWatch>,
    epoch: Instant,

    delta: DeltaOverlay,
    /// Enabled custom widgets, in settings order.
    custom: Vec<Custom>,
    output: OutputConfig,
    /// The per-car steering lock table of the settings.
    steering_locks: Vec<SteeringLock>,
    /// Car of the current session, as the game reports it; `None` when
    /// unknown or no game is followed.
    car: Option<String>,

    follower: LiveFollower,
    loader: Loader,
    /// Values of the custom widgets of the running game.
    values: LiveValues,
    /// The game `values` was set up for; `None`: set up again.
    needs_for: Option<&'static str>,
    /// `live_channels` per game, read once.
    channels: Vec<(&'static str, Vec<Channel>)>,

    /// One window per widget: the delta first, then the custom widgets.
    slots: Vec<Slot>,
    monitors: Vec<Monitor>,
    next_monitors: f64,
    next_topmost: f64,
    timer: Option<(u32, ThreadTimer)>,
    /// Last error logged for drawing and for the timer, so a repeat is not logged every tick.
    last_draw_error: Option<String>,
    last_timer_error: Option<String>,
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
        delta: DeltaOverlay::default(),
        custom: Vec::new(),
        output: OutputConfig::default(),
        steering_locks: Vec::new(),
        car: None,
        follower: LiveFollower::new(sources, f64::from(IDLE_MS) / 1000.0),
        loader: {
            let waker = waker.clone();
            Loader::start(move || waker.wake())?
        },
        values: LiveValues::new(),
        needs_for: None,
        channels: Vec::new(),
        // The delta's window always exists.
        slots: vec![Slot::new(WidgetId::Delta, DELTA_REDRAW_EVERY_S)?],
        monitors: Vec::new(),
        next_monitors: 0.0,
        next_topmost: 0.0,
        timer: None,
        last_draw_error: None,
        last_timer_error: None,
    };
    app.reload_settings();
    if app.opts.edit {
        app.set_edit(true);
    }
    if app.tick().is_continue() {
        run_message_loop(&waker, |event: LoopEvent| match event {
            LoopEvent::Timer | LoopEvent::Wake => app.tick(),
            // A window message (mouse, paint, ...): only handle what the
            // windows reported. A drag, a scale step or the end of edit mode
            // is drawn at once by the tick this wake brings.
            LoopEvent::Dispatched => {
                if app.handle_window_events() {
                    waker.wake();
                }
                ControlFlow::Continue(())
            }
        });
    }
    app.log.line("exiting");
    Ok(())
}

impl App {
    fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// Edit mode or preview: widgets show sample values.
    fn sample_mode(&self) -> bool {
        self.edit || self.preview_until.is_some()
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
        self.handle_window_events();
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

    /// Handle the events the windows reported (drag, scale, done), which
    /// invalidates their slots. Returns whether there were any.
    fn handle_window_events(&mut self) -> bool {
        // Each window keeps its own events.
        let mut events = Vec::new();
        for s in &self.slots {
            events.extend(s.window.take_events().into_iter().map(|e| (s.id, e)));
        }
        let any = !events.is_empty();
        for (id, e) in events {
            self.on_window_event(id, e);
        }
        any
    }

    fn reload_settings(&mut self) {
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

    /// Hands the lock of the current car from the settings table to
    /// `values`, as the fallback for games that do not publish it. Removes
    /// it when no game is followed or the car is not in the table.
    fn refresh_steering_lock(&mut self) {
        let lock = match (self.follower.game(), &self.car) {
            (Some(game), Some(car)) => steering_lock_in(&self.steering_locks, game, car),
            _ => None,
        };
        self.values.set_fallback(CommonChannel::SteeringLock, lock);
    }

    /// Ask for the saved reference the settings and the session call for.
    fn request_reference(&mut self) {
        let req = match self.delta.reference {
            ReferenceMode::Session => Request::None,
            ReferenceMode::File => match &self.delta.reference_file {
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
        let mut exited = false;
        self.follower.poll(now, |e| match e {
            FollowEvent::Attached { game } => log.line(&format!("{game} running")),
            FollowEvent::Exited { game } => {
                log.line(&format!("{game} exited"));
                exited = true;
            }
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
        if exited {
            self.car = None;
        }
        if session_changed {
            self.car = self.follower.source_mut().and_then(|s| s.car());
            self.log.line(&format!(
                "car: {}",
                self.car.as_deref().unwrap_or("unknown")
            ));
            self.request_reference();
        }
        if exited || session_changed {
            self.refresh_steering_lock();
        }
    }

    fn set_edit(&mut self, on: bool) {
        self.edit = on;
        for s in &mut self.slots {
            s.window.set_interactive(on);
            s.invalidate();
        }
        self.log
            .line(if on { "edit mode on" } else { "edit mode off" });
    }

    /// Placement of the widget with this id, if it is shown.
    fn placement_mut(&mut self, id: WidgetId) -> Option<&mut Placement> {
        match id {
            WidgetId::Delta => Some(&mut self.delta.placement),
            WidgetId::Custom(n) => self
                .custom
                .iter_mut()
                .find(|c| c.widget().id == n)
                .map(|c| &mut c.cfg.placement),
        }
    }

    fn on_window_event(&mut self, id: WidgetId, e: WindowEvent) {
        match e {
            WindowEvent::Moved { x, y } => {
                let Some(size) = self
                    .slots
                    .iter()
                    .find(|s| s.id == id)
                    .and_then(Slot::shown_size)
                else {
                    return;
                };
                let all = monitors();
                self.monitors.clone_from(&all);
                let centre = (x + size.0 / 2, y + size.1 / 2);
                let index = all
                    .iter()
                    .position(|m| m.rect.contains(centre.0, centre.1))
                    .unwrap_or(0);
                let Some(m) = all.get(index) else { return };
                let (fx, fy) = fractions(area(m), size, (x, y));
                let Some(p) = self.placement_mut(id) else {
                    return;
                };
                p.monitor = index;
                p.x = fx;
                p.y = fy;
                self.save_placement(id);
            }
            WindowEvent::Scale(step) => {
                let Some(p) = self.placement_mut(id) else {
                    return;
                };
                p.scale = (p.scale + step as f32 * SCALE_STEP).clamp(
                    *tl_settings::overlay_config::SCALE_RANGE.start(),
                    *tl_settings::overlay_config::SCALE_RANGE.end(),
                );
                self.save_placement(id);
            }
            WindowEvent::Done => self.set_edit(false),
        }
        if let Some(s) = self.slots.iter_mut().find(|s| s.id == id) {
            s.invalidate();
        }
    }

    fn save_placement(&mut self, id: WidgetId) {
        let Some(placement) = self.placement_mut(id).map(|p| *p) else {
            return;
        };
        match save_widget_placement(&self.opts.config, id, placement) {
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

    /// What the delta shows now, if anything.
    fn delta_view(&self) -> Option<DeltaView> {
        if !self.delta.enabled {
            return None;
        }
        if self.sample_mode() {
            return Some(sample_view());
        }
        (self.follower.is_active() && self.follower.driving())
            .then(|| *self.follower.tracker().view())
    }

    /// The fastest redraw rate of the custom widgets shown for `game`.
    fn custom_hz(&self, game: Option<&str>) -> Option<u8> {
        let game = game?;
        self.custom
            .iter()
            .filter(|c| c.widget().shows_for(game))
            .map(|c| c.widget().redraw_hz)
            .max()
    }

    /// Set up `values` for the custom widgets of `game`, unless already done.
    fn ensure_needs(&mut self, game: &'static str) {
        if self.needs_for == Some(game) {
            return;
        }
        self.needs_for = Some(game);
        let shown: Vec<(&Widget, &CompiledWidget)> = self
            .custom
            .iter()
            .filter(|c| c.widget().shows_for(game))
            .map(|c| (c.widget(), &c.compiled))
            .collect();
        let Some(g) = tl_games::get(game).filter(|_| !shown.is_empty()) else {
            self.values.clear();
            return;
        };
        let i = match self.channels.iter().position(|(id, _)| *id == game) {
            Some(i) => i,
            None => {
                self.channels.push((game, g.decoder.live_channels()));
                self.channels.len() - 1
            }
        };
        let ms = driving_ms(
            self.delta.enabled,
            shown.iter().map(|(w, _)| w.redraw_hz).max(),
        )
        .unwrap_or(DRIVING_MS);
        self.values.set_needs(
            game,
            &self.channels[i].1,
            &|c| g.decoder.common_channel(c),
            &shown,
            1000.0 / ms as f32,
        );
        let pages: Vec<&str> = self.values.needed_pages().collect();
        self.log.line(&format!(
            "{} widget(s) for {game}, reading page(s): {}",
            shown.len(),
            if pages.is_empty() {
                "none".to_string()
            } else {
                pages.join(", ")
            }
        ));
    }

    fn render(&mut self) {
        let now = self.now();
        if now >= self.next_monitors {
            self.next_monitors = now + MONITORS_EVERY_S;
            self.monitors = monitors();
        }
        let sample = self.sample_mode();
        let game = self.follower.game();
        let driving = self.follower.is_active() && self.follower.driving();

        // Custom widgets: sample values, or the game's (read only while one
        // is shown).
        if sample {
            for c in &mut self.custom {
                c.sample.set_time(now);
            }
        }
        match game {
            Some(g) => self.ensure_needs(g),
            None => {
                if self.needs_for.take().is_some() {
                    self.values.clear();
                }
            }
        }
        let live = !sample && driving && self.custom_hz(game).is_some();
        if live {
            let view = self.follower.tracker().view();
            self.values.set_timing(TimingSnapshot {
                delta: view.delta.map(|v| v as f32),
                predicted: view.predicted.map(|v| v as f32),
                run_time: self.follower.run_time().map(|v| v as f32),
                reference: view.reference.map(|(t, _)| t as f32),
            });
        }
        if live && let Some(src) = self.follower.source_mut() {
            self.values.update(src);
        }

        let phase = (now / PHASE_S).floor() as i64 % 2 == 0;
        let delta_view = self.delta_view();
        let edit_opacity = if self.edit { 0.9 } else { 0.0 };
        // Cleared only when no slot failed, so one failing slot is not logged every tick.
        let mut draw_failed = false;
        for slot in &mut self.slots {
            // Build `slot.next`; then where and how to show it.
            let (placement, opacity, radius) = match slot.id {
                WidgetId::Delta => {
                    let Some(view) = &delta_view else {
                        slot.hide();
                        continue;
                    };
                    let m = monitor_at(&self.monitors, self.delta.placement.monitor);
                    let unit = self.delta.unit_px(m.dpi);
                    // New values too soon after the last drawing, at the same
                    // size and place, would not be drawn: do not build them.
                    let look = self.delta.look();
                    let size = delta_widget::size_px(&look, unit);
                    let p = self.delta.placement;
                    if slot.too_soon(size, place(area(&m), size, p.x, p.y), now) {
                        continue;
                    }
                    let frame = delta_widget::frame(&delta::values(view), &look, unit, self.edit);
                    delta_widget::display_list_into(&frame, &mut slot.next);
                    (
                        self.delta.placement,
                        self.delta.opacity.max(edit_opacity),
                        delta_widget::corner_px(&frame),
                    )
                }
                WidgetId::Custom(n) => {
                    let Some(c) = self.custom.iter().find(|c| c.widget().id == n) else {
                        slot.hide();
                        continue;
                    };
                    let shown =
                        sample || (driving && game.is_some_and(|g| c.widget().shows_for(g)));
                    if !shown {
                        slot.hide();
                        continue;
                    }
                    let m = monitor_at(&self.monitors, c.cfg.placement.monitor);
                    let unit = unit_px(c.cfg.placement.scale, m.dpi);
                    let live_values = self.values.for_widget(n);
                    let v: &dyn Values = if sample { &c.sample } else { &live_values };
                    build_into(c.widget(), v, unit, self.edit, phase, &mut slot.next);
                    (
                        c.cfg.placement,
                        c.cfg.opacity.max(edit_opacity),
                        (c.widget().radius * unit).round() as i32,
                    )
                }
            };
            let m = monitor_at(&self.monitors, placement.monitor);
            let pos = place(
                area(&m),
                (slot.next.width, slot.next.height),
                placement.x,
                placement.y,
            );
            match slot.present(pos, now, opacity, radius) {
                Ok(_) => {}
                Err(e) => {
                    draw_failed = true;
                    let text = format!("cannot draw: {e}");
                    if self.last_draw_error.as_deref() != Some(&text) {
                        self.log.line(&text);
                        self.last_draw_error = Some(text);
                    }
                }
            }
        }
        if !draw_failed {
            self.last_draw_error = None;
        }

        if now >= self.next_topmost {
            self.next_topmost = now + TOPMOST_EVERY_S;
            for s in &self.slots {
                s.window.reassert_topmost();
            }
        }
    }

    /// Set the timer for the next tick.
    fn schedule(&mut self) {
        let ms = tick_ms(
            self.sample_mode(),
            self.follower.driving(),
            self.delta.enabled,
            self.custom_hz(self.follower.game()),
            self.follower.is_active(),
        );
        if self.timer.as_ref().is_some_and(|(p, _)| *p == ms) {
            return;
        }
        self.timer = None;
        match ThreadTimer::start(ms) {
            Ok(t) => {
                self.timer = Some((ms, t));
                self.last_timer_error = None;
            }
            Err(e) => {
                let text = format!("cannot start a timer: {e}");
                if self.last_timer_error.as_deref() != Some(&text) {
                    self.log.line(&text);
                    self.last_timer_error = Some(text);
                }
            }
        }
    }
}

/// Tick interval while driving: the delta needs [`DRIVING_MS`], custom
/// widgets their fastest redraw rate `custom_hz` (at most
/// [`MAX_WIDGET_HZ`]); the faster of the two. `None` when nothing is shown.
fn driving_ms(delta_enabled: bool, custom_hz: Option<u8>) -> Option<u32> {
    let delta = delta_enabled.then_some(DRIVING_MS);
    let custom = custom_hz.map(|hz| 1000 / u32::from(hz.clamp(1, MAX_WIDGET_HZ)));
    match (delta, custom) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Tick interval of the message loop: edit mode and preview, then driving
/// with a widget shown (see [`driving_ms`]), then menus and pauses while a
/// game runs, else idle. `custom_hz` is the fastest redraw rate of the
/// enabled custom widgets shown for the running game.
fn tick_ms(
    edit_or_preview: bool,
    driving: bool,
    delta_enabled: bool,
    custom_hz: Option<u8>,
    active: bool,
) -> u32 {
    if edit_or_preview {
        return EDIT_MS;
    }
    match driving_ms(delta_enabled, custom_hz) {
        Some(ms) if driving => ms,
        _ if active => MENU_MS,
        _ => IDLE_MS,
    }
}

/// The monitor with this index, else the first, else a fallback.
fn monitor_at(all: &[Monitor], index: usize) -> Monitor {
    let wanted = Placement {
        monitor: index,
        ..Placement::default()
    };
    all.get(wanted.monitor_index(all.len()))
        .copied()
        .unwrap_or(FALLBACK_MONITOR)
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
        assert_eq!(tick_ms(true, true, true, Some(30), true), EDIT_MS);
        assert_eq!(tick_ms(true, false, false, None, false), EDIT_MS);
        // Driving with the delta only: the delta's tick.
        assert_eq!(tick_ms(false, true, true, None, true), DRIVING_MS);
        // Custom widgets only: their fastest rate.
        assert_eq!(tick_ms(false, true, false, Some(10), true), 100);
        assert_eq!(tick_ms(false, true, false, Some(30), true), 33);
        // At most 30 Hz.
        assert_eq!(tick_ms(false, true, false, Some(60), true), 33);
        // Both: the faster one.
        assert_eq!(tick_ms(false, true, true, Some(10), true), DRIVING_MS);
        assert_eq!(tick_ms(false, true, true, Some(25), true), 40);
        // Driving but nothing shown: menu rate while a game runs.
        assert_eq!(tick_ms(false, true, false, None, true), MENU_MS);
        // Menus and pauses.
        assert_eq!(tick_ms(false, false, true, Some(30), true), MENU_MS);
        // No game: idle.
        assert_eq!(tick_ms(false, false, true, Some(30), false), IDLE_MS);
    }

    #[test]
    fn monitor_falls_back() {
        let m = |left| Monitor {
            rect: tl_win::overlay::Rect {
                left,
                top: 0,
                right: left + 100,
                bottom: 100,
            },
            dpi: 96,
            primary: left == 0,
        };
        let all = [m(0), m(100)];
        assert_eq!(monitor_at(&all, 1), all[1]);
        assert_eq!(monitor_at(&all, 7), all[0]);
        assert_eq!(monitor_at(&[], 0), FALLBACK_MONITOR);
    }
}
