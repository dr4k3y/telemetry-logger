# telemetry_logger

Lightweight telemetry logger for sim racing games, written in Rust. Supports Assetto Corsa Rally and Le Mans Ultimate.
Top priority: minimal impact on the game (CPU, RAM, I/O). Recordings store raw shared-memory frames and are analysed after driving in a dedicated viewer.

## Installing

Download `TelemetryLogger-<version>-setup.exe` from the [releases](https://github.com/dr4k3y/telemetry-logger/releases) and run it. It installs for the current user without administrator rights (the first page offers an installation for all users), adds Start menu entries for the logger and the viewer, optionally starts the logger with Windows, and starts it at the end. Windows 10 1803 or newer, 64-bit; nothing else is needed (the C runtime is linked in). Updating closes a running logger cleanly first (its recording is finished), and so does uninstalling; settings (`%APPDATA%\telemetry_logger`) and recordings are kept.

The installer is not code-signed, so SmartScreen may warn about an unknown publisher ("More info", "Run anyway").

## Building from source

### Requirements

- Windows 10 1803+ / Windows 11
- [rustup](https://rustup.rs) (`stable-x86_64-pc-windows-msvc` toolchain)
- Visual Studio Build Tools with the "Desktop development with C++" workload (MSVC + Windows SDK)

## Layout

| Path | Description |
|---|---|
| `crates/tl-win` | Win32 wrappers: read-only shared memory, QPC, high-resolution timer, thread QoS, process lookup, disk space |
| `crates/tl-format` | `.tlr` recording format: compressed, self-contained chunks of raw frames; survives crashes |
| `crates/tl-capture` | Capture pipeline: game source → sampler thread → writer thread, session tracking, output folder handling |
| `crates/tl-analysis` | Game-neutral recording model for the viewer: channels, runs, lazy channel decoding, time delta, per-pixel (M4) decimation |
| `crates/tl-acr` | Assetto Corsa Rally: shared memory layout (ACC 1.8 compatible), capture source, recording decoder (runs split on restarts, finish detection) |
| `crates/tl-lmu` | Le Mans Ultimate: own bindings of `LMU_Data` (checked against the game's header), lock-free capture source, recording decoder (laps, lap distance) |
| `crates/tl-live` | Game-neutral live timing for the overlay: the `LiveSource` interface, reference runs and the delta against the fastest known run |
| `crates/tl-widgets` | Game-neutral model of custom overlay widgets: elements, sources, formulas of computed channels, the display list builder, sample values and templates |
| `crates/tl-games` | Registry of supported games: the only place the apps get game sources, live sources and decoders from |
| `apps/tl-logger` | The logger: `tl-logger` (tray icon) and `tl-logger-cli` (same capture, status in the terminal); one capture pipeline per game; starts the overlay |
| `apps/tl-overlay` | In-game overlay: live time delta in a click-through window over the game (separate program, started by the logger) |
| `apps/tl-viewer` | Viewer (egui): runs, channel plots against distance or time, run overlays (also across recordings of the same stage), time delta, track map |
| `apps/tl-dev` | Developer tools: ACR `probe`, `snapshot`, `dump`, `diff`, `trace`, `sim`; LMU `lmu-probe`, `lmu-sim`; recordings `info`, `runs`, `export`, `codec-bench` |

Games are kept independent of each other: see [docs/architecture.md](docs/architecture.md).

## Running the logger

```powershell
cargo build --release
.\target\release\tl-logger.exe                                    # tray icon; waits for the games, records automatically
.\target\release\tl-logger-cli.exe                                # the same in a terminal
.\target\release\tl-logger-cli.exe --output-dir D:\Telemetry
```

The tray icon shows the state: grey = waiting for the game, amber = game running, red = recording, dark red = recording but the game is paused or in a menu (nothing is written), teal = automatic recording switched off; an orange badge means a warning (fallback folder, low disk space, dropped frames) or an error, described in the tooltip. Double click the icon to open the viewer. The menu (right click) shows the status and can switch automatic recording on or off, open the viewer, open the log (`%LOCALAPPDATA%\telemetry_logger\logger.log`) and exit. Only one tray instance runs at a time.

All settings are edited in the viewer (Settings button); on Save the running logger is notified and reloads them at once. A changed folder applies to the next recording; changed capture settings apply once the current recording ends. "Trim recordings" (Settings > Recordings) removes the unfinished ACR runs from every recording in the ACR and LMU subfolders of the recordings folder and deletes recordings without a finished run or complete lap; it cannot be undone. "Keep only finished runs" (Settings > Games, ACR) does the same to each ACR recording when it ends.

Recordings go to `Documents\TelemetryLogger\ACR\` and `...\LMU\` by default. Settings live in `%APPDATA%\telemetry_logger\config.toml` (edited by the viewer's Settings window; every key is optional when editing by hand):

```toml
[output]
dir = 'D:\Telemetry'
per_game_subfolders = true
file_name_template = "{date}_{time}_{game}_{car}_{track}"
min_free_gb = 1.0

[capture]
auto_record = true
zstd_level = 1
menu_grace_s = 5
idle_timeout_s = 120

[games.acr]
enabled = true
poll_period_us = 250          # optional; polling while waiting for the next physics step
poll_after_frame_us = 1500    # optional; sleep after a new step (steps are rarely closer than that)
record_rate_hz = 107          # optional; physics frames per second to keep (0 = all ~322; default 107)

[games.lmu]
enabled = true                # polling defaults: 1000 us, 7000 us after an update (telemetry is 100 Hz)
record_rate_hz = 0            # optional; telemetry frames per second to keep (default 0 = all ~100)

[overlays.delta]              # in-game time delta, see "Overlay" below
enabled = false
reference = "session"         # session | file | folder
reference_file = 'D:\Telemetry\ACR\best.tlr'   # for reference = "file"
show_bar = true
bar_range_s = 2.0
show_reference = true
show_predicted = true
show_final = true
monitor = 0                   # 0 = primary, then from left to right
x = 0.5                       # 0 = left edge, 0.5 = centred, 1 = right edge
y = 0.08                      # 0 = top edge, 1 = bottom edge
scale = 1.0
opacity = 0.85
```

Polling values left out follow the game's tuned defaults.

Recording rate (Settings > Games): ACR physics is published at ~322 Hz and recorded at 107 Hz by default, which makes recordings ~60 % smaller. Measured on a 7-minute stage against the full rate (error of the skipped frames, linearly interpolated, as % of the channel's range): throttle, brake, steering, speed, rpm and suspension travel stay within 0.5 % (95th percentile); lateral, longitudinal and vertical acceleration within ~3 %, and short peaks (impacts) can be missed. Choose every frame for damper or impact analysis. LMU telemetry is published at only ~100 Hz, about the spacing of ACR at 107 Hz, so it is recorded in full by default; at 50 Hz its vertical acceleration and suspension travel errors are already 4x those of ACR at 107 Hz. Kept frames are raw game frames, so the viewer reads such recordings as usual. Settings files of older versions (polling in `[capture]`) are migrated to `[games.acr]` automatically.

ACR: recording starts when a stage is loaded and the physics page is live, pauses (nothing is written) while the game is paused, and stops 5 s after returning to the menu, after 2 minutes of pause, or when the game exits. LMU: recording starts when you drive (not at the garage monitor), pauses while the game is paused and stops 5 s after returning to the garage; each session (practice, qualifying, race) gets its own file, split into laps in the viewer. While recording, the logger uses about 1 % of one CPU core and ~8 MB of RAM; recordings take about 110 MB per hour of driving in ACR (at the default 107 Hz; ~290 MB at every frame) and ~200 MB in LMU.

If the output folder is unavailable (disconnected drive, no permission), recordings go to `%LOCALAPPDATA%\telemetry_logger\fallback\` and a warning is shown.

## Viewer

```powershell
.\target\release\tl-viewer.exe                                    # lists recordings from the logger's folder
.\target\release\tl-viewer.exe path\to\recording.tlr
.\target\release\tl-viewer.exe a.tlr b.tlr                        # compare runs of the same stage
```

Also available from the tray menu (Open viewer and settings...). The list shows the recordings of every game in the game subfolders (ACR, LMU) of the chosen folder, and only those; the buttons above it (All, ACR, LMU, with the number of recordings) switch between games. Picking a game's subfolder (`ACR`, `LMU`) as the folder lists the folder above it with that game selected. A restart of the stage splits the recording into runs (the stage clock and distance reset); tick the runs to overlay them. Runs from other recordings of the same stage can be added for comparison with the + button next to a recording in the list, Compare file..., or more paths on the command line (`tl-viewer.exe a.tlr b.tlr`); recordings of another stage (or game) are refused. Compared runs are named by recording letter and run number (A1, A2, B1). With distance on the x axis, runs line up on the stage. Runs that did not reach the finish line (restart, exit, recording started late) are shown in red. The fastest complete run (lap) of all open recordings is shown in purple. A time delta plot shows where time was lost (+) or gained (-) against the fastest ticked finished run (the first ticked run if none finished); with time on the x axis it is drawn over the reference run's time (the delta when the other run reached the same spot). On the right: the whole track map, a close-up map that zooms together with the plots (it shows as much road as the plots and keeps the car of the delta reference run at the cursor in its centre; zoomed out to the whole run it shows the stage at the same scale as the map above), and the values at the cursor. Drag to pan; hold the left mouse button and scroll up to zoom in or down to zoom out (Ctrl + wheel also zooms); double click to reset. To change the order of the channel plots, drag a plot with the left mouse button by its handle: the strip with the dots, between the plot's title and the plot itself (also during playback). The order is kept per game. Only the ticked channels are decoded (in the background), so long recordings open quickly.

The button in the top right corner shows the installed version. On start the viewer checks the latest GitHub release; if it is newer, the button reads "Update to <version>" and a click downloads the installer, checks it against the SHA-256 digest GitHub publishes for the release asset (only installers from this repository's releases are accepted) and runs it silently (same folder, install mode and options as before; the logger finishes its recording, both programs are closed and started again). Settings and recordings are kept.

### Corners

The viewer finds the corners of the track from the driven line. The numbering can change when the reference run changes.

- **Corner selector:** the "Corner:" selector above the plots picks a corner. Use ◀ and ▶, or the Left and Right arrow keys, to step through them. Picking a corner zooms every plot and the close-up map to it. "Whole run" (or a double click) shows the whole run again.
- **Corner markers:** each corner apex has a dim line and a T{n} label on the plots. The selected corner is shaded. The maps show the corner numbers, and the selected corner in white.
- **Corner times table:** the right panel lists the time through each corner of the reference run. For every other shown run it gives the difference: + means slower, - means faster. Click a row to jump to that corner.
- **Reference run:** the corners come from the reference run, which is the fastest finished shown run, or else the first shown run.
- **Rally stages and laps:** corners work for rally stages (ACR) and circuit laps (LMU). On a lap, corner 1 is the first corner after the line.
- **Small kinks:** bends under 30° are not counted as corners.

### Playback

**Play** above the plots (or Space) plays the shown runs in real time, at 0.25× to 4× speed.

- It switches the x axis to time and keeps the part of the run in view.
- A yellow line marks the playhead on every plot. The cursor values and the cars on the maps follow it.
- It works at any zoom. The playhead stays in the middle of the view, and the view scrolls under it. Zooming in and out during playback works and keeps the playhead in place; panning is undone while it plays.
- Click a plot to move the playhead. Picking a corner moves it to the start of the corner, so a corner can be played again.

## Overlay (time delta)

Switched on in the viewer (Settings > Overlays > Show the time delta in the game). The games button next to each widget in the list picks the games it is shown for (none ticked: every game). The logger then starts `tl-overlay.exe`, a separate program, so a problem in the overlay can never stop a recording; it exits with the logger. While you drive it shows how much time you lose (+, red) or gain (-, green) at the current spot against the reference, with an optional bar, the reference time and its source, the predicted time (reference + delta) and, after the finish line or a lap, the result (purple when it is your new best). It is hidden in menus and while paused.

The reference is the fastest known run of the stage (ACR) or lap (LMU):

- **Best run of the current session** (default): your fastest finished run since the car and stage (LMU: track, session and car) were loaded; the first run has no reference.
- **Best run of a saved recording**: the fastest finished run of the chosen recording, used only on its own stage or track (otherwise the session's best). Right-click a recording in the viewer's list and choose "Use as overlay reference" to pick it.
- **Fastest run of the stage in the folder**: the fastest finished run of the stage among all recordings in the recordings folder (looked up when the stage is loaded, on a low-priority thread).

Whichever is chosen, a faster run of the current session replaces the reference from the next run on.

Position: "Position on screen..." shows the overlay with a yellow frame; drag it anywhere on any monitor, Ctrl + mouse wheel changes its size, Enter (or "Done positioning") ends; the position is saved at once. The tab also offers the monitor, X/Y in percent, quick positions and a thumbnail to drag. The position is stored relative to the monitor, so it survives a change of resolution, and the overlay always stays fully on screen. "Save and show test overlay" shows sample values for 10 s.

The overlay reads the games' shared memory read-only, like the logger, and draws a topmost click-through window that never takes the focus. Nothing is injected into the game, so it is visible in windowed and borderless (fullscreen windowed) mode, not in exclusive fullscreen. It wakes up every 2 s while no game runs, every 250 ms in menus and 20 times per second while driving, and redraws only when the shown values change, at most 10 times per second (GDI, no GPU): about 0.4 % of one CPU core while the delta changes and ~3 MB of private memory (measured on the simulator). Its log is `%LOCALAPPDATA%\telemetry_logger\overlay.log`.

Besides the time delta, you can build your own overlay widgets in the viewer (Settings > Overlays > New widget...): values such as speed, pedals, rev lights or a graph, with simple formulas such as `throttle - brake`. Each widget is its own window. See [docs/overlay-widgets.md](docs/overlay-widgets.md).

```powershell
.\target\release\tl-overlay.exe --sim        # follow the simulators (see below)
.\target\release\tl-overlay.exe --edit       # place it (Enter when done)
.\target\release\tl-overlay.exe --preview    # sample values for 10 s
```

## Testing without the game

The simulators publish under their own shared memory names (`Local\tlsim_*`), so they can run next to the real games; `--sim` makes the logger read only those names.

```powershell
.\target\release\tl-dev.exe sim                                   # fake ACR: menu, stage, pause, restart, menu, second stage
.\target\release\tl-dev.exe lmu-sim                               # fake LMU: garage, laps with an out lap, pause, garage
.\target\release\tl-logger-cli.exe --sim --output-dir captures\test
.\target\release\tl-dev.exe info captures\test\ACR\<file>.tlr     # rates, missed frames, compression, events
.\target\release\tl-dev.exe runs captures\test\LMU\<file>.tlr     # runs / laps, times, complete or not
.\target\release\tl-dev.exe export captures\test\ACR\<file>.tlr physics physics.csv
.\target\release\tl-dev.exe codec-bench captures\test\ACR\<file>.tlr   # compare chunk encodings
```

For the overlay, `run:STAGE:METRES[:PACE]` drives a stage to the finish line (the clock stops, the car rolls on) at a pace (1.1 = 10 % faster), so runs have different times; `lmu-sim` varies the pace from lap to lap:

```powershell
.\target\release\tl-dev.exe sim --script "menu:2,run:Stage A:400,restart:1,run:Stage A:400:0.9,restart:1,run:Stage A:400:1.1,menu:3"
.\target\release\tl-overlay.exe --sim                             # with the overlay switched on in config.toml
```

## Probing ACR (stage 1)

Start the game and load a stage, then run:

```powershell
.\target\release\tl-dev.exe probe --seconds 60
.\target\release\tl-dev.exe snapshot captures --label parked    # car standing still
.\target\release\tl-dev.exe snapshot captures --label driving   # while driving
.\target\release\tl-dev.exe diff physics captures/parked_physics.bin captures/driving_physics.bin --zeros
.\target\release\tl-dev.exe trace --seconds 30 --out captures/trace.csv   # exact update timeline (busy-polls one core)
```

Record the findings in [docs/acr-shared-memory.md](docs/acr-shared-memory.md).

## Probing LMU

Start the game (with Settings > Gameplay > Enable Plugins on), drive, then run:

```powershell
.\target\release\tl-dev.exe lmu-probe --seconds 60    # update rates, torn copies, game state, data event type
python tools\lmu-layout-check.py                       # bindings vs the game's header (needs VS Build Tools)
```

Record the findings in [docs/lmu-shared-memory.md](docs/lmu-shared-memory.md).

## Building the installer

```powershell
winget install JRSoftware.InnoSetup        # once (Inno Setup 6)
.\scripts\build-installer.ps1               # release build + dist\TelemetryLogger-<version>-setup.exe
```

The version comes from `[workspace.package]` in `Cargo.toml`. Pushing a tag `v<version>` runs `.github/workflows/release.yml`, which tests, builds the installer and publishes it as a GitHub release. The program icon is generated by `scripts/make-icon.py` (`installer/app.ico`) and embedded in the executables. `tl-logger --quit` asks a running logger to finish its recording and exit (used by the installer).

## Tests

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check advisories        # known vulnerabilities in dependencies (cargo install cargo-deny)
```

`.github/workflows/ci.yml` runs formatting, clippy, the tests and the advisory check on every push and pull request.
