# Le Mans Ultimate: shared memory

LMU publishes its own interface, documented by the headers in `<LMU>\Support\SharedMemoryInterface\`. Those headers may not be redistributed or modified, so this repository has its own bindings (`crates/tl-lmu/src/layout.rs`) and checks them against the local headers with `tools/lmu-layout-check.py`.

## Game

| Field | Value |
|---|---|
| Steam app id | 2399420 |
| Process | `Le Mans Ultimate.exe` |
| Mapping | `LMU_Data` (324 824 bytes) |
| Setting | may require Settings > Gameplay > Enable Plugins |

## Layout

`SharedMemoryLayout` = generic block (event queue, game version, application state), paths, scoring block (`ScoringInfoV01`, `size_t` stream size, `VehicleScoringInfoV01[104]`, results stream), telemetry block (active vehicles, player index, player-has-vehicle flag, `TelemInfoV01[104]`).

- The structs from `InternalsPlugin.hpp` use `#pragma pack(4)`; `long` is 32-bit, pointers 64-bit.
- The block structs in `SharedMemoryInterface.hpp` are declared after the `pack(pop)`, so they use the default 8-byte alignment: the `size_t` after `ScoringInfoV01` (548 bytes) starts at 552, the vehicle scoring array at 560 inside the block.
- Telemetry and scoring arrays are not in the same order: the player's telemetry slot comes from the telemetry block header; the scoring slot is the one with `mIsPlayer` and the same `mID`.

`python tools/lmu-layout-check.py` compiled the game's header with MSVC and compared 248 offsets and sizes (every field of `TelemWheelV01`, `TelemInfoV01`, `VehicleScoringInfoV01`, `ScoringInfoV01`, and the block offsets): all match. Run it again after game updates that touch the interface.

## How the logger reads it

- **No lock.** The game guards writes with a spinlock in a separate mapping (`LMU_SharedMemoryLockData`) that readers are expected to take. The logger never takes it: if its thread were preempted while holding the lock, the game would wait. It opens `LMU_Data` read-only and copies each record twice; a copy is accepted when both are identical, otherwise it is retried (torn copies are counted).
- **No event waits.** `LMU_Data_HoldEvent`/`LMU_Data_DataEvent` are manual-reset events, but measured in the game `DataEvent` stays signalled all the time (100 % of polls), so waiting on it returns immediately and tells nothing about new data. Resetting it would break other tools. The logger polls instead and detects a new telemetry update by `mElapsedTime` changing.
- **What is recorded:** the player's `TelemInfoV01` (1 888 bytes) on every update, and `ScoringInfoV01` + the player's `VehicleScoringInfoV01` (1 132 bytes) when the scoring time changes. Nothing about other cars.
- **Phases:** no car or `mInRealtime` = 0 (garage monitor) = menu; `mGamePhase` 9, or telemetry not updated for 0.5 s, = paused (a single-player pause keeps `mGamePhase` at 5 and just freezes the data); otherwise driving. While paused the logger polls at 10 Hz instead of every millisecond. A new file starts when the track, session or car changes. Names are compared only up to their terminating NUL: the game leaves changing junk after it in `mTrackName`, which split recordings every second before this was handled.
- **Laps:** split on `mLapNumber`/`mLapStartET` from the telemetry; lap time = next lap's `mLapStartET` - this lap's. Distance along the lap comes from the scoring `mLapDist`, unwrapped across the line and interpolated to every telemetry frame. A lap is complete when it ran from the line to the line and the next lap followed directly (out laps and the lap in progress at the end are not).
- **Map:** world x and z (left-handed, +y up), which gives a non-mirrored top view; whether +z is north depends on the track model.

## Other tools: TinyPedal

TinyPedal (checked at commit 6e8a12a, with its `pyLMUSharedMemory` library at e9b71b6) reads the same interface:

- It opens `LMU_Data` with Python's `mmap` (read-write access) and polls it from a thread every 10 ms while driving (every 0.5 s while the data is frozen).
- In its default "copy access" mode it copies the whole mapping when the `generic.events` flags for scoring or telemetry updates are set and the scoring and telemetry vehicle counts agree; "direct access" reads the live mapping without copying.
- It does **not** wait on `LMU_Data_HoldEvent`/`LMU_Data_DataEvent` and does **not** take `LMU_SharedMemoryLockData`.

So the most widely used LMU overlay polls without events and without the lock, like this logger. The logger is stricter: read-only mapping, only the player's records, and a two-copy consistency check instead of TinyPedal's vehicle-count heuristic.

Using the data events instead of polling was considered: they are manual-reset (waiting would not take signals from other tools), but `DataEvent` is signalled permanently, so it cannot replace polling.

## Anti-cheat (Easy Anti-Cheat)

LMU runs under EAC, which protects the game process: it blocks or flags opening the process for memory access, reading or writing its memory, injecting DLLs, hooks and debuggers. The logger does none of that:

| What the logger does with LMU | Access |
|---|---|
| Lists processes to find `Le Mans Ultimate.exe` | process snapshot (`TH32CS_SNAPPROCESS`); the game is not opened |
| Notices when the game exits | `OpenProcess(SYNCHRONIZE)` only: no memory, query or control rights (S397's own example opens the game with `SYNCHRONIZE \| PROCESS_QUERY_LIMITED_INFORMATION`, i.e. more) |
| Reads telemetry | the official `LMU_Data` mapping, opened read-only (`FILE_MAP_READ`), from our own process |
| Lock and data events | not used by the logger; `tl-dev lmu-probe` opens the events with query access only (no waiting, no signalling) |

No memory of the game process is read or written, nothing is injected, no hooks, no overlay, no input. This is the access pattern of the interface S397 publishes for external tools (TinyPedal, SimHub, CrewChief use the same mapping). EAC's rules are not public, so this cannot be guaranteed, but the logger uses strictly less access than the official example code.

## Measured in the game

`tl-dev lmu-probe --seconds 60` while driving (Aston Martin Vantage AMR LMGT, Monza, December 2026):

| | Rate | Interval median | min | p99 |
|---|---|---|---|---|
| Telemetry | 91.7 /s (100 Hz while driving) | 10.00 ms | 5.45 ms | 10.73 ms |
| Scoring | 4.6 /s (5 Hz while driving) | 200.00 ms | 196 ms | 200.8 ms |

- Events: `LMU_Data_HoldEvent` and `LMU_Data_DataEvent` are manual reset; `DataEvent` was signalled in 100 % of polls.
- Torn telemetry copies: 0 of 5 502.
- `mGamePhase` 5 and `mInRealtime` 1 on track; the game was paused (escape menu) when the probe started: the data froze (5 s gap) with `mGamePhase` still 5, so pause is detected from frozen telemetry.
- A replay reports `mInRealtime` 0 (like the garage monitor): it counts as menu and is not recorded.
- Real driving data compresses about 3.5x (telemetry ~55 KB/s, ~200 MB per hour).

Default polling chosen from this: 7 ms after an update, then every 1 ms (about 4 wake-ups per update). An update can only be missed if two came within 8 ms; the shortest interval seen was 5.45 ms.

## Still to verify in the game

- `mGamePhase` and `mInRealtime` in the garage,
- the map orientation against a real track map,
- logger CPU use while driving.
