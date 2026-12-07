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
| `tl_analysis::GameDecoder` | game | viewer (recordings panel, reference runs), overlay (widget channels) | which page has the channels, channel names/units/conversions, timeline, map position (`[east, north]`), splitting into runs (rally stage attempts, circuit laps), finish detection, default channels, which parts of a recording hold finished runs (`trim_plan`, optional: trimming recordings), the channels a widget may use (`live_channels`, optional), the game name of each common channel (`common_channel`, optional), the run summary of a recording (`summarize`, optional: the default opens the whole file, a game should read only the pages it needs), the car classes in display order (`car_classes`, optional, empty by default) and the version of run splitting and finish rules (`runs_version`: bump it when they change, so cached summaries are made again) |
| `tl_live::LiveSource` (optional) | game | overlay | reading a few values live: game phase, session, run time and distance on the same axis as the decoder's `Run::x_dist`, completed runs, the car name (`LiveSource::car`, used to look up the steering lock), and the raw bytes of one page for widgets (`read_page`, optional). ACR and LMU split runs with streaming versions of their decoders' run splitting (`RunTracker`, `LapTracker`), tested to give the same runs |
| entry in `tl_games::GAMES` | registry | all apps | id, name, source and live source constructors, default polling |

Game-neutral helpers for sources live in `tl_capture::process`: `GameProcess` (watch the game or simulator process to notice when it exits), `simulator_pid` and `fnv1a` (session keys).

Per-game settings are stored under `[games.<id>]` in `config.toml`; the viewer remembers ticked channels per game id.

## Capture

The logger's recording path is in `crates/tl-capture`. The sampler thread (`sampler.rs`) copies game pages into frame blocks (`block.rs`) and never waits for the writer:

- Frame blocks come from a bounded pool (`Pool` in `sampler.rs`). Blocks are made when a recording starts, not up front, and are recycled, so a recording does not allocate per frame.
- Each send to the writer is a `try_send`. Events, and the Begin and End of a recording, wait in a small outbox queue and are sent at the next flush. Begin and End are never dropped. When the writer is behind, frames and extra events are dropped and counted, and the count is reported in the status.
- `Capture::set_output` never waits for the writer. If its queue is full, the newest settings are kept and sent on the next `set_output` or `status` call, and apply from the next recording on.
- Each recording folder is chosen by `output::game_folder(id)` (`ACR`, `LMU`) when `per_game_subfolders` is on.

## Overlays

The overlay is its own program (`apps/tl-overlay`), started and stopped by the logger, so it can never stop a recording. It shows the built-in time delta and any number of custom widgets. Each shown widget has its own click-through window (`apps/tl-overlay/src/slots.rs`), so widgets are placed and sized one by one. A widget is a panel: a background with a few elements inside it. The user guide is [docs/overlay-widgets.md](overlay-widgets.md).

The parts:

| Part | Where | Game-neutral |
|---|---|---|
| Live timing, reference runs, delta against the fastest known run (`DeltaTracker`), channel values for widgets (`LiveValues`) | `crates/tl-live` | yes, tested without Windows |
| Widget model (`widget.rs`), formulas (`expr/`: `ast.rs`, `lex.rs`, `parse.rs`; `compile.rs`), shared computed-channel evaluation and graph histories (`eval.rs`), delta widget as a display list (`delta.rs`: `DeltaLook`, `DeltaValues`, `RefSource`; `DeltaTracker` returns `DeltaValues`), display list builder (`build.rs`), formatting (`format.rs`), sample values (`sample.rs`), templates (`templates.rs`), data colours (`palette.rs`) | `crates/tl-widgets` | yes, pure: no Windows code |
| Click-through topmost window, GDI canvas, monitors, edit mode (dragging) | `crates/tl-win/src/overlay/` (`mod.rs`, `window.rs`, `canvas.rs`, `monitors.rs`) | yes |
| Settings (`[overlays.delta]`, `[[overlays.widgets]]`; widget list methods on `OverlaysSection`: `add_widget`, `duplicate_widget`, `delete_widget`, `merge_widget`, ...) | `crates/tl-settings/src/overlay_config.rs` | yes |
| Placement maths (design units to pixels, monitor fractions to positions) | `crates/tl-settings/src/overlay_config/placement.rs` | yes |
| Process control | `apps/tl-logger/src/overlay_process.rs` | yes |
| Message loop, one slot per shown widget, GDI executor (`widgets/mod.rs::paint_list`), delta widget, loading references in the background | `apps/tl-overlay` (`app.rs`; `app/live.rs` and `app/widgets_state.rs` hold the rest of the `App` methods) | yes |
| Overlays tab (widget list, "Position and look") | `apps/tl-viewer/src/overlays_tab/` (`list.rs`, `placement.rs`, `delta.rs`, `steering.rs`, `thumbnail.rs`) | yes |
| Overlay editor (its own viewer window) | `apps/tl-viewer/src/overlay_editor/` (`preview/` for the recording preview, `recording_values.rs` for recorded values) | yes |
| Viewer look: theme and shared components (see [Viewer look](#viewer-look)) | `apps/tl-viewer/src/theme.rs`, `apps/tl-viewer/src/ui_common.rs` | yes |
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

`LiveValues` reads only the pages that enabled widgets of the running game need, and decodes only the channels they bind. Each widget has its own redraw rate (5 to 30 Hz). The overlay runs a full tick only on its timer or when woken (`apps/tl-overlay/src/app.rs`); other window messages only collect what the windows need.

Every source of widget values implements `tl_widgets::Values`: `LiveValues` and `WidgetValues` (`tl-live`), `SampleValues` (`tl-widgets`, for templates and previews) and `RecordingValues` (viewer). They share the rules in `tl_widgets::eval`, so computed channels and graph histories agree everywhere.

### Settings

- `[overlays.delta]` holds the time delta. `DeltaOverlay` flattens `tl_widgets::delta::DeltaLook`, so its keys stay at the top level; `ReferenceMode` is `tl_widgets::delta::RefSource`.
- `[[overlays.steering_locks]]` holds the lock-to-lock steering rotation per car (`game`, `car`, `degrees`), used when the game does not publish it.
- `[[overlays.widgets]]` holds one custom widget: the widget model from `tl-widgets` (flattened), its placement and its opacity. `CustomWidgetConfig` in `crates/tl-settings/src/overlay_config.rs` is that type.
- `WidgetId` names an overlay: `Delta` or `Custom(id)`. `save_widget_placement` saves the placement of one widget and leaves the others alone.

Old files with only `[overlays.delta]` load unchanged.

### Viewer

The Overlays tab (`apps/tl-viewer/src/overlays_tab/`) lists the widgets (enable, edit, duplicate, export, delete), has "New widget..." (empty or from a template) and "Import...", and holds "Position and look" for the selected widget. The overlay editor (`apps/tl-viewer/src/overlay_editor/`) is a separate window, opened with "Edit...". It edits one widget at a time and saves it to the settings file, then tells the overlay to reload. Its element properties are one function per element kind (`properties.rs`), and its recorded-value preview is in `preview/` (a loader thread and the drawing).

The file listing (`apps/tl-viewer/src/files.rs`) always includes the output root, as well as the game subfolders. It feeds the recordings panel. Trimming includes the root only when `per_game_subfolders` is off, because the logger saves there in that case.

## Viewer look

The viewer is always dark. `theme::apply` (`apps/tl-viewer/src/theme.rs`) runs once at start-up, after the Segoe UI fonts, and sets the visuals, spacing and text sizes. The editor viewport shares the same context, so it gets the theme too.

- **Chrome colours** (accent, panels, windows, buttons, messages, editor canvas) are constants in `theme.rs`. They are not used for data.
- **Spacing scale:** `S` (4), `M` (8), `L` (12) and `XL` (24).
- **Fonts:** Segoe UI (regular and bold) goes first in the proportional family when it is installed. The egui defaults stay as the fallback.
- **Icons:** the egui-phosphor "regular" font is the last proportional fallback. Code uses the names in `theme::icons` (such as `icons::PLAY`), not glyphs.

`apps/tl-viewer/src/ui_common.rs` holds the components the windows share:

- `section`, `collapsing`, `form_grid` with `row`;
- `segmented`, which takes a closure that adds options with `Segments::option`;
- `AppButton`, made by `primary_button`, `danger_button`, `icon_button` or `icon_text_button`, with `ButtonSize::Row` inside rows;
- `confirm_inline` (the caller keeps the "waiting for an answer" state), `empty_state`, `status_spinner` and `Message` (an info or an error line).

**The colour rule:** chrome colours come from `theme`. Data colours come from `tl_widgets::palette` and are shared with the overlay. Data colours are the run colours, gain and loss, best, unfinished, and the overlay background and text. Never mix the two, even when the values are equal, so that a change to one never changes the other.

The main window and the overlay editor window have no Windows frame. `apps/tl-viewer/src/title_bar.rs` draws their title bar in the theme (title, drag to move, double click to maximise, minimise, maximise and close buttons) and resizes them from the edges; the content is inset by the resize band, so no button reaches into it. The close button asks the window to close, so the editor's unsaved-changes question still comes up.

The tray icon colours (`apps/tl-logger/src/tray/`, `icons.rs`) copy the palette and theme values by hand, because `tl-logger` does not depend on `tl-widgets` or the viewer.

## Viewer recordings panel

The recordings panel (`apps/tl-viewer/src/recordings_panel.rs`) is the left side of the viewer. It has two views:

- **Last sessions:** recordings, newest first, without file names. A row shows the stage or track, car, class, date and best time. The tooltip shows the file name, the path and the number of finished runs. A click opens the file with all runs ticked. "+" adds it to the comparison, for the same stage only.
- **Leaderboard:** choose a stage (ACR) or track (LMU), and optionally one car or one class. One row per car: its best finished run (ACR) or complete lap (LMU) over all recordings. A click opens the file with only that run or lap ticked.

When the panel is narrow, the low-priority columns are hidden. The tooltip still shows everything. The models behind the lists (track lists, leaderboard rows, session rows) are pure functions in `apps/tl-viewer/src/leaderboard.rs`.

### Summary worker

`apps/tl-viewer/src/summaries.rs` reads the run summaries on one thread (`SummaryWorker`). The thread runs at default priority and is never raised, so the game wins any contention.

- The thread blocks while there is no work.
- Each folder listing is a job with a sequence number. A newer listing cancels the older job before its next file.
- Cached summaries are sent at once. Missing ones are read newest file first, with `tl_games::summarize_recording`.
- The worker waits while a recording is opening (`loading.rs` pauses it).

### Summary cache

The cache is `%LOCALAPPDATA%\telemetry_logger\viewer-summaries.json` (`tl_settings::data_dir()`). A cached summary is fresh while its file path, size, modification time and the game's `runs_version` all match. Any change makes the summary be read again. A cache file with another format version is ignored.

The cache is saved every 10 results and at the end of each job. Cached entries of a listed folder whose files are gone are removed. Other folders stay.

### Car class

New recordings write a `class` header entry (`tl_format::meta::CLASS`) when the class is known: ACR from the car name, LMU from the player's scoring frames. Older files lack it. When the header value is not one of the game's `car_classes()`, the summary works the class out instead: ACR from the car name, LMU from the scoring frames.

The ACR class table is `crates/tl-acr/src/cars.rs`:

- `CLASSES`: the classes in display order.
- `RULES`: words that must all be in the car name. The first matching rule wins, so put specific rules first.
- `CLASS_WORDS`: class words that may appear in a car name on their own.

To add an ACR car, run `tl-dev info <file>` on one of its recordings to see the real `car` value. Then add a `RULES` entry with lowercase ASCII words that identify it, and add the car to [docs/acr-cars.md](acr-cars.md). The LMU classes are normalised in `crates/tl-lmu/src/classes.rs`. The LMU car list is [docs/lmu-cars.md](lmu-cars.md).

## Adding a game

### Adding a widget or an element kind

- A new widget needs no code. It is built in the editor.
- A new element kind is more work: add an `ElementKind` variant in `crates/tl-widgets/src/widget.rs`, its builder in `crates/tl-widgets/src/build.rs`, and its properties in `apps/tl-viewer/src/overlay_editor/properties.rs` (plus the palette entry in `overlay_editor/model.rs`). Both executors only draw `DrawOp`s, so they need no change unless a new kind of drawing operation is needed.
- A game supports widgets by implementing `GameDecoder::live_channels` (the channels a widget can use), `GameDecoder::common_channel` (the game's name for each common channel) and `LiveSource::read_page` (copy the latest consistent bytes of one page). All three have defaults, so a game without them only has no widget channels.

## Adding a game

1. Create `crates/tl-<game>` with its layout, a `GameSource` and a `GameDecoder` (and a `LiveSource` for the overlay, optional); depend on shared crates only. In `GameDecoder::open`, use `tl_analysis::open_checked` (open and check the game and layout) and `tl_analysis::scan_pages` (read the chunks in file order, preload the channel page, collect events, and hand the frames of the extra pages you name to a callback), as ACR and LMU do. Split runs with `tl_analysis::series::split_at`. Override `summarize` (reading only the pages it needs; `tl_analysis::header_class` reads the class the logger wrote) and `car_classes` if the game has classes.
2. Add one entry to `GAMES` in `crates/tl-games/src/lib.rs` (`live` returns `None` without a live source).
3. Add the crate to `GAME_CRATES` in `crates/tl-games/tests/architecture.rs`.

Le Mans Ultimate was added this way; the only shared change was `GameDecoder::run_noun` (with a default, so ACR stayed unchanged).

Nothing in `tl-capture`, `tl-analysis`, `tl-live`, `tl-widgets`, `tl-acr`, the logger, the viewer or the overlay needs to change. If the new game needs something the shared crates cannot express, extend the shared interface in a game-neutral way (with a default that keeps existing games unchanged, like `GameSource::wait_live`).

## Tests

- Unit test modules longer than about 150 lines live in `<module>/tests.rs` next to their module.
- Shared test helpers sit behind a `test-util` feature, enabled from the dev-dependencies of the crates that use them:
  - `tl_format::test_util`: `Header::test(pages, meta)` and `temp_dir(name)`.
  - `tl_widgets::test_util`: widget and source builders.
- `tl-live` has one fake `LiveSource` (`src/test_util.rs`). `tl-games/tests/common_channels.rs` checks the live and common channels of every game.
- Viewer test helpers (headless frames, summaries, file entries, a seeded viewer) are in `apps/tl-viewer/src/tests/util.rs`. The frame bench is `apps/tl-viewer/src/tests/bench.rs`: `cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench`.
