//! Tray icon, menu and the UI event loop.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use clap::Parser;
use tl_capture::status::Notify;
use tl_capture::{CaptureState, Phase, StatusSnapshot};
use tl_games::Game;
use tl_logger::applog::AppLog;
use tl_logger::captures::{Captures, most_relevant};
use tl_logger::overlay_process::{OverlayProcess, RestartPolicy, format_exit_code};
use tl_logger::{
    Config, INSTANCE_MUTEX, QUIT_EVENT, SETTINGS_CHANGED_EVENT, VIEWER_EXE, report, sibling_exe,
};
use tl_win::ui::{
    LoopEvent, MessageKind, NamedEvent, SingleInstance, ThreadTimer, Waker, message_box,
    run_message_loop,
};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::icons::{Icons, Look};

const TITLE: &str = "Telemetry logger";
/// Tooltip refresh while recording.
const REFRESH_MS: u32 = 2000;
/// Windows truncates tray tooltips to 127 characters.
const TOOLTIP_MAX: usize = 127;

#[derive(Parser)]
#[command(version, about = "Low-overhead sim racing telemetry logger (tray)")]
pub struct Args {
    /// Config file (default: %APPDATA%\telemetry_logger\config.toml).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Record from the `tl-dev sim` simulator instead of the game.
    #[arg(long)]
    sim: bool,
    /// Ask a running logger to finish its recording and exit, wait until it
    /// has (used by the installer), then exit.
    #[arg(long)]
    quit: bool,
}

/// Longest wait for a running logger to exit after `--quit`.
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// The menu is deliberately short: all settings are edited in the viewer
/// (double click the icon), which notifies the logger when they change.
struct Items {
    status: MenuItem,
    auto_record: CheckMenuItem,
    open_viewer: MenuItem,
    open_log: MenuItem,
    exit: MenuItem,
}

struct App {
    config: Config,
    config_path: PathBuf,
    sim: bool,
    waker: Waker,
    /// One pipeline per enabled game.
    captures: Option<Captures>,
    tray: TrayIcon,
    items: Items,
    icons: Icons,
    log: AppLog,
    /// Last status of every game (for logging changes).
    last: Vec<(&'static Game, StatusSnapshot)>,
    /// Status shown in the tray: the most relevant game.
    shown: StatusSnapshot,
    refresh: Option<ThreadTimer>,
    /// Capture settings changed while recording; restart when it ends.
    restart_pending: bool,
    /// Set by the settings watcher thread when the viewer saved new settings.
    settings_changed: Arc<AtomicBool>,
    /// Set when `tl-logger --quit` (the installer) asked to exit.
    quit: Arc<AtomicBool>,
    /// The overlay program, while an overlay is switched on.
    overlay: Option<OverlayProcess>,
    /// Set by the overlay's watch thread when it has exited.
    overlay_exited: Arc<AtomicBool>,
    overlay_policy: RestartPolicy,
    /// When to start the overlay again, and the timer that wakes us then.
    overlay_retry: Option<(Instant, ThreadTimer)>,
}

/// `--quit`: signal the running logger and wait until it released its
/// single-instance mutex (its recording is closed by then).
fn quit_running() -> Result<()> {
    if !NamedEvent::signal(QUIT_EVENT)? {
        return Ok(()); // not running
    }
    let deadline = std::time::Instant::now() + QUIT_WAIT;
    while std::time::Instant::now() < deadline {
        if SingleInstance::acquire(INSTANCE_MUTEX)?.is_some() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    anyhow::bail!(
        "the running logger did not exit within {} s",
        QUIT_WAIT.as_secs()
    )
}

/// Sets `flag` and wakes the message loop every time the event is signalled.
fn watch_event(name: &str, flag: Arc<AtomicBool>, waker: Waker) -> Result<()> {
    NamedEvent::watch(name, flag, waker).with_context(|| format!("cannot create event {name}"))
}

pub fn run(args: Args) -> Result<()> {
    if args.quit {
        // Run by the installer: never show a message box (it would block it).
        if let Err(e) = quit_running() {
            AppLog::open(AppLog::default_path()).line(&format!("--quit: {e:#}"));
            std::process::exit(1);
        }
        return Ok(());
    }
    let Some(_instance) = SingleInstance::acquire(INSTANCE_MUTEX)? else {
        message_box(
            TITLE,
            "The telemetry logger is already running (see the notification area).",
            MessageKind::Info,
        );
        return Ok(());
    };

    let config_path = args.config.unwrap_or_else(Config::default_path);
    let config = Config::load(&config_path)?;
    let mut log = AppLog::open(AppLog::default_path());
    log.line(&format!(
        "started {} (config {})",
        env!("CARGO_PKG_VERSION"),
        config_path.display()
    ));

    let items = Items {
        status: MenuItem::new("Starting...", false, None),
        auto_record: CheckMenuItem::new(
            "Record automatically",
            true,
            config.capture.auto_record,
            None,
        ),
        open_viewer: MenuItem::new("Open viewer and settings", viewer_exe().is_some(), None),
        open_log: MenuItem::new("Open log", true, None),
        exit: MenuItem::new("Exit", true, None),
    };
    let menu = Menu::new();
    menu.append_items(&[
        &items.status,
        &PredefinedMenuItem::separator(),
        &items.auto_record,
        &PredefinedMenuItem::separator(),
        &items.open_viewer,
        &items.open_log,
        &PredefinedMenuItem::separator(),
        &items.exit,
    ])?;

    let icons = Icons::new();
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(TITLE)
        .with_icon(icons.get(Look::Waiting, false))
        .build()
        .context("cannot create the tray icon")?;

    let waker = Waker::for_current_thread();

    // The viewer signals the first event after saving settings, the
    // installer the second one before it replaces the program.
    let settings_changed = Arc::new(AtomicBool::new(false));
    watch_event(
        SETTINGS_CHANGED_EVENT,
        settings_changed.clone(),
        waker.clone(),
    )?;
    let quit = Arc::new(AtomicBool::new(false));
    watch_event(QUIT_EVENT, quit.clone(), waker.clone())?;
    let mut app = App {
        config,
        config_path,
        sim: args.sim,
        waker: waker.clone(),
        captures: None,
        tray,
        items,
        icons,
        log,
        last: Vec::new(),
        shown: StatusSnapshot::default(),
        refresh: None,
        restart_pending: false,
        settings_changed,
        quit,
        overlay: None,
        overlay_exited: Arc::new(AtomicBool::new(false)),
        overlay_policy: RestartPolicy::default(),
        overlay_retry: None,
    };
    app.start_capture()?;
    app.update_overlay();
    app.refresh();

    run_message_loop(&waker, |event| app.handle(event));

    app.log.line("exiting");
    if let Some(o) = app.overlay.take() {
        o.stop();
    }
    if let Some(c) = app.captures.take() {
        let s = c.shutdown();
        app.log_changes(&s);
    }
    Ok(())
}

impl App {
    fn start_capture(&mut self) -> Result<()> {
        let waker = self.waker.clone();
        let notify: Notify = Arc::new(move || waker.wake());
        let captures = Captures::start(&self.config, self.sim, Some(notify), |_| {})?;
        captures.set_auto_record(self.items.auto_record.is_checked());
        let names = captures.game_names();
        self.log.line(&format!("watching: {}", names.join(", ")));
        self.captures = Some(captures);
        Ok(())
    }

    fn handle(&mut self, event: LoopEvent) -> ControlFlow<()> {
        match event {
            LoopEvent::Wake | LoopEvent::Timer => {
                if self.quit.load(Ordering::Acquire) {
                    self.log.line("asked to exit (installer)");
                    return ControlFlow::Break(());
                }
                if self.settings_changed.swap(false, Ordering::AcqRel) {
                    self.reload_config();
                }
                if self.overlay_exited.swap(false, Ordering::AcqRel) {
                    self.on_overlay_exit();
                }
                if self
                    .overlay_retry
                    .as_ref()
                    .is_some_and(|(at, _)| Instant::now() >= *at)
                {
                    self.overlay_retry = None;
                    self.update_overlay();
                }
                self.refresh();
            }
            LoopEvent::Dispatched => {}
        }
        // Drain both channels on every message so they never grow.
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = e
            {
                self.open_viewer();
            }
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if self.on_menu(e.id()).is_break() {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    fn on_menu(&mut self, id: &MenuId) -> ControlFlow<()> {
        let it = &self.items;
        if id == it.exit.id() {
            return ControlFlow::Break(());
        } else if id == it.auto_record.id() {
            let on = it.auto_record.is_checked();
            self.log.line(&format!(
                "automatic recording {}",
                if on { "on" } else { "off" }
            ));
            if let Some(c) = &self.captures {
                c.set_auto_record(on);
            }
            // Persist it, so the viewer's settings show the same state. Start
            // from the file, not our copy: the viewer may have saved other
            // settings we have not reloaded yet.
            self.config.capture.auto_record = on;
            let saved = Config::edit(&self.config_path, |c| c.capture.auto_record = on);
            if let Err(e) = saved {
                self.log.line(&format!("cannot save settings: {e:#}"));
            }
        } else if id == it.open_log.id() {
            if let Err(e) = open_in_notepad(self.log.path()) {
                self.log.line(&format!("cannot start notepad: {e}"));
            }
        } else if id == it.open_viewer.id() {
            self.open_viewer();
        }
        self.refresh();
        ControlFlow::Continue(())
    }

    /// Update icon, tooltip and menu from the capture status.
    fn refresh(&mut self) {
        let Some(captures) = &self.captures else {
            return;
        };
        let all = captures.statuses();
        let watched = captures.game_names();
        self.log_changes(&all);
        let (game, s) = match most_relevant(&all) {
            Some((g, s)) => (Some(*g), s.clone()),
            None => (None, StatusSnapshot::default()),
        };

        let recording = s.state == CaptureState::Recording;
        if recording && self.refresh.is_none() {
            self.refresh = match ThreadTimer::start(REFRESH_MS) {
                Ok(t) => Some(t),
                Err(e) => {
                    self.log.line(&format!("cannot start a timer: {e}"));
                    None
                }
            };
        } else if !recording {
            self.refresh = None;
        }

        let problem = s.error.as_ref().or(s.warning.as_ref());
        let _ = self
            .tray
            .set_icon(Some(self.icons.get(look(&s), problem.is_some())));

        let status = status_text(game, &s, &watched);
        self.items.status.set_text(&status);
        let mut tip = format!("{TITLE}\n{status}");
        if let Some(p) = problem {
            tip.push('\n');
            tip.push_str(p);
        }
        let _ = self.tray.set_tooltip(Some(truncate(&tip, TOOLTIP_MAX)));

        self.shown = s;
        if self.restart_pending && !recording {
            self.restart_pending = false;
            self.restart_capture();
        }
    }

    /// Log what changed in each game's status (lines prefixed with the game id).
    fn log_changes(&mut self, all: &[(&'static Game, StatusSnapshot)]) {
        for (game, line) in report::changes_by_game(&self.last, all) {
            self.log
                .line(&format!("{}: {}", game.id, line.trim_start()));
        }
        self.last = all.to_vec();
    }

    /// Folder of the current or last recording, else the configured one.
    fn recordings_dir(&self) -> PathBuf {
        self.shown
            .output_dir
            .clone()
            .unwrap_or_else(|| self.config.output.dir.clone())
    }

    /// Open the viewer (settings are edited there); without it, the recordings folder.
    fn open_viewer(&mut self) {
        match viewer_exe() {
            Some(exe) => {
                if let Err(e) = Command::new(&exe).spawn() {
                    self.log
                        .line(&format!("cannot start {}: {e}", exe.display()));
                }
            }
            None => self.open_dir(),
        }
    }

    fn open_dir(&mut self) {
        let dir = self.recordings_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Err(e) = Command::new("explorer.exe").arg(&dir).spawn() {
            self.log.line(&format!("cannot start explorer: {e}"));
        }
    }

    fn reload_config(&mut self) {
        let new = match Config::load(&self.config_path) {
            Ok(c) => c,
            Err(e) => {
                message_box(
                    TITLE,
                    &format!("{e:#}\n\nSettings were not changed."),
                    MessageKind::Error,
                );
                return;
            }
        };
        let old = std::mem::replace(&mut self.config, new);
        self.log.line("settings reloaded");
        if self.config.output != old.output {
            self.log.line(&format!(
                "recordings folder: {}",
                self.config.output.dir.display()
            ));
        }
        if let Some(c) = &self.captures {
            c.set_output(&self.config, None);
        }
        // The overlay reloads its own settings; only start or stop it here
        // (and start it again even if it kept exiting before).
        self.overlay_policy.reset();
        self.update_overlay();
        if self.config.capture.auto_record != old.capture.auto_record {
            self.items
                .auto_record
                .set_checked(self.config.capture.auto_record);
            if let Some(c) = &self.captures {
                c.set_auto_record(self.config.capture.auto_record);
            }
        }
        // Timing, compression and the watched games need new pipelines; never
        // cut a recording short for it.
        if old.pipeline_params() != self.config.pipeline_params() {
            if self.shown.state == CaptureState::Recording {
                self.restart_pending = true;
                self.log
                    .line("capture settings apply after the current recording");
            } else {
                self.restart_capture();
            }
        }
    }

    /// Run the overlay program exactly while an overlay is switched on.
    fn update_overlay(&mut self) {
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
    fn on_overlay_exit(&mut self) {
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

    fn restart_capture(&mut self) {
        if let Some(c) = self.captures.take() {
            let s = c.shutdown();
            self.log_changes(&s);
        }
        self.log.line("capture restarted with new settings");
        if let Err(e) = self.start_capture() {
            self.log.line(&format!("ERROR: {e:#}"));
            message_box(TITLE, &format!("{e:#}"), MessageKind::Error);
        }
    }
}

/// One line for the tray menu and tooltip. `game` is the game of `s`;
/// `watched` the names of all watched games.
fn status_text(game: Option<&Game>, s: &StatusSnapshot, watched: &[&str]) -> String {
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

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max - 3).collect();
    t.push_str("...");
    t
}

fn open_in_notepad(path: &Path) -> std::io::Result<()> {
    Command::new("notepad.exe").arg(path).spawn().map(|_| ())
}

/// `tl-viewer.exe` next to the logger, if installed.
fn viewer_exe() -> Option<PathBuf> {
    sibling_exe(VIEWER_EXE)
}

/// The tray icon for a status: recording, paused, attached or waiting.
fn look(s: &StatusSnapshot) -> Look {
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
