# telemetry_logger

Lightweight telemetry logger for sim racing games, written in Rust. Assetto Corsa Rally is supported first, Le Mans Ultimate next.
Top priority: minimal impact on the game (CPU, RAM, I/O). Recordings store raw shared-memory frames and are analysed after driving in a dedicated viewer.

## Requirements

- Windows 10 1803+ / Windows 11
- [rustup](https://rustup.rs) (`stable-x86_64-pc-windows-msvc` toolchain)
- Visual Studio Build Tools with the "Desktop development with C++" workload (MSVC + Windows SDK)

## Layout

| Path | Description |
|---|---|
| `crates/tl-win` | Win32 wrappers: read-only shared memory, QPC, high-resolution timer, thread QoS, process lookup, disk space |
| `crates/tl-format` | `.tlr` recording format: compressed, self-contained chunks of raw frames; survives crashes |
| `crates/tl-capture` | Capture pipeline: game source → sampler thread → writer thread, session tracking, output folder handling |
| `crates/tl-acr` | Assetto Corsa Rally: shared memory layout (ACC 1.8 compatible) and capture source |
| `apps/tl-logger` | The logger (console mode for now; tray icon planned) |
| `apps/tl-dev` | Developer tools: `probe`, `snapshot`, `dump`, `diff`, `sim`, `info`, `export` |

## Running the logger

```powershell
cargo build --release
.\target\release\tl-logger.exe --console                          # waits for ACR, records automatically
.\target\release\tl-logger.exe --console --output-dir D:\Telemetry
```

Recordings go to `Documents\TelemetryLogger\ACR\` by default. Settings live in `%APPDATA%\telemetry_logger\config.toml`; every key is optional:

```toml
[output]
dir = 'D:\Telemetry'
per_game_subfolders = true
file_name_template = "{date}_{time}_{game}_{car}_{track}"
min_free_gb = 1.0

[capture]
auto_record = true
poll_period_us = 1000
zstd_level = 1
menu_grace_s = 5
idle_timeout_s = 120
```

If the output folder is unavailable (disconnected drive, no permission), recordings go to `%LOCALAPPDATA%\telemetry_logger\fallback\` and a warning is shown.

## Testing without the game

```powershell
.\target\release\tl-dev.exe sim                                   # fake ACR shared memory (default script)
.\target\release\tl-logger.exe --console --sim --output-dir captures\test
.\target\release\tl-dev.exe info captures\test\ACR\<file>.tlr     # rates, missed frames, compression, events
.\target\release\tl-dev.exe export captures\test\ACR\<file>.tlr physics physics.csv
```

## Probing ACR (stage 1)

Start the game and load a stage, then run:

```powershell
.\target\release\tl-dev.exe probe --seconds 60
.\target\release\tl-dev.exe snapshot captures --label parked    # car standing still
.\target\release\tl-dev.exe snapshot captures --label driving   # while driving
.\target\release\tl-dev.exe diff physics captures/parked_physics.bin captures/driving_physics.bin --zeros
```

Record the findings in [docs/acr-shared-memory.md](docs/acr-shared-memory.md).

## Tests

```powershell
cargo test --workspace
```
