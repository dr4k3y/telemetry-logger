# Architecture: games stay independent

Every game lives in its own crate. A change for one game (layout fixes, polling, run detection, channel names) is made in that crate only, so it cannot affect another game.

```text
apps:            tl-logger ──starts──> tl-overlay      tl-viewer       tl-dev (game tools)
                     \                    |             /                |
registry:              tl-games  (list of games)   tl-settings           |
                     /     |      \                                      |
game crates:     tl-acr   tl-lmu   ...   <-------------------------------+
                    |      |
shared crates:   tl-capture   tl-analysis   tl-live   tl-widgets   tl-format   tl-win
```

## Rules

| Crate kind | May depend on | Must not depend on |
|---|---|---|
| Shared (`tl-win`, `tl-format`, `tl-capture`, `tl-analysis`, `tl-live`, `tl-widgets`) | other shared crates | any game crate |
| Game (`tl-acr`, ...) | shared crates | other game crates |
| Registry (`tl-games`, `tl-settings`) | shared and game crates | apps |
| Apps (`tl-logger`, `tl-viewer`, `tl-overlay`) | shared crates, `tl-games`, `tl-settings` | game crates directly, other apps |

`crates/tl-games/tests/architecture.rs` checks these rules from the `Cargo.toml` files, so `cargo test` fails when they are broken. `tl-dev` is the one exception: it holds ACR and LMU diagnostics and uses `tl-acr` and `tl-lmu` directly.

## What a game provides

| Interface | Crate | Used by | Game-specific parts |
|---|---|---|---|
| `tl_capture::GameSource` | game | logger (one pipeline per game) | detecting the game, reading pages, game phase, session metadata, how to wait for new data (`wait_live`: polling by default, an event wait for games that signal data) |
| `tl_analysis::GameDecoder` | game | viewer, overlay (reference runs, widget channels) | which page has the channels, channel names/units/conversions, timeline, map position (`[east, north]`), splitting into runs (rally stage attempts, circuit laps), finish detection, default channels, which parts of a recording hold finished runs (`trim_plan`, optional: trimming recordings), the channels a widget may use (`live_channels`, optional) and the game name of each common channel (`common_channel`, optional) |
| `tl_live::LiveSource` (optional) | game | overlay | reading a few values live: game phase, session, run time and distance on the same axis as the decoder's `Run::x_dist`, completed runs, the car name (`LiveSource::car`, used to look up the steering lock), and the raw bytes of one page for widgets (`read_page`, optional). ACR and LMU split runs with streaming versions of their decoders' run splitting (`RunTracker`, `LapTracker`), tested to give the same runs |
| entry in `tl_games::GAMES` | registry | all apps | id, name, source and live source constructors, default polling |

Game-neutral helpers for sources live in `tl_capture::process`: `GameProcess` (watch the game or simulator process to notice when it exits), `simulator_pid` and `fnv1a` (session keys).

Per-game settings are stored under `[games.<id>]` in `config.toml`; the viewer remembers ticked channels per game id.

## Overlays

The overlay is its own program (`apps/tl-overlay`), started and stopped by the logger, so it can never stop a recording. It shows the built-in time delta and any number of custom widgets. Each shown widget has its own click-through window (`apps/tl-overlay/src/slots.rs`), so widgets are placed and sized one by one. A widget is a panel: a background with a few elements inside it. The user guide is [docs/overlay-widgets.md](overlay-widgets.md).

The parts:

| Part | Where | Game-neutral |
|---|---|---|
| Live timing, reference runs, delta against the fastest known run (`DeltaTracker`), channel values for widgets (`LiveValues`) | `crates/tl-live` | yes, tested without Windows |
| Widget model (`widget.rs`), formulas (`expr.rs`, `compile.rs`), display list builder (`build.rs`), formatting (`format.rs`), sample values (`sample.rs`), templates (`templates.rs`) | `crates/tl-widgets` | yes, pure: no Windows code |
| Click-through topmost window, GDI canvas, monitors, edit mode (dragging) | `crates/tl-win/src/overlay/` (`mod.rs`, `window.rs`, `canvas.rs`, `monitors.rs`) | yes |
| Settings (`[overlays.delta]`, `[[overlays.widgets]]`), placement maths | `crates/tl-settings/src/overlay_config.rs` | yes |
| Process control | `apps/tl-logger/src/overlay_process.rs` | yes |
| Message loop, one slot per shown widget, GDI executor (`widgets/mod.rs::paint_list`), delta widget, loading references in the background | `apps/tl-overlay` | yes |
| Overlays tab (widget list, "Position and look") | `apps/tl-viewer/src/overlays_tab.rs` | yes |
| Overlay editor (its own viewer window) | `apps/tl-viewer/src/overlay_editor/` | yes |
| egui executor, used by the editor and the Settings thumbnail | `apps/tl-viewer/src/widget_preview.rs` | yes |

### Data path

```text
LiveSource::read_page(page, buf)          raw bytes of one page, per game (only pages a widget needs)
        │
        ▼
tl_live::LiveValues                       decoded channels, computed channels (formulas), graph history,
        │  implements tl_widgets::Values  timing values
        ▼
tl_widgets::build(widget, values, ...)    pure; values are rounded to what can be seen
        │
        ▼
DisplayList (Rect, Text, Polyline, Circle)  equal to the last list: no redraw
        │
        ├──> GDI executor: apps/tl-overlay/src/widgets/mod.rs::paint_list (overlay)
        └──> egui executor: apps/tl-viewer/src/widget_preview.rs (viewer)
```

`LiveValues` reads only the pages that enabled widgets of the running game need, and decodes only the channels they bind. Each widget has its own redraw rate (5 to 30 Hz).

### Settings

- `[overlays.delta]` holds the time delta.
- `[[overlays.steering_locks]]` holds the lock-to-lock steering rotation per car (`game`, `car`, `degrees`), used when the game does not publish it.
- `[[overlays.widgets]]` holds one custom widget: the widget model from `tl-widgets` (flattened), its placement and its opacity. `CustomWidgetConfig` in `crates/tl-settings/src/overlay_config.rs` is that type.
- `WidgetId` names an overlay: `Delta` or `Custom(id)`. `save_widget_placement` saves the placement of one widget and leaves the others alone.

Old files with only `[overlays.delta]` load unchanged.

### Viewer

The Overlays tab lists the widgets (enable, edit, duplicate, export, delete), has "New widget..." (empty or from a template) and "Import...", and holds "Position and look" for the selected widget. The overlay editor (`apps/tl-viewer/src/overlay_editor/`) is a separate window, opened with "Edit...". It edits one widget at a time and saves it to the settings file, then tells the overlay to reload.

### Adding a widget or an element kind

- A new widget needs no code. It is built in the editor.
- A new element kind is more work: add an `ElementKind` variant in `crates/tl-widgets/src/widget.rs`, its builder in `crates/tl-widgets/src/build.rs`, and its properties in `apps/tl-viewer/src/overlay_editor/properties.rs` (plus the palette entry in `overlay_editor/model.rs`). Both executors only draw `DrawOp`s, so they need no change unless a new kind of drawing operation is needed.
- A game supports widgets by implementing `GameDecoder::live_channels` (the channels a widget can use), `GameDecoder::common_channel` (the game's name for each common channel) and `LiveSource::read_page` (copy the latest consistent bytes of one page). All three have defaults, so a game without them only has no widget channels.

## Adding a game

1. Create `crates/tl-<game>` with its layout, a `GameSource` and a `GameDecoder` (and a `LiveSource` for the overlay, optional); depend on shared crates only.
2. Add one entry to `GAMES` in `crates/tl-games/src/lib.rs` (`live` returns `None` without a live source).
3. Add the crate to `GAME_CRATES` in `crates/tl-games/tests/architecture.rs`.

Le Mans Ultimate was added this way; the only shared change was `GameDecoder::run_noun` (with a default, so ACR stayed unchanged).

Nothing in `tl-capture`, `tl-analysis`, `tl-live`, `tl-widgets`, `tl-acr`, the logger, the viewer or the overlay needs to change. If the new game needs something the shared crates cannot express, extend the shared interface in a game-neutral way (with a default that keeps existing games unchanged, like `GameSource::wait_live`).
