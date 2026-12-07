//! Tray icon, menu and the UI event loop.

mod args;
mod overlay;
mod status;

pub use args::Args;

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use tl_capture::status::Notify;
use tl_capture::{CaptureState, StatusSnapshot};
use tl_games::Game;
use tl_logger::captures::{Captures, most_relevant};
use tl_logger::overlay_process::{OverlayProcess, RestartPolicy};
use tl_logger::report;
use tl_settings::applog::AppLog;
use tl_settings::{
    Config, INSTANCE_MUTEX, QUIT_EVENT, SETTINGS_CHANGED_EVENT, VIEWER_EXE, sibling_exe,
};
use tl_win::ui::{
    LoopEvent, MessageKind, NamedEvent, SingleInstance, ThreadTimer, Waker, message_box,
    run_message_loop,
};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::icons::{Icons, Look};
use args::quit_running;
use status::{look, status_text, truncate};

const TITLE: &str = "Telemetry logger";
/// Tooltip refresh while recording.
const REFRESH_MS: u32 = 2000;
/// Windows truncates tray tooltips to 127 characters.
const TOOLTIP_MAX: usize = 127;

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
        open_viewer: MenuItem::new("Open viewer and settings...", viewer_exe().is_some(), None),
        open_log: MenuItem::new("Open log...", true, None),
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

fn open_in_notepad(path: &Path) -> std::io::Result<()> {
    Command::new("notepad.exe").arg(path).spawn().map(|_| ())
}

/// `tl-viewer.exe` next to the logger, if installed.
fn viewer_exe() -> Option<PathBuf> {
    sibling_exe(VIEWER_EXE)
}
