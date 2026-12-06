# Cleanup plan (T66–T89)

A plan for cleaning up the whole workspace on the `overlay-creator` branch: safety, resource leaks, performance and modularity. It also fixes the corner buttons in the viewer. Line numbers are left out on purpose; tasks refer to functions and types.

## Context

The `overlay-creator` branch added about 15 000 lines (tl-widgets, `LiveValues`, the overlay editor, the multi-window overlay). Three read-only audits found:

- **Safety and leaks:** no memory-unsafety and no handle leaks, but data from a recording can force huge allocations, the log files grow while a program runs, and a few `send` calls can block the sampler or the tray.
- **Modularity:** three copies of the computed-channel and history logic, widget-list editing spread over three viewer files, and very large files (`overlays_tab.rs`, `overlay_editor/preview.rs`, `tl-live/src/values.rs`).
- **Performance:** the overlay runs a full tick on every window message, the overlay editor repaints at 20 Hz while idle, and graphs draw up to 1800 points into a few hundred pixels.

The corner buttons in `apps/tl-viewer/src/corners.rs::corner_bar` use `◀` and `▶`. The default egui 0.38 fonts have no such glyphs, so they show as boxes. T66 paints the triangles instead.

## How the plan is run

- Every commit goes to `overlay-creator`. Never commit or merge into `devel` or `main`.
- **Every task is done by its own subagent** (Agent tool, `isolation: "worktree"`), with the model and effort from the "Agent" column. The worktree must start at the current `overlay-creator` head: the first step of the agent is `git reset --hard <sha>`. Tasks in the same wave run in parallel.
- **Subagents do not commit.** The main session reviews each result with the `review-agent-task` skill (against `overlay-creator` instead of `devel`), applies the diff and commits it as one commit per task (`T67: ...`). Findings go back to the same agent (SendMessage).
- After each wave with performance tasks (2 and 4), run the frame bench: `cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench`. No scenario may get slower.

### Rules for every agent (paste at the top of each task prompt)

```text
Repository: E:\Repos\telemetry_logger (Rust 2024 workspace; apps are Windows-only).
You work in your own git worktree. First run: git reset --hard <sha given below>.
Read docs/architecture.md and docs/cleanup-plan.md (Context and your task card).
Do ONLY your task. Do not change behaviour unless the card says so.
If the code does not match the card (moved, renamed, already done), skip that
item and say so in your report. Do not guess.
Comments and docs in English, short plain sentences, British spelling.
Every `unsafe` block keeps an accurate `// SAFETY:` comment.
Never raise thread priority. Add no new dependencies.
Do NOT commit. Leave the changes in the worktree.
Finish with all three, and all must pass:
  cargo fmt --all
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace --locked
Report: files changed, items skipped (and why), test summary.
```

### Model and effort choice

| Agent | Used for |
|---|---|
| `opus` · high | unsafe Win32 code, threads in the hot path, the shared core used in three places |
| `sonnet` · high | non-trivial logic or UI with a real risk of regressions |
| `sonnet` · medium | well-described local changes with tests |
| `haiku` · medium/low | mechanical: moving code, small fixes, docs |

## Task overview

| ID | Title | Agent | Wave | Files |
|---|---|---|---|---|
| T66 | Painted corner arrows | haiku · medium | 1 | `tl-viewer/src/corners.rs` |
| T67 | No huge allocations from file data | sonnet · medium | 1 | `tl-analysis/src/corners.rs`, `tl-format/src/reader.rs` |
| T68 | tl-win robustness | opus · high | 1 | `tl-win/src/{ui,process}.rs`, `tl-win/src/overlay/{window,canvas}.rs` |
| T69 | Bounded log files | sonnet · medium | 1 | `tl-settings/src/applog.rs`, `tl-overlay/src/app.rs` (log lines only) |
| T70 | tl-capture never blocks | opus · high | 1 | `tl-capture/src/{sampler,capture}.rs` |
| T71 | Overlay reference cache | sonnet · medium | 1 | `tl-overlay/src/reference.rs` |
| T72 | Overlay loop ticks only on timer or wake | opus · high | 2 | `tl-overlay/src/app.rs`, `tl-overlay/src/widgets/delta.rs` |
| T73 | Graph decimation, shared label text | sonnet · high | 2 | `tl-widgets/src/build.rs`, callers |
| T74 | Cached alpha mask in `Canvas::finish` | sonnet · high | 2 | `tl-win/src/overlay/canvas.rs` |
| T75 | Idle viewer repaints less | sonnet · medium | 2 | `overlay_editor/mod.rs`, `overlays_tab.rs` |
| T76 | Small per-frame allocations in the viewer | haiku · medium | 2 | `corners.rs`, `widget_preview.rs`, `plots.rs` |
| T77 | Mechanical splits: expr, values tests, compile | haiku · medium | 2 | `tl-widgets/src/{expr,compile}.rs`, `tl-live/src/values.rs` |
| T78 | One evaluation core `tl_widgets::eval` | opus · high | 3 | `tl-widgets/src/{eval,sample,lib}.rs`, `tl-live/src/values.rs`, `overlay_editor/preview.rs` |
| T79 | Delta display list in tl-widgets | sonnet · high | 3 | `tl-overlay/src/widgets/delta.rs`, `tl-widgets/src/delta.rs`, `overlays_tab.rs` |
| T80 | Widget-list editing on `OverlaysSection` | sonnet · high | 3 | `tl-settings/src/overlay_config.rs`, `overlay_editor/model.rs`, `settings.rs`, `overlays_tab.rs`, `tl-overlay/src/app.rs` |
| T81 | Shared path helpers | sonnet · medium | 3 | `tl-capture/src/output.rs`, `tl-games`, viewer `files.rs`, `loading.rs`, `preview.rs`, `settings.rs` |
| T82 | Shared decoder skeleton for ACR and LMU | sonnet · high | 3 | `tl-analysis`, `tl-acr/src/analysis.rs`, `tl-lmu/src/analysis.rs` |
| T83 | Faster recording and sample values | sonnet · high | 4 | `tl-widgets/src/sample.rs`, `overlay_editor/preview.rs` |
| T84 | Split the overlay `App` | sonnet · high | 4 | `tl-overlay/src/app.rs` and new modules |
| T85 | Game-specific leftovers, dead code | haiku · medium | 4 | `overlays_tab.rs`, `settings.rs`, `widget_preview.rs`, `docs/architecture.md`, `tl-lmu/src/channels.rs` |
| T86 | Split `overlays_tab.rs` | sonnet · medium | 5 | `overlays_tab*` |
| T87 | Split `overlay_editor/preview.rs` | sonnet · medium | 5 | `overlay_editor/preview*` |
| T88 | Long viewer functions, `ui_common.rs` | sonnet · medium | 5 | `properties.rs`, `plots.rs`, `settings.rs`, `overlay_editor/mod.rs` |
| T89 | Docs and results | haiku · low | 6 | `docs/architecture.md`, this file |

T78 and T79 both add a module line to `tl-widgets/src/lib.rs`: apply T79 after T78 is committed.

## Task cards

### T66 Painted corner arrows (behaviour change: looks)
- In `corners.rs` add `arrow_button(ui, enabled, left) -> egui::Response`: a `Button::new("")` with a square min size of `ui.spacing().interact_size.y`, then a filled triangle painted with `Shape::convex_polygon` in `ui.style().interact(&response).fg_stroke.color` (the disabled look comes from `add_enabled`).
- Put the point maths in a pure `triangle_points(rect, left) -> [Pos2; 3]` and unit-test it (left points left, inside the rect, centred).
- Use it for the previous and next buttons in `corner_bar`; keep the hover texts. Update the doc comment of `corner_bar`.

### T67 No huge allocations from file data (behaviour change: bad data is rejected)
- `tl_analysis::corners::resample`: return `None` when `dn - d0` is not finite or above `MAX_RUN_M` (100 km); compute the count with checked maths and cap it.
- `tl_format::reader::read_payload`: reject a zstd chunk whose header `raw_len` differs from the content size in its zstd frame, before allocating. (A fixed ratio such as 64x is not usable: repetitive data compresses over 2000x.)
- Tests: a run with one huge distance sample, and a chunk header with a large `raw_len` and a tiny payload.

### T68 tl-win robustness
- `ui.rs`, `Waker::wake`: when `PostThreadMessageW` fails, set `pending` back to `false`.
- `overlay/window.rs`, `register_class`: do not keep a failed registration (atom 0); later calls try again.
- `process.rs`, `find_process`: wrap the snapshot handle in `OwnedHandle` right after the `INVALID_HANDLE_VALUE` check.
- `overlay/canvas.rs`:
  - `fill_rect`: use `GetStockObject(DC_BRUSH)` with `SetDCBrushColor` instead of creating a brush per call; use `saturating_add` for `x + w` and `y + h`.
  - `text`: reuse a UTF-16 buffer kept in `Canvas`.
  - Font cache: at most 16 fonts; deselect a font before `DeleteObject` when it is evicted.

### T69 Bounded log files (behaviour change)
- `applog.rs`: `AppLog` counts the bytes it writes and rotates the file in `line()` once it passes `MAX_LEN`, as `open()` does.
- `tl-overlay/src/app.rs`: errors logged on every tick (`cannot draw: ...`, `cannot start a timer`) are logged only when the text differs from the last one logged; a success clears the last one.
- Tests for the rotation in `line()`.

### T70 tl-capture never blocks (behaviour change)
- `sampler.rs`, `send_event`: use `try_send`. Keep events that did not fit in a small pending queue and send them at the next flush; count and log events dropped when that queue is full.
- `capture.rs`, `Capture::set_output`: use `try_send`; keep the latest settings and retry at the next call or tick, so the tray UI thread never waits on the writer.
- Create the `FrameBlock` pool at the first `begin()` or attach instead of in `Capture::start`, and free it when the game is detached.
- Keep the module docs in `lib.rs` true.

### T71 Overlay reference cache (behaviour change: memory)
- `reference.rs`, `Cache::fastest_in`: drop entries whose paths are no longer in the folder listing.
- Cache the header info (stage) per (path, length, modified time) so headers are not read again at every request.
- Tests for both.

### T72 Overlay loop ticks only on timer or wake
- `app.rs`, `run`: on `LoopEvent::Dispatched` only collect window events and invalidate slots; run the full tick (poll the game, build lists, draw) only on `Timer` or `Wake`. Edit-mode dragging must still redraw at once.
- Do not build the delta frame when it cannot be drawn yet (`since_drawn < redraw_every_s` with unchanged size and position).
- Remove the doubled `self.follower.is_active()` check.

### T73 Graph decimation, shared label text
- `build.rs`, `graph`: reduce the history to at most one min/max pair per pixel column of the graph; keep the points buffer between builds.
- Store label text in `DrawOp::Text` as `Arc<str>` (or `Cow<'static, str>`) so static labels are not copied every tick. Update the executors (`tl-overlay/src/widgets/mod.rs`, `tl-viewer/src/widget_preview.rs`).
- Tests: a decimated graph keeps the minimum and maximum of each column.

### T74 Cached alpha mask in `Canvas::finish`
- Compute the per-pixel corner and opacity mask once per (size, radius, opacity); reuse it until one of them changes. The output pixels must stay the same: add a test comparing old and new results.

### T75 Idle viewer repaints less
- `overlay_editor/mod.rs`, `Session::frame`: call `request_repaint_after` only while sample data is shown or playback runs. Run `tidy()`, `dirty()` and `title()` only after a change.
- `overlays_tab.rs`, `thumbnail`: rebuild `custom_list` only when `last_t` moves; build `thumb_slots` once per frame.

### T76 Small per-frame allocations in the viewer
- `corners.rs`, `update_corners`: compare the cache key without cloning the path.
- `widget_preview.rs`, `paint_list`: check the fonts once, not on every call.
- `plots.rs`: key the line cache by the open recording's index instead of a cloned `PathBuf`.

### T77 Mechanical splits (move only)
- `tl-widgets/src/expr.rs` → `expr/{mod,ast,lex,parse,tests}.rs`.
- `tl-live/src/values.rs` tests → `values/tests.rs`.
- `tl-widgets/src/compile.rs`, `compile`: split into name checks, parsing, and ordering with cycle detection. No change in results or error texts.

### T78 One evaluation core `tl_widgets::eval`
- New module with a single `MAX_HISTORY` and `MIN_HISTORY`, `history_len(seconds, hz)`, `graph_histories(&Widget)`, `eval_in_order(order, leaf_fn, out)` and `Source::channel_name(game, common)`.
- Use it in `tl_widgets::sample::SampleValues`, `overlay_editor/preview.rs::RecordingValues` (incl. `leaf_channel_name`, `resolve_leaf`) and `tl_live::values::LiveValues`. Remove the three copies.
- Values must not change: the existing tests stay and pass.

### T79 Delta display list in tl-widgets
- Move the pure part of `tl-overlay/src/widgets/delta.rs` (`frame`, `display_list_into`) to `tl_widgets::delta`, with a small look struct (tl-widgets must not depend on tl-settings).
- The overlay uses it; the Overlays tab thumbnail uses it instead of the stand-in `delta_sample_list`.

### T80 Widget-list editing on `OverlaysSection`
- Move `merge_widget`, `write_widget` (`model.rs`), `merge_reloaded` (`settings.rs`), `add_widget`, `duplicate_widget`, `delete_widget`, `apply_saved_placements` (`overlays_tab.rs`) and the "next free id" rule (written twice) into `OverlaysSection` methods, plus `save_widget(path, &Widget)` next to `save_widget_placement`.
- Add `Placement::monitor_index(count)`; use it in `overlays_tab.rs::effective_monitor` and `tl-overlay/src/app.rs::monitor_at`.
- Move the placement maths (`place`, `fractions`, `unit_px`, `size_px`) to `overlay_config/placement.rs`.
- Saved TOML must stay the same.

### T81 Shared path helpers (behaviour change: one bug fix)
- One `tl_capture::output::game_folder(id)` used by `game_dir`, `tl_games::find_recordings` and the viewer's `files.rs::root_and_game`.
- Make `tl_games::game_of` public (or have `open_recording` return the game); use it in `preview.rs::open_for_preview` and `loading.rs`.
- One recordings-folder helper in `files.rs` instead of three.
- First write a test showing that `find_recordings` ignores `per_game_subfolders = false`. If it does, fix it; if not, skip and report.

### T82 Shared decoder skeleton for ACR and LMU
- First check whether T18 of `docs/refactoring-plan.md` already did this; if so, skip.
- Add `tl_analysis::scan_pages(reader, page_ids, per_page_callback)` for the shared open, `check_game`, scan, preload and chunk loop, and use it in both `analysis.rs` files.

### T83 Faster recording and sample values
- On the shared core from T78: resolve each leaf to a column index once in `set_widget`; evaluate the computed channels once per distinct frame; when the cursor moves forward by whole steps, shift the histories and fill only the new tail.
- Tests: results equal a full rebuild.

### T84 Split the overlay `App` (move only)
- `live.rs`: follower, loader, values, needs, channels, car, `poll_game`, `ensure_needs`, `refresh_steering_lock`.
- `widgets_state.rs`: delta, custom, output, steering locks, `reload_settings`.
- `render` → `update_values()` and `paint_slots()`.

### T85 Game-specific leftovers, dead code
- `overlays_tab.rs`: the default game of a new steering-lock row and the help text come from `GAMES` (games with no `SteeringLock` common channel), not a hard-coded `"acr"`.
- `settings.rs`, `TRIM_HELP`: list the games with `game_folder_names()`.
- `widget_preview.rs`: remove the dead `list_size` and its `#[allow(dead_code)]`.
- `docs/architecture.md` and the architecture test comment: tl-dev depends on tl-lmu too.
- `tl-lmu/src/channels.rs`, `telemetry_channels`: a static table instead of a long function, same output (test it).

### T86 Split `overlays_tab.rs` (move only)
- `overlays_tab/{mod,list,thumbnail,placement,delta,steering}.rs`, grouped as named in each file. Split `thumbnail` into drag handling and painting.

### T87 Split `overlay_editor/preview.rs` (move only)
- `overlay_editor/recording_values.rs`: `RecordingValues`, `nearest_frame`, history helpers.
- `overlay_editor/preview/loader.rs`: `Msg`, `Opened`, `open_for_preview`, background-thread polling.
- What stays in `preview.rs` is the egui part.

### T88 Long viewer functions, `ui_common.rs`
- `properties.rs::show`: one function per element kind.
- `plots.rs::central`: key handling, per-plot loop, drag-and-drop finish.
- `settings.rs::output_section` and `contents`; `overlay_editor/mod.rs::top_bar`.
- New `ui_common.rs` with the shared `ERROR` colour and `Message` enum (now in `settings.rs` and `overlay_editor/mod.rs`).

### T89 Docs and results
- `docs/architecture.md`: new modules (`tl_widgets::{eval,delta}`, `overlay_config/placement.rs`, the split files).
- Fill in the Results table below.

## Not planned (on purpose)

| Item | Why |
|---|---|
| Several pages per recording in the editor preview | A feature, not a cleanup (size L) |
| Longer ACR polling period | Measured and documented trade-off (`tl-acr/src/source.rs`, `DEFAULT_POLLING`) |

## Verification

- After each commit: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`. The number of tests must not go down.
- After waves 2 and 4: the frame bench (see above), with no slower scenario.
- By hand:
  - Viewer: the corner arrows show as triangles, greyed out at the ends of the list; the Left and Right keys still work.
  - Overlay editor and Overlays tab: lower idle CPU in Task Manager than before.
  - Overlay in a game (ACR, LMU): delta and graphs draw; dragging in edit mode is smooth.
  - Logger: changing the output folder never freezes the tray.

## Results

| Task | Commit | Notes |
|---|---|---|
| T66 | 1479d9b | Disabled arrows use the weak text colour (painted shapes are not faded by `add_enabled`) |
| T67 | 23ec405 | `read_payload` checks the zstd frame content size instead of a fixed ratio (repetitive data compresses over 2000x) |
| T68 | ff2849c | Font cache evicts the oldest font; no Cargo changes needed |
| T69 | fd2e26d | Reviewer: the draw error is cleared only when no slot failed in the tick |
| T70 | a2f0b55 | Begin/End also go through the non-blocking outbox (never dropped); new output settings may reach the writer only after the next Begin if the queue is full |
| T71 | 25465ad | – |
| T72 | e53d283 | Window events wake the loop, so edit-mode drags still redraw at once; `Slot::too_soon` added in `slots.rs` |
| T73 | 8671919 | `Arc<str>` labels skipped: needs `delta.rs`, `widget.rs` and serde `rc`; point buffers reused through a small per-thread pool |
| T74 | b2ce6d0 | Corner squares only instead of a cached mask; bit-identical to the old algorithm (test) |
| T75 | 9ec972b | Idle frames skip the draft comparisons; `title()` was not per frame |
| T76 | 4832e6f | `plots.rs` keys kept: indices are not safe after recordings are trimmed |
| T77 | 6cd3bbc | Move only; test count unchanged |

Frame bench after wave 2 (mean / p95 ms): hover_distance 6.71/7.68 → 6.60/8.50, play_time_full 6.12/7.74 → 5.79/6.49, play_time_zoom 2.62/3.30 → 2.53/3.31 (within noise; the wave targets the overlay and idle editor, which the bench does not cover).
| T78 | 21f1004 | `eval` also holds `History`, `history_of`, `history_time`, `computed_value`, `Source::find_channel`; `history_len` takes `hz` (three users run at different rates) |
| T79 | 4bb3ed1 | `DeltaLook`/`DeltaValues` in tl-widgets; `delta_layout` re-exported from tl-settings; thumbnail now shows the real delta (corner radius 8 units, was 6) |
| T80 | dbc6bd4 | `normalise` moved to tl-settings (re-exported in `model.rs`); `write_widget` was in `overlay_editor/mod.rs`; `monitor_at` keeps its signature |
| T81 | d1dd4ea | Bug was real. User decision: the viewer list always includes the root; trim includes it only with `per_game_subfolders = false` (warning text follows) |
| T82 | 379d5ee | T18 had done `check_game`/`page_id`/`Preloader` only. Reviewer: `scan_pages` reads only the main and `extra_pages` (it first decompressed every page) |
| T83 | 5c356f4 | The history shift runs only on whole-step moves; playback moves by any `dt`, so it mostly gains from resolved columns and once-per-point computed channels |
| T84 | d76937d | `impl App` blocks in `app/live.rs` and `app/widgets_state.rs` (no sub-struct); `app.rs` 846 → 610 lines |
| T85 | 8951c94 | Reviewer: the LMU snapshot test normalises CRLF (`core.autocrlf`) |
| T86 | 76f6de5 | `thumbnail` split into layout, `handle_pointer` and `paint` with a small `Geometry` struct |
| T87 | 2c8cbd1 | `preview.rs` → `preview/{mod,loader}.rs`; `RecordingValues` → `recording_values.rs` |
| T88 | ee59238 | Settings errors now use the editor's red (0xff7070, was `LIGHT_RED`); `computed.rs` and `preview` still have their own `ERROR` |

Frame bench after waves 4 and 5 (mean / p95 ms): hover_distance 6.46/7.30, play_time_full 5.74/6.64, play_time_zoom 2.59/3.15. No scenario is slower than before wave 2.
| T89 | see git log | Docs: `architecture.md` updated for T66–T88; reviewer added the decoder skeleton to "Adding a game" |
