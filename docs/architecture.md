# Architecture: games stay independent

Every game lives in its own crate. A change for one game (layout fixes, polling, run detection, channel names) is made in that crate only, so it cannot affect another game.

```text
apps:            tl-logger           tl-viewer            tl-dev (ACR tools)
                     \                   /                    |
registry:              tl-games  (list of games)              |
                     /     |      \                           |
game crates:     tl-acr   tl-lmu   ...   <--------------------+
                    |      |
shared crates:   tl-capture   tl-analysis   tl-format   tl-win
```

## Rules

| Crate kind | May depend on | Must not depend on |
|---|---|---|
| Shared (`tl-win`, `tl-format`, `tl-capture`, `tl-analysis`) | other shared crates | any game crate |
| Game (`tl-acr`, ...) | shared crates | other game crates |
| Registry (`tl-games`) | shared and game crates | apps |
| Apps (`tl-logger`, `tl-viewer`) | shared crates, `tl-games` | game crates directly |

`crates/tl-games/tests/architecture.rs` checks these rules from the `Cargo.toml` files, so `cargo test` fails when they are broken. `tl-dev` is the one exception: it holds ACR diagnostics and uses `tl-acr` directly.

## What a game provides

| Interface | Crate | Used by | Game-specific parts |
|---|---|---|---|
| `tl_capture::GameSource` | game | logger (one pipeline per game) | detecting the game, reading pages, game phase, session metadata, how to wait for new data (`wait_live`: polling by default, an event wait for games that signal data) |
| `tl_analysis::GameDecoder` | game | viewer | which page has the channels, channel names/units/conversions, timeline, map position (`[east, north]`), splitting into runs (rally stage attempts, circuit laps), finish detection, default channels |
| entry in `tl_games::GAMES` | registry | both | id, name, source constructor, default polling |

Game-neutral helpers for sources live in `tl_capture::process`: `GameProcess` (watch the game or simulator process to notice when it exits), `simulator_pid` and `fnv1a` (session keys).

Per-game settings are stored under `[games.<id>]` in `config.toml`; the viewer remembers ticked channels per game id.

## Adding a game

1. Create `crates/tl-<game>` with its layout, a `GameSource` and a `GameDecoder`; depend on shared crates only.
2. Add one entry to `GAMES` in `crates/tl-games/src/lib.rs`.
3. Add the crate to `GAME_CRATES` in `crates/tl-games/tests/architecture.rs`.

Le Mans Ultimate was added this way; the only shared change was `GameDecoder::run_noun` (with a default, so ACR stayed unchanged).

Nothing in `tl-capture`, `tl-analysis`, `tl-acr`, the logger or the viewer needs to change. If the new game needs something the shared crates cannot express, extend the shared interface in a game-neutral way (with a default that keeps existing games unchanged, like `GameSource::wait_live`).
