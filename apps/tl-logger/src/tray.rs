//! Tray icon, menu and the UI event loop.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use clap::Parser;
use tl_acr::AcrSource;
use tl_capture::status::Notify;
use tl_capture::{Capture, CaptureState, Phase, StatusSnapshot};
use tl_logger::applog::AppLog;
use tl_logger::config::CaptureSection;
use tl_logger::{Config, INSTANCE_MUTEX, QUIT_EVENT, SETTINGS_CHANGED_EVENT, report};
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
    capture: Option<Capture>,
    tray: TrayIcon,
    items: Items,
    icons: Icons,
    log: AppLog,
    last: StatusSnapshot,
    refresh: Option<ThreadTimer>,
    /// Capture settings changed while recording; restart when it ends.
    restart_pending: bool,
    /// Set by the settings watcher thread when the viewer saved new settings.
    settings_changed: Arc<AtomicBool>,
    /// Set when `tl-logger --quit` (the installer) asked to exit.
    quit: Arc<AtomicBool>,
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

/// Thread blocked on a named event (costs nothing): sets `flag` and wakes the
/// message loop every time the event is signalled. Ends with the process.
fn watch_event(name: &str, flag: Arc<AtomicBool>, waker: Waker) -> Result<()> {
    let event = NamedEvent::create(name).with_context(|| format!("cannot create event {name}"))?;
    std::thread::Builder::new()
        .name("tl-event-watch".into())
        .spawn(move || {
            loop {
                event.wait();
                flag.store(true, Ordering::Release);
                waker.wake();
            }
        })?;
    Ok(())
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
        capture: None,
        tray,
        items,
        icons,
        log,
        last: StatusSnapshot::default(),
        refresh: None,
        restart_pending: false,
        settings_changed,
        quit,
    };
    app.start_capture()?;
    app.refresh();

    run_message_loop(&waker, |event| app.handle(event));

    app.log.line("exiting");
    if let Some(c) = app.capture.take() {
        let s = c.shutdown();
        app.log_changes(&s);
    }
    Ok(())
}

impl App {
    fn start_capture(&mut self) -> Result<()> {
        let source = if self.sim {
            AcrSource::simulated()
        } else {
            AcrSource::new()
        };
        let waker = self.waker.clone();
        let notify: Notify = Arc::new(move || waker.wake());
        let capture = Capture::start(source, self.config.capture_config(), Some(notify))
            .context("cannot start the capture")?;
        capture.set_auto_record(self.items.auto_record.is_checked());
        self.capture = Some(capture);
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
            if let Some(c) = &self.capture {
                c.set_auto_record(on);
            }
            // Persist it, so the viewer's settings show the same state.
            self.config.capture.auto_record = on;
            if let Err(e) = self.config.save(&self.config_path) {
                self.log.line(&format!("cannot save settings: {e:#}"));
            }
        } else if id == it.open_log.id() {
            open_in_notepad(self.log.path());
        } else if id == it.open_viewer.id() {
            self.open_viewer();
        }
        self.refresh();
        ControlFlow::Continue(())
    }

    /// Update icon, tooltip and menu from the capture status.
    fn refresh(&mut self) {
        let Some(capture) = &self.capture else { return };
        let s = capture.status();
        self.log_changes(&s);

        let recording = s.state == CaptureState::Recording;
        if recording && self.refresh.is_none() {
            self.refresh = ThreadTimer::start(REFRESH_MS).ok();
        } else if !recording {
            self.refresh = None;
        }

        let look = match s.state {
            CaptureState::Recording if s.phase.is_some_and(|p| p != Phase::Live) => {
                Look::RecordingIdle
            }
            CaptureState::Recording => Look::Recording,
            _ if !s.auto_record => Look::Paused,
            CaptureState::Attached => Look::Attached,
            CaptureState::Waiting | CaptureState::Stopped => Look::Waiting,
        };
        let problem = s.error.as_ref().or(s.warning.as_ref());
        let _ = self
            .tray
            .set_icon(Some(self.icons.get(look, problem.is_some())));

        let status = status_text(&s);
        self.items.status.set_text(&status);
        let mut tip = format!("{TITLE}\n{status}");
        if let Some(p) = problem {
            tip.push('\n');
            tip.push_str(p);
        }
        let _ = self.tray.set_tooltip(Some(truncate(&tip, TOOLTIP_MAX)));

        if self.restart_pending && !recording {
            self.restart_pending = false;
            self.restart_capture();
        }
        self.last = s;
    }

    fn log_changes(&mut self, s: &StatusSnapshot) {
        for line in report::changes(&self.last, s) {
            self.log.line(line.trim_start());
        }
    }

    /// Folder of the current or last recording, else the configured one.
    fn recordings_dir(&self) -> PathBuf {
        self.last
            .output_dir
            .clone()
            .unwrap_or_else(|| self.config.output.dir.clone())
    }

    /// Open the viewer (settings are edited there); without it, the recordings folder.
    fn open_viewer(&self) {
        match viewer_exe() {
            Some(exe) => {
                let _ = Command::new(exe).spawn();
            }
            None => self.open_dir(),
        }
    }

    fn open_dir(&self) {
        let mut dir = self.recordings_dir();
        if self.config.output.per_game_subfolders && self.last.output_dir.is_none() {
            dir = dir.join("ACR");
        }
        let _ = std::fs::create_dir_all(&dir);
        let _ = Command::new("explorer.exe").arg(&dir).spawn();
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
        if let Some(c) = &self.capture {
            c.set_output(self.config.output_config());
        }
        if self.config.capture.auto_record != old.capture.auto_record {
            self.items
                .auto_record
                .set_checked(self.config.capture.auto_record);
            if let Some(c) = &self.capture {
                c.set_auto_record(self.config.capture.auto_record);
            }
        }
        // Timing and compression need a new pipeline; never cut a recording short for it.
        if capture_params(&old.capture) != capture_params(&self.config.capture) {
            if self.last.state == CaptureState::Recording {
                self.restart_pending = true;
                self.log
                    .line("capture settings apply after the current recording");
            } else {
                self.restart_capture();
            }
        }
    }

    fn restart_capture(&mut self) {
        if let Some(c) = self.capture.take() {
            let s = c.shutdown();
            self.log_changes(&s);
            self.last = s;
        }
        self.log.line("capture restarted with new settings");
        if let Err(e) = self.start_capture() {
            self.log.line(&format!("ERROR: {e:#}"));
            message_box(TITLE, &format!("{e:#}"), MessageKind::Error);
        }
    }
}

/// Capture settings that need a pipeline restart (all but `auto_record`).
fn capture_params(c: &CaptureSection) -> CaptureSection {
    CaptureSection {
        auto_record: true,
        ..c.clone()
    }
}

fn status_text(s: &StatusSnapshot) -> String {
    let game = s.game.map_or_else(|| "ACR".to_string(), str::to_uppercase);
    match s.state {
        CaptureState::Recording => {
            let what = match s.phase {
                Some(Phase::Paused) => "paused, nothing written",
                Some(Phase::Menu) => "in menu, nothing written",
                Some(Phase::Replay) => "replay, nothing written",
                Some(Phase::Live) | None => "driving",
            };
            let mut t = format!(
                "Recording {game} ({what}): {:.1} MB",
                s.bytes_written as f64 / 1e6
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
            "Waiting for the game, automatic recording off".to_string()
        }
        CaptureState::Waiting => "Waiting for Assetto Corsa Rally".to_string(),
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

fn open_in_notepad(path: &Path) {
    let _ = Command::new("notepad.exe").arg(path).spawn();
}

/// `tl-viewer.exe` next to the logger, if installed.
fn viewer_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name("tl-viewer.exe");
    exe.is_file().then_some(exe)
}
