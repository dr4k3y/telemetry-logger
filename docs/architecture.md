# Architecture: games stay independent

Every game lives in its own crate. A change for one game (layout fixes, polling, run detection, channel names) is made in that crate only, so it cannot affect another game.

```text
apps:            tl-logger ──starts──> tl-overlay      tl-viewer       tl-dev (ACR tools)
                     \                    |             /                |
registry:              tl-games  (list of games)   tl-settings           |
                     /     |      \                                      |
game crates:     tl-acr   tl-lmu   ...   <-------------------------------+
                    |      |
shared crates:   tl-capture   tl-analysis   tl-live   tl-format   tl-win
```

## Rules

| Crate kind | May depend on | Must not depend on |
|---|---|---|
| Shared (`tl-win`, `tl-format`, `tl-capture`, `tl-analysis`, `tl-live`) | other shared crates | any game crate |
| Game (`tl-acr`, ...) | shared crates | other game crates |
| Registry (`tl-games`, `tl-settings`) | shared and game crates | apps |
| Apps (`tl-logger`, `tl-viewer`, `tl-overlay`) | shared crates, `tl-games`, `tl-settings` | game crates directly, other apps |

`crates/tl-games/tests/architecture.rs` checks these rules from the `Cargo.toml` files, so `cargo test` fails when they are broken. `tl-dev` is the one exception: it holds ACR diagnostics and uses `tl-acr` directly.

## What a game provides

| Interface | Crate | Used by | Game-specific parts |
|---|---|---|---|
| `tl_capture::GameSource` | game | logger (one pipeline per game) | detecting the game, reading pages, game phase, session metadata, how to wait for new data (`wait_live`: polling by default, an event wait for games that signal data) |
| `tl_analysis::GameDecoder` | game | viewer, overlay (reference runs) | which page has the channels, channel names/units/conversions, timeline, map position (`[east, north]`), splitting into runs (rally stage attempts, circuit laps), finish detection, default channels, which parts of a recording hold finished runs (`trim_plan`, optional: trimming recordings) |
| `tl_live::LiveSource` (optional) | game | overlay | reading a few values live: game phase, session, run time and distance on the same axis as the decoder's `Run::x_dist`, completed runs. ACR and LMU split runs with streaming versions of their decoders' run splitting (`RunTracker`, `LapTracker`), tested to give the same runs |
| entry in `tl_games::GAMES` | registry | all apps | id, name, source and live source constructors, default polling |

Game-neutral helpers for sources live in `tl_capture::process`: `GameProcess` (watch the game or simulator process to notice when it exits), `simulator_pid` and `fnv1a` (session keys).

Per-game settings are stored under `[games.<id>]` in `config.toml`; the viewer remembers ticked channels per game id.

## Overlays

The overlay is its own program (`apps/tl-overlay`), started and stopped by the logger, so it can never stop a recording. The parts:

| Part | Where | Game-neutral |
|---|---|---|
| Live timing, reference runs, delta against the fastest known run (`DeltaTracker`) | `crates/tl-live` | yes, tested without Windows |
| Click-through topmost window, GDI canvas, monitors, edit mode (dragging) | `crates/tl-win/src/overlay.rs` | yes |
| Settings (`[overlays.<name>]`), placement maths | `crates/tl-settings/src/overlay_config.rs` | yes |
| Process control | `apps/tl-logger/src/overlay_process.rs` | yes |
| Widgets (what is drawn), message loop, loading references in the background | `apps/tl-overlay` | yes |
| Settings UI (Overlays tab) | `apps/tl-viewer/src/overlays_tab.rs` | yes |

A new overlay is a widget module in `apps/tl-overlay/src/widgets`, a field in `OverlaysSection` and a section in the Overlays tab; games need no change unless it needs new live values (then extend `LiveSource` with a default).

## Adding a game

1. Create `crates/tl-<game>` with its layout, a `GameSource` and a `GameDecoder` (and a `LiveSource` for the overlay, optional); depend on shared crates only.
2. Add one entry to `GAMES` in `crates/tl-games/src/lib.rs` (`live` returns `None` without a live source).
3. Add the crate to `GAME_CRATES` in `crates/tl-games/tests/architecture.rs`.

Le Mans Ultimate was added this way; the only shared change was `GameDecoder::run_noun` (with a default, so ACR stayed unchanged).

Nothing in `tl-capture`, `tl-analysis`, `tl-live`, `tl-acr`, the logger, the viewer or the overlay needs to change. If the new game needs something the shared crates cannot express, extend the shared interface in a game-neutral way (with a default that keeps existing games unchanged, like `GameSource::wait_live`).
