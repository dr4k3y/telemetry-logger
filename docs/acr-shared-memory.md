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

## Still to verify

- Menu, pause, replay and results screen: does the physics counter stop? Is the static page cleared when returning to the menu?
- Stage restart: what happens to `distance_traveled` and `current_time`.
