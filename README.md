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
| `crates/tl-analysis` | Game-neutral recording model for the viewer: channels, runs, lazy channel decoding, time delta, min/max decimation |
| `crates/tl-acr` | Assetto Corsa Rally: shared memory layout (ACC 1.8 compatible), capture source, recording decoder (runs split on restarts, finish detection) |
| `crates/tl-lmu` | Le Mans Ultimate: own bindings of `LMU_Data` (checked against the game's header), lock-free capture source, recording decoder (laps, lap distance) |
| `crates/tl-games` | Registry of supported games: the only place the apps get game sources and decoders from |
| `apps/tl-logger` | The logger: `tl-logger` (tray icon) and `tl-logger-cli` (same capture, status in the terminal); one capture pipeline per game |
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

The tray icon shows the state: grey = waiting for the game, yellow = game running, red = recording, dark red = recording but the game is paused or in a menu (nothing is written), blue = automatic recording switched off; an orange badge means a warning (fallback folder, low disk space, dropped frames) or an error, described in the tooltip. Double click the icon to open the viewer. The menu (right click) shows the status and can switch automatic recording on or off, open the viewer, open the log (`%LOCALAPPDATA%\telemetry_logger\logger.log`) and exit. Only one tray instance runs at a time.

All settings are edited in the viewer (Settings button); on Save the running logger is notified and reloads them at once. A changed folder applies to the next recording; changed capture settings apply once the current recording ends.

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

Also available from the tray menu (Open viewer). The list shows the recordings of every game in the recordings folder; the buttons above it (All, ACR, LMU, with the number of recordings) switch between games. Picking a game's subfolder (`ACR`, `LMU`) as the folder lists the folder above it with that game selected. A restart of the stage splits the recording into runs (the stage clock and distance reset); tick the runs to overlay them. Runs from other recordings of the same stage can be added for comparison with the + button next to a recording in the list, Compare file..., or more paths on the command line (`tl-viewer.exe a.tlr b.tlr`); recordings of another stage (or game) are refused. Compared runs are named by recording letter and run number (A1, A2, B1). With distance on the x axis, runs line up on the stage. Runs that did not reach the finish line (restart, exit, recording started late) are shown in red. The fastest complete run (lap) of all open recordings is shown in purple. A time delta plot shows where time was lost (+) or gained (-) against the fastest ticked finished run (the first ticked run if none finished); with time on the x axis it is drawn over the reference run's time (the delta when the other run reached the same spot). On the right: the whole track map, a close-up map that zooms together with the plots (it shows as much road as the plots and keeps the car of the delta reference run at the cursor in its centre), and the values at the cursor. Drag to pan; hold the left mouse button and scroll up to zoom in or down to zoom out (Ctrl + wheel also zooms); double click to reset. Only the ticked channels are decoded (in the background), so long recordings open quickly.

The button in the top right corner shows the installed version. On start the viewer checks the latest GitHub release; if it is newer, the button reads "Update to <version>" and a click downloads the installer, checks it against the SHA-256 digest GitHub publishes for the release asset (only installers from this repository's releases are accepted) and runs it silently (same folder, install mode and options as before; the logger finishes its recording, both programs are closed and started again). Settings and recordings are kept.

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
