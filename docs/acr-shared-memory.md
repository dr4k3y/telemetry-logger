# Assetto Corsa Rally: shared memory

Probing notes. ACR has no official documentation, so everything below was measured with `tl-dev` on a specific game build and has to be re-checked after game updates.

## Game build

| Field | Value |
|---|---|
| Steam app id | 3917090 |
| buildid probed | 26756580 (2026-12-02) |
| Process | `acr.exe` |

## Mappings

`Local\acpmf_physics` (800 B), `Local\acpmf_graphics` (1588 B), `Local\acpmf_static` (820 B), ACC 1.8 layout (`#pragma pack(4)`, `wchar_t` strings). The names are shared with AC1 and ACC, so the game is identified by its process.

## Update rates (`tl-dev probe`, 60 s on Greece Loutraki, Skoda Fabia RS Rally2)

| Page | Rate | Interval (µs) min / median / p99 / max | Notes |
|---|---|---|---|
| physics | 329 /s (333 Hz nominal) | 585 / 3096 / 5267 / 9904 | `packetId` +1 per step; with 0.5 ms polling 0.24 % of steps were missed (delta 2) |
| graphics | 94 /s | 4718 / 10574 / 13014 / 30061 | one update per rendered frame (follows the game's FPS) |

- No torn copies were observed in 25 000 reads; a page copy costs ~0.7 µs.
- Physics is mostly periodic (3 ms) but occasionally arrives in bursts after a hitch (gaps up to ~10 ms followed by steps < 1 ms apart). Fixed-period polling therefore always misses a few steps; the faster the polling, the fewer.

## Graphics page: mostly empty

Only these fields are populated while driving:

- `packet_id`
- `current_time` (string, e.g. `"00:40.525"`); **`i_current_time` stays 0**
- `distance_traveled` (metres)
- `car_coordinates[0]` (world x, y, z of the player)

**`status` stays 0 (`AC_OFF`) even while driving**, so it cannot be used to detect driving. The logger treats "stage loaded (static page not empty) + physics counter advancing" as driving instead.

## Physics page

Populated: `packet_id`, `gas`, `fuel`, `gear`, `rpms`, `steer_angle`, `speed_kmh`, `velocity`, `acc_g`, `wheel_slip`, `wheel_load`, `wheels_pressure`, `wheel_angular_speed`, `tyre_core_temperature`, `suspension_travel`, `heading`, `pitch`, `roll`, `air_temp`, `road_temp`, `local_angular_vel`, `final_ff`, `brake_temp`, `clutch`, `tyre_contact_point/normal/heading`, `brake_bias`, `local_velocity`, `current_max_rpm`, `mz`, `fx`, `fy`, `slip_ratio`, `slip_angle`, `tyre_temp` (duplicate of core temperature), `water_temp`, `pad_life`, `disc_life`, `ignition_on`, `is_engine_running`, `slip_vibrations`, `g_vibrations`.

All zero in the snapshots: `tyre_wear`, `tyre_dirty_level`, `camber_rad`, `drs`, `tc`, `cg_height`, `car_damage`, `number_of_tyres_out`, `pit_limiter_on`, `abs`, KERS/ERS fields, `ride_height`, `turbo_boost`, `ballast`, `air_density`, `performance_meter`, `engine_brake`, `tyre_temp_i/m/o`, `is_ai_controlled`, P2P fields, `tc_in_action`, `abs_in_action`, `suspension_damage`, `brake_pressure`, brake compounds, `starter_engine_on`, `kerb_vibration`, `abs_vibrations`.
Not conclusive: `brake` was 0 in both snapshots (driver not braking at that moment).

Units and quirks:

- Temperatures are Kelvin (`air_temp` 306.44 K = 33.3 °C). `water_temp` started at ~244 K (−29 °C) at the start of the stage and warmed up to ~352 K.
- `pad_life` = 1.6e-5 and `disc_life` = 3.2e-5 (unknown scale).
- `wheels_pressure` ~29.2 (psi).

## Static page

Populated: `car_model`, `track`, `player_name`, `track_spline_length` (e.g. 10773.6 m). `sm_version` and `ac_version` are empty.

## Game states (`tl-dev probe --seconds 180`: drive, pause, resume, restart, back to menu)

| State | Physics counter | Graphics counter | Static page | Physics content |
|---|---|---|---|---|
| Start line (before the start) | ~333 /s | ~90 /s | stage loaded | real values, `current_time` 00:00.000 |
| Driving | ~333 /s | ~95 /s (frame rate) | stage loaded | real values |
| Pause (ESC menu) | **~620 /s** | stopped | stage loaded | **all zeros** (0 K temperatures, gear 0) |
| Stage restart | resets (large negative jump) | resets | unchanged | `current_time` and `distance_traveled` start over |
| Main menu | stopped | stopped | **all zeros** | zeros |

How the logger uses this (`tl-acr` source):

- menu = static page empty; recording stops after `menu_grace_s`,
- pause = stage loaded but `air_temp`, `water_temp` and `tyre_core_temperature[0]` are all 0; nothing is recorded and polling slows to 10 Hz; recording stops after `idle_timeout_s`,
- driving = stage loaded and physics filled; a restart keeps the same file (the viewer splits runs on the time/distance reset).

## Finish line

Crossing the finish line stops `current_time` at the stage time while the game keeps publishing graphics frames (and `distance_traveled` keeps growing while the car rolls on); on Greece Elatia - Zeli the clock stood at 06:07.961 for the remaining 25 s of the recording. A restart or exit happens with the clock still running, and a pause stops the graphics frames. The viewer therefore marks a run as finished when the clock stood still for at least 2 s while graphics frames kept coming; the stage length is the distance at the moment the clock stopped (11 649 m for Elatia - Zeli, `track_spline_length` 12 218 m).

## Polling cost and losses (logger recording while driving, 28 s each)

| Poll period | Logger CPU (one core) | Missed physics steps |
|---|---|---|
| 1 ms | 0.99 % | 2.5 % |
| 0.5 ms (default) | 1.14 % | 0.96 % |

Physics steps are not evenly spaced: observed intervals cluster around 1.5, 3.0 and 4.5 ms, and some steps come less than 1 ms apart, so any polling misses a few. A timer requested for 0.5 ms actually wakes after ~0.6-1.2 ms (the shortest gap between captured steps was 0.52 ms at 0.5 ms polling and 1.03 ms at 1 ms).

### Publish timeline (`tl-dev trace`, 30 s of driving)

9952 physics steps, none skipped by the game. Intervals: min 0.11 ms, median 3.0 ms, p99 4.8 ms, max 9.3 ms; 0.1 % below 0.5 ms, 1.9 % below 1 ms, 3.1 % below 1.5 ms. Short intervals follow a normal or long one (mean 3.2 ms before), i.e. a late step is followed by a catch-up step.

Replaying the trace against polling schedules (timer overshoot modelled as +0.1-0.7 ms; relative results hold for overshoot models from +0.05-0.3 to +0.3-1.2 ms):

| Schedule | Missed steps | Wake-ups / s |
|---|---|---|
| fixed 0.5 ms | 0.25 % | 1110 |
| fixed 1 ms | 0.96 % | 715 |
| 1 ms after a new step, then 0.5 ms | 0.26 % | 927 |
| **1.5 ms after a new step, then 0.25 ms** (default) | 0.13 % | 902 |
| 1.25 ms after a new step, then 0.25 ms | 0.13 % | 1028 |

The logger therefore sleeps `poll_after_frame_us` (1500) after seeing a new step and `poll_period_us` (250) otherwise. Checking whether `acr.exe` is alive must be cheap: a process-list snapshot every second cost ~0.7 % of a core, a `SYNCHRONIZE` handle costs nothing measurable.

## Compression (`tl-dev codec-bench`, 36 s of driving)

| Encoding | Physics | Graphics | Speed |
|---|---|---|---|
| XOR rows + zstd 1 (format v1) | 2.6x | 83x | 329 MB/s |
| XOR + byte columns + zstd 1 (format v2) | 3.3x | 128x | 361 MB/s |
| XOR + byte columns + zstd 3 / 6 | 3.3x | 129x / 131x | 218 / 95 MB/s |

Physics floats change on every step, so ~3.3x is close to the lossless limit: about 80 KB/s, roughly 290 MB per hour of driving.

### zstd level (format v2, 7 min of driving, physics 110 MB raw)

| Level | Physics stored | vs level 1 | Speed | CPU while driving (~0.26 MB/s raw) |
|---|---|---|---|---|
| 1 (default) | 32.7 MB | - | 490 MB/s | ~0.05 % of a core |
| 3 | 32.3 MB | -1 % | 314 MB/s | ~0.1 % |
| 6 | 31.8 MB | -2.5 % | 133 MB/s | ~0.2 % |
| 9 | 31.8 MB | -2.7 % | 99 MB/s | ~0.3 % |
| 19 | 31.0 MB | -5 % | 14 MB/s | ~2 % |

Higher levels are not worth it while recording; level 1 stays the default.

## Still to verify

- Replay and the results screen at the end of a stage.
- Missed steps and CPU of the adaptive schedule measured on the real game (thread priority is deliberately not raised).
