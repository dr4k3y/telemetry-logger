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
- **No event waits.** `LMU_Data_HoldEvent`/`LMU_Data_DataEvent` signal new data. If they are auto-reset events, every waiter takes signals away from other tools (SimHub, overlays), so the logger polls instead and detects a new telemetry update by `mElapsedTime` changing. `tl-dev lmu-probe` reports the event type without waiting on the events.
- **What is recorded:** the player's `TelemInfoV01` (1 888 bytes) on every update, and `ScoringInfoV01` + the player's `VehicleScoringInfoV01` (1 132 bytes) when the scoring time changes. Nothing about other cars.
- **Phases:** no car or `mInRealtime` = 0 (garage monitor) = menu; `mGamePhase` 9 = paused; otherwise driving. A new file starts when the track, session or car changes.
- **Laps:** split on `mLapNumber`/`mLapStartET` from the telemetry; lap time = next lap's `mLapStartET` - this lap's. Distance along the lap comes from the scoring `mLapDist`, unwrapped across the line and interpolated to every telemetry frame. A lap is complete when it ran from the line to the line and the next lap followed directly (out laps and the lap in progress at the end are not).
- **Map:** world x and z (left-handed, +y up), which gives a non-mirrored top view; whether +z is north depends on the track model.

## Still to verify in the game

Run `tl-dev lmu-probe --seconds 60` while driving (and once in the garage and paused) and record the results here:

- telemetry and scoring update rates and interval distribution (the default polling, 2 ms after an update then every 1 ms, misses nothing up to ~500 Hz; tune `[games.lmu]` once the rate is known),
- whether the data events are manual or auto reset, and whether waiting on them would be safe,
- torn copies (how often the game writes while we copy),
- `mGamePhase` and `mInRealtime` in the garage, on track, paused, in replays,
- the map orientation against a real track map,
- logger CPU use while driving.
