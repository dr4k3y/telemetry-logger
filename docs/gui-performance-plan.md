# GUI performance plan (viewer)

## Context

The viewer (eframe 0.38 + egui_plot 0.39, glow) does all of its work again on every frame. A frame happens on every mouse move over a plot and on every playback frame. Each frame it:

- **Channel plots:** decimates every ticked channel of every shown run over the visible range (`plots::channel_plot` → `series::decimate`). The cost grows with the number of visible frames: a 4-minute ACR run has about 77 000 frames at about 320 Hz.
- **Time delta:** computes the delta of every run against the reference again (`plots::delta_plot` → `time_delta` / `time_delta_over_time`).
- **Maps:** thins and copies the map tracks again (`map::track_points`, 4 000 + 20 000 points per run). It also scans the whole reference path for the selected corner (`map::highlight_corner`) and lays out a label for every corner on the close-up map.
- **Hidden plots:** draws channel plots that are scrolled out of view.
- **Playback:** repaints at the monitor's refresh rate (`advance_playback` → `request_repaint`), for example 144 Hz.
- **Recordings list:** `files::list` reads every file header on the UI thread (at start, on Refresh, after Trim), so a big folder freezes the window. The list also lays out every row, even rows that are not visible.

**Goal:** the same pictures for much less CPU per frame and no freezes, measured with a headless benchmark that anyone can run again. We measure first, then add caches, then make the structural changes.

**Out of scope, on purpose:**

- **Overlay** (`tl-overlay`, `tl-win` canvas): it redraws only when something changes, at most 10 Hz, on a GDI bitmap of about 300×100 px.
- **Tray:** it does no continuous drawing.

## How the plan is run

1. **Agents.** Each task is one subagent (Haiku 5.5) in its own git worktree, at the effort level given in the table. The prompt is the rules block below, then the task card, then the `devel` SHA. Tasks in the same phase run in parallel, because their files do not overlap.
2. **Review and merge.** Each result is reviewed with the `review-agent-task` skill and merged in ID order. After each merge, the three checks and the bench run on `devel`, one at a time with nothing else running. The bench results go into the Results table. Numbers from agents running in parallel are only a rough guide.

### Rules for every agent (top of each prompt)

```text
Repository: E:\Repos\telemetry_logger (Rust 2024 workspace; apps are Windows-only).
First step: git reset --hard <devel sha>, then create branch perf/<task-id>.
Read docs/architecture.md and docs/gui-performance-plan.md (Context) first.
Do ONLY the task below. The viewer must look and behave the same unless the
card says otherwise. Find code by the function/type names given; if the code
does not match the card (moved, renamed, already done), skip that item and
say so in the report. Do not guess.
Put new tests in a `#[cfg(test)] mod tests` inside the file you change, not in
apps/tl-viewer/src/tests.rs (parallel tasks would clash there).
Comments and docs in English, short plain sentences, British spelling.
Never raise thread priority. Add no new dependencies.
Before and after your change run (from T39 on):
  cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench
Finish with all three, and all must pass:
  cargo fmt --all
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace --locked
Commit on the branch. Report: branch, files changed, items skipped (and why),
test summary, bench numbers before/after.
```

## Task overview

| ID | Title | Effort | After | Parallel with | Files |
|---|---|---|---|---|---|
| **Phase 0: measure** ||||||
| T38 | Headless frame benchmark | high | – | – | `main.rs`, `update.rs`, new `bench.rs` |
| **Phase 1: caches and repaint** ||||||
| T39 | Playback: real-time step, fewer repaints | medium | T38 | T40, T41 | `playback.rs` |
| T40 | Plot line cache (channels, time delta) | high | T38 | T39, T41 | `plots.rs`, `main.rs`, `loading.rs` |
| T41 | Recordings list: lay out visible rows only | medium | T38 | T39, T40 | `panels.rs` |
| **Phase 2: maps and hidden plots** ||||||
| T42 | Maps: tracks thinned once, cheap highlight and labels | medium | T40 | T43 | `map.rs`, `loading.rs` |
| T43 | Skip plots scrolled out of view | high | T40 | T42 | `plots.rs` |
| **Phase 3: off the UI thread** ||||||
| T44 | List the recordings folder in the background | medium | T41, T42, T43 | – | `main.rs`, `loading.rs`, `panels.rs` |
| **Phase 4: only if the bench asks for it** ||||||
| T45 | Min/max pyramid for decimation | high | T44 | – | `tl-analysis/src/series.rs`, `loading.rs`, `plots.rs` |

All viewer paths are under `apps/tl-viewer/src/`.

---

### T38: Headless frame benchmark · effort high

**Files:**

- `main.rs`
- `update.rs`
- new `bench.rs` (`#[cfg(test)] mod bench;` in `main.rs`)

**Steps:**

1. **`main.rs`:** move the body of `eframe::App::ui` into `fn draw(&mut self, ui: &mut egui::Ui)`, and make `ui()` call it. Nothing else changes.
2. **`update.rs`:** add `#[cfg(test)] pub fn idle() -> Self`. Its state is `State::UpToDate`, and it starts no thread and makes no network call.
3. **`main.rs`:** add `#[cfg(test)] fn for_bench(opens: Vec<Open>, channels: Vec<String>) -> Self`. It sets the same fields as `new`, except:
   - `updater: Updater::idle()`,
   - no folder listing,
   - `catalog` taken from the first open's `rec.channels`.
4. **`bench.rs`, `fn synthetic(runs: usize, seconds: f64) -> Open`:** build the `Recording` and `Run` fields by hand, the same way `tests.rs` `run()` and `recording()` do:
   - **Runs:** 320 Hz frames, `runs` runs one after another, each `seconds` long. Every run is finished, with `stage_time = seconds`.
   - **Speed and distance:** speed `20 + 10·sin(t/7)` m/s, times `(1 + 0.01·run)` so that the deltas are not zero. `x_dist` is the running sum of the speed.
   - **Positions:** 50 Hz positions (`pos_t`, `positions`, `run.pos`). Integrate a heading that turns with distance, for example `heading = 1.2·sin(d/150)`, so that `find_corners` finds corners.
   - **Channels:** 6 channels `ch0`..`ch5` (`ValueKind::F32`, group `g0`..`g5`). Use deterministic values such as `sin(t·(k+1))` plus a small integer-hash noise; there is no `rand` crate. Pass them to `Open::new` as `Columns`.
5. **`bench.rs`, one frame:**
   - `RawInput` with `screen_rect` 1400×900, `time: Some(t)`, `predicted_dt: 1/60` and an optional `Event::PointerMoved`.
   - Time `ctx.run_ui(input, |ui| viewer.draw(ui))` plus `ctx.tessellate(out.shapes, out.pixels_per_point)`.
6. **`bench.rs`, scenarios:** 4 runs × 240 s, all 6 channels ticked, map on. Each scenario has 10 warm-up frames, then 120 measured frames with `t += 1/60`.
   - `hover_distance`: distance axis, whole run. The pointer moves 4 px per frame along y = 280 (inside the first channel plot), from x = 400 to the right.
   - `play_time_full`: time axis, `playback.playing = true`, `playback.x = Some(0.0)`, whole run.
   - `play_time_zoom`: as above, plus `zoom_to = Some((0.0, 20.0))` before the warm-up.
7. **Tests:**
   - `#[test] #[ignore] fn frame_bench()` prints `name: mean X ms, p95 Y ms, max Z ms (N frames)` for each scenario. Put the command in the module doc: `cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench`.
   - `#[test] fn frame_bench_smoke()` runs the same scenarios with 1 run × 20 s and 3 frames each. It asserts that `view_x.is_some()` after `hover_distance`, so the plots were drawn. It must finish in a few seconds in a debug build, because CI runs it.
8. **Report:** the baseline numbers, which go into the Results table.

### T39: Playback, real-time step and fewer repaints · effort medium

**Files:** `playback.rs`

**Why:** with `request_repaint_after`, egui sets `stable_dt` to `predicted_dt`, which is the monitor's frame time (egui 0.38, `InputState::begin_pass`). Playback would then run too slowly. The step must therefore come from `InputState::time`.

**Steps:**

1. Add `last_time: Option<f64>` to `Playback`. `toggle_playback` sets it to `None` when playback starts.
2. Add a pure function `fn step_dt(last: Option<f64>, now: f64) -> f64`:
   - `None` gives 0,
   - otherwise `(now - last).clamp(0.0, MAX_STEP_S)`.

   In `advance_playback`, use `step_dt(self.playback.last_time, ctx.input(|i| i.time))` instead of `stable_dt`, then store `now`.
3. Replace `ctx.request_repaint()` with `ctx.request_repaint_after(PLAYBACK_FRAME)`, where `const PLAYBACK_FRAME: Duration = Duration::from_millis(12)`. The doc comment must say:
   - 12 ms is shorter than a 60 Hz frame (16.7 ms) on purpose, so a 60 Hz monitor still gets every frame,
   - faster monitors get about 60 to 80 frames per second instead of their full rate.
4. **Tests:** `step_dt` with `None`, with a normal frame, with a stall (gives `MAX_STEP_S`) and with time going backwards (gives 0).
5. **Manual check (user):**
   - At 1×, 30 s of a run takes 30 s on a stopwatch.
   - Playback is smooth on a 60 Hz monitor.
   - On a monitor faster than 60 Hz, the viewer uses less CPU while playing (Task Manager).

### T40: Plot line cache · effort high

**Files:**

- `plots.rs`
- `main.rs`: add `Hash` to the `XAxis` derives, and a field `lines: plots::LineCache`
- `loading.rs`: in `receive`, clear the cache

**Design, in `plots.rs`:**

```rust
/// Plot lines kept between frames: a line is computed again only when its
/// inputs change, so moving the pointer over the plots reuses every line.
#[derive(Default)]
pub(crate) struct LineCache {
    channels: HashMap<ChannelKey, CachedLine>, // key: path, run index, channel index, axis
    deltas: HashMap<DeltaKey, CachedDelta>,    // key: (ref path, ref run), (path, run), axis
}
// CachedLine: view (lo.to_bits(), hi.to_bits(), buckets), points: Vec<[f64; 2]>, used: bool
// CachedDelta: points: Vec<[f64; 2]>, range: Option<(f32, f32)>, used: bool
impl LineCache {
    fn channel_line(&mut self, key, view, compute: impl FnOnce() -> Vec<[f64; 2]>) -> Vec<[f64; 2]>
    fn delta_line(&mut self, key, compute: impl FnOnce() -> Vec<[f64; 2]>) -> (Vec<[f64; 2]>, Option<(f32, f32)>)
    /// Drop the lines not used since the last call.
    pub(crate) fn end_frame(&mut self)
    /// Forget every line: the open recordings or their decoded values changed.
    pub(crate) fn clear(&mut self)
}
```

**Steps:**

1. **`central`:**
   - After the early return, and before `shown_runs()`: `let mut lines = std::mem::take(&mut self.lines);`.
   - Pass `&mut lines` to `delta_plot` and `channel_plot`.
   - After the scroll area: `lines.end_frame(); self.lines = lines;`.
2. **Building the lines:** `channel_plot` and `delta_plot` build lines from a clone of the cached points with `PlotPoints::new(points)`. A clone of at most a few thousand points is cheap and avoids lifetime problems. The y range of the delta plot comes from the cache.
3. **`loading.rs`, `receive`:** call `self.lines.clear()` if at least one message was handled.
4. **Tests in `plots.rs`:**
   - the compute closure runs once for the same key and view,
   - it runs again when the view changes,
   - it runs again after `clear`,
   - `end_frame` drops entries that were not used.
5. **Bench:** `hover_distance` must drop clearly.
6. **Manual check:**
   - hover values, the cursor, zoom and pan stay linked,
   - corner zoom works,
   - ticking a new channel shows its plot after decoding,
   - "Compare file..." adds lines.

### T41: Recordings list, lay out visible rows only · effort medium

**Files:** `panels.rs` (only `recordings_list`)

**Steps:**

1. Collect the filtered entries first: `let listed: Vec<&FileEntry> = ...`. Keep the "No recordings" message outside the scroll area code.
2. Replace `ScrollArea::show` with `show_rows(ui, row_height, listed.len(), |ui, range| ...)`. Keep `max_height(220.0)` and the `id_salt`.
3. Give each row a fixed height with `row_height = ui.spacing().interact_size.y`, using `ui.allocate_ui_with_layout(vec2(ui.available_width(), row_height), Layout::left_to_right(Align::Center), ...)`. This keeps scrolling exact.
4. Build the per-row tooltip lazily with `on_hover_ui(|ui| { ui.label(format!(...)); })` instead of `on_hover_text(format!(...))`.
5. **Manual check (user)** with a folder of 200 or more recordings:
   - scrolling works,
   - click, "+", and the "Use as overlay reference" context menu work,
   - the game filter works,
   - rows look as before.

### T42: Maps, tracks thinned once, cheap highlight and labels · effort medium

**Files:**

- `map.rs`
- `loading.rs` (`Open`)

**Steps:**

1. **Thin once:**
   - Add a pure function `pub(crate) fn thin(positions: &[[f32; 2]], max_points: usize) -> Vec<PlotPoint>`, using the same `step_by` logic as `track_points`.
   - `Open` gets `pub(crate) tracks: Vec<Tracks>`, one per run (`whole`: `MAP_MAX_POINTS`, `close`: `ZOOM_MAP_MAX_POINTS`), filled in `Open::new`.
   - `map_plot` and `zoom_map_plot` use `PlotPoints::Borrowed(&s.open.tracks[s.run.index].whole)` (or `.close`). If the borrow checker refuses, use `PlotPoints::Owned(clone)`. Either way the tracks are not thinned again on every frame.
   - Remove `track_points`.
2. **Highlight:** `highlight_corner` uses `partition_point` on the sorted `set.path.0`:
   - the first index with `d >= c.start`,
   - the first index with `d > c.end`.

   It slices instead of filtering the whole path. Test that the result is the same as the old filter on a small path, and keep the old filter in the test as the oracle.
3. **Labels:** `zoom_map_plot` draws `corner_text` only for corners whose `apex_pos` lies inside the box it sets (`center ± half`). With no centre, it draws all of them, as today. Add a pure function `fn in_box(p, center, half) -> bool` with a test.
4. **Tests:** `thin` keeps the first point, keeps at most about `max_points` points, and leaves short input unchanged.

### T43: Skip plots scrolled out of view · effort high

**Files:** `plots.rs`

**Steps:**

1. Add this function:

   ```rust
   /// Reserves the space of a plot that is scrolled out of view instead of
   /// drawing it. True if the plot must be drawn.
   fn plot_visible(ui: &mut egui::Ui) -> bool
   ```

   It checks `ui.is_rect_visible` of the rect `(ui.cursor().min, [ui.available_width(), PLOT_HEIGHT])`. When the plot is not visible, it calls `ui.allocate_space` of the same size and returns false.
2. Use it in `central` before `delta_plot` and before each `channel_plot`. A skipped plot gives no `hover` and no `view`.
3. **Why this is safe:** egui_plot reads the x bounds of the link group each time a plot is shown (`Plot::compute_bounds`). A plot that missed a zoom or a reset picks up the current range when it scrolls back into view.
4. **Required headless test, in `plots.rs`:** in `egui::Context::default().run_ui(...)`, the cursor must move down by the same amount after `linked_plot(..).height(PLOT_HEIGHT).show(..)` as after a reserved (skipped) plot. If it does not, use the height the plot really takes.
5. **Manual check (user)** with 10 channels ticked:
   - zoom in, scroll down: the lower plots show the same x range,
   - select a corner while scrolled: every plot is on the corner,
   - double click to reset, then scroll: all plots show the whole run,
   - the playhead is on all plots.

### T44: List the recordings folder in the background · effort medium

**Files:**

- `main.rs`
- `loading.rs`
- `panels.rs`: only the Folder and Refresh buttons

**Steps:**

1. **Message:** add `Msg::Listed { seq: u64, files: Vec<FileEntry> }`.
2. **Starting a listing:**
   - `Viewer` gets `list_seq: u64` and `listing: bool`.
   - Add `fn list_folder(&mut self, ctx: &egui::Context)`. It increments `list_seq`, sets `listing`, and spawns a thread that runs `files::list(&root)` and sends `Listed`, then calls `ctx.request_repaint()`. Ignore the result of `send` with a comment, as in `open_file`.
3. **Callers:** `set_folder` and `refresh_files` take `ctx` and call `list_folder`. Update the callers:
   - in `Viewer::new`, pass `&cc.egui_ctx`,
   - in the `Trimmed` outcome,
   - the Folder and Refresh buttons.
4. **Receiving:** `receive` accepts `Listed` only when `seq == self.list_seq`, so the newest request wins. It then sets `files` and clears `listing`. This message must not clear the line cache from T40: it does not change the plots.
5. **UI:** while `listing` is set, show a spinner and "Listing recordings..." next to Refresh.
6. **Tests:** test the `seq` check as a pure helper.
7. **Manual check:** the viewer opens at once with a big folder, and the list fills in a moment later.

### T45: Min/max pyramid for decimation · effort high (conditional)

**When to do it:** only if, after T44 is merged, the `play_time_full` mean is more than twice the `play_time_zoom` mean. That would mean decimating the whole run still dominates. Otherwise mark the task as "not needed" with the numbers.

**Files:**

- `crates/tl-analysis/src/series.rs`
- `loading.rs`
- `plots.rs`

**Steps:**

1. **`tl_analysis::series::MinMaxPyramid`:**
   - Level 0 holds blocks of 16 samples. Each next level merges pairs of blocks.
   - Each block stores the index of the min and of the max of its finite values, or `u32::MAX` when it has none. On ties the lower index wins, as in `decimate` (strict `<` / `>`).
   - `new(ys)` builds the levels.
   - `decimate(&self, xs, ys, lo, hi, buckets)` uses the same range, the same bucket boundaries (`per = len.div_ceil(buckets)`) and the same end points as `decimate`. Inside each bucket it finds min and max from the largest whole blocks, plus raw scans of the bucket's edges.
2. **Oracle test:** `pyramid.decimate(..) == decimate(..)` for many ranges and bucket counts, on a series with NaNs, ties and spikes, and for short series.
3. **Viewer:**
   - `Open` builds one pyramid per run, over `values[run.frames]`, in `insert`. It drops them in `retain_channels`.
   - `channel_plot` uses them.
4. **Bench:** report `play_time_full` before and after.

---

## Not planned (on purpose)

| Item | Why not |
|---|---|
| Overlay and tray | Already cheap (see Context). |
| Corner times table virtualisation | About 60 rows. With `show_rows` the Grid column widths would jump. |
| `shown_runs()` called several times per frame | Only a few small allocations. |
| Caching `group_channels` | About 150 short strings per frame. |
| Corner detection on the UI thread | Runs once per reference change and takes a few ms. |
| `read_game` in `open_file` | One header read per click. |
| Switching to wgpu, upgrading egui | Out of scope. |

## Results (filled in by the reviewer on `devel` after each merge)

| Scenario | 0.4.0 (T38) | T40 | T42 | T43 | T45 |
|---|---|---|---|---|---|
| hover_distance mean / p95 ms | 12.30 / 13.19 | 6.99 / 7.94 | 7.88 / 9.97 | 7.58 / 9.82 | |
| play_time_full mean / p95 ms | 7.48 / 8.07 | 6.32 / 7.21 | 7.38 / 9.26 | 6.83 / 8.56 | |
| play_time_zoom mean / p95 ms | 3.99 / 4.87 | 2.67 / 3.33 | 3.09 / 4.15 | 2.97 / 4.03 | |

**T44** does not change the drawing; after its merge: hover 7.65 / 9.76, play full 7.26 / 9.28, play zoom 2.90 / 3.99.

**T45** was done (its condition held: play full 7.26 > 2 × 2.90 ms) on branch `perf/T45`, but it is **not merged, kept for later**. Measured run by run against `devel` (T44), it gives no gain beyond the noise: play full 7.74 / 7.12 / 6.98 ms against 7.59 / 7.50 / 6.60 ms, hover and play zoom the same. Decimation is no longer the main cost; the rest of a frame is egui drawing and tessellation. The pyramid may still help with much longer runs, where the plain scan grows with the run length.

Each column is the median of 3 runs. The machine was busier for T42 and T43: the T40 state measured again next to them gave hover 7.7 / 10.0, play full 7.6 / 9.7, play zoom 3.2 / 4.3. Compared run by run with the state before them, T42 is within the noise (slightly faster on play zoom) and T43 makes play full about 0.8 ms faster.

## Verification

**After every task**, the same checks as `.github/workflows/ci.yml`:

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `cargo test --workspace --locked`

**After every merge into `devel`:** `cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench`, with nothing else running. Fill in the Results table. No scenario may get slower.

**End to end, by the user on real hardware:**

1. Open 3 to 5 recordings of one stage and tick 6 or more channels.
2. Check that hover, the cursor values, linked zoom and pan, corner select, the arrow keys and playback (1×, 4×) look and behave as in 0.4.0.
3. Compare the CPU use of tl-viewer in Task Manager with 0.4.0, while hovering and while playing.
4. A folder with 200 or more recordings opens without freezing.
