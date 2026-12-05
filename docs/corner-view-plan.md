# Corner-by-corner view in the viewer

A feature plan: pick corner 3 of a run and every plot and the close-up map zoom to that corner. It works for rally stages (ACR) and circuit laps (LMU). The plan is split into tasks for agents (Haiku 5.5), with the effort level each one needs.

Line numbers are left out on purpose: tasks refer to functions and types.

## Design

- **Detection:** from the track geometry, game-neutral, in `tl-analysis`. The curvature of the driven line (map positions `[east, north]`) along the run distance. No game crate changes.
- **Reference run:** corners are found on the run the time delta is measured against (`plots::delta_reference`: the fastest finished shown run, else the first shown run). The close-up map centres on the same run. Corners are given in run distance (`Run::x_dist`). Other runs, also from other recordings of the same stage, line up with it by distance, like the time delta.
- **Circuits:** LMU laps count `x_dist` from the line, so corner 1 is the first corner after the line.
- **Time axis:** a corner's distance range becomes a time range of the reference run (`series::time_at_distance`).
- **Zoom:** a one-shot `set_plot_bounds_x` on every linked plot in the same frame, plus a repaint. This is the same pattern as the existing `reset_view`. The close-up map follows `view_x` by itself.
- **Cache:** corners are kept in `Viewer` under the key (recording path, reference run index) and found again only when the reference changes. A new reference clears the selected corner.
- **UI:** a corner selector with ◀/▶ and the arrow keys, markers on the plots and maps, and a corner times table.

## Rules for every agent (paste at the top of each task prompt)

```text
Repository: E:\Repos\telemetry_logger (Rust 2024 workspace; apps are Windows-only).
First step: git reset --hard <devel sha given in the prompt>, then create a
branch named feature/<task-id>. Read docs/architecture.md and
docs/corner-view-plan.md (Design section) first.
Do ONLY the task below. Do not change behaviour outside the task.
If the code does not match the description (moved, renamed, already done),
skip that item and say so in your report. Do not guess.
Comments and docs in English, short plain sentences, matching the surrounding
style (British spelling: colour, centred). Every `unsafe` block keeps an accurate
`// SAFETY:` comment.
Never raise thread priority. Add no new dependencies.
Finish with all three, and all must pass:
  cargo fmt --all
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace --locked
Commit your work on the branch. Report: branch, files changed, items skipped
(and why), test summary.
```

## Task overview

| ID | Title | Effort | After | Parallel with |
|---|---|---|---|---|
| T32 | tl-analysis: corner detection and tests | high | – | – |
| T33 | tl-dev: `corners` command | low | T32 | T34 |
| T33b | Tune the constants on real recordings (not an agent task) | – | T33 | – |
| T34 | Viewer: corner state, zoom, selector, keyboard | high | T32 | T33 |
| T35 | Viewer: corner markers on plots and maps | medium | T34 | T36 |
| T36 | Viewer: corner times table | medium | T34 | T35 |
| T37 | README | low | T35, T36 | – |

---

### T32: Corner detection in tl-analysis · effort high

**Files:** `crates/tl-analysis/src/corners.rs` (new), `crates/tl-analysis/src/lib.rs` (module and re-exports).

API (exactly these names):

```rust
pub enum Turn { Left, Right }            // Debug, Clone, Copy, PartialEq, Eq
pub struct Corner {                       // Debug, Clone, PartialEq
    pub number: usize,                    // 1-based, in driving order
    pub turn: Turn,
    pub angle_deg: f64,                   // heading change through the corner, > 0
    pub entry: f64, pub apex: f64, pub exit: f64, // run distance (Run::x_dist axis), m
    pub start: f64, pub end: f64,         // corner segment: zoom range and corner time
    pub apex_pos: [f64; 2],               // map position [east, north] of the apex
}
pub fn find_corners(dist: &[f64], pos: &[[f32; 2]]) -> Vec<Corner>;
pub fn run_path(rec: &Recording, run: &Run) -> (Vec<f64>, Vec<[f32; 2]>);
pub fn run_corners(rec: &Recording, run: &Run) -> Vec<Corner>; // run_path + find_corners
pub fn segment_time(x_dist: &[f64], x_time: &[f64], start: f64, end: f64) -> Option<f64>;
```

1. `run_path`: for every position sample `gi` in `run.pos`, take the run frame nearest to `rec.pos_t[gi]` (`series::nearest_index` on `rec.frame_t[run.frames]`) and its `run.x_dist`. Return (distance, position) pairs. Skip non-finite values.
2. `find_corners`:
   - Resample the path every `RESAMPLE_STEP_M = 2.0` m of `dist`, interpolating east and north linearly. Skip samples where the distance does not grow.
   - Heading `atan2(dn, de)`, unwrapped, smoothed with a centred moving average over `SMOOTH_M = 10.0` m.
   - Curvature = d(heading)/ds, smoothed the same way. Positive means a left turn (north up, east right).
   - A curve zone is a run of samples with `|k| >= MIN_CURVATURE = 1.0 / 300.0`. Zones of the same sign with a gap under `MERGE_GAP_M = 20.0` merge. Zones of opposite sign stay separate, so a chicane gives 2 corners.
   - Keep zones whose heading change is at least `MIN_ANGLE_DEG = 30.0`.
   - `entry` and `exit` are the zone bounds. `apex` is the point of greatest |k|.
   - `start = entry - LEAD_M (100.0)` and `end = exit + TRAIL_M (50.0)`, clamped to the path. When two neighbours overlap, both get the boundary `(prev.exit + next.entry) / 2`.
   - Number the corners 1..n.
   - Empty input, a single point or a path that does not move give an empty list and never panic.
3. `segment_time`: `time_at_distance(end) - time_at_distance(start)`. `None` if either end lies outside the distance driven.
4. Module doc and constant docs: what each constant does, and that the values are tuned on ACR stages and LMU circuits.

**Tests (synthetic paths, sampled every 1 m):**

- A straight gives no corner.
- A 200 m straight, a 90° left arc with R = 50 m and a 200 m straight give 1 corner: Left, angle 90 ± 10, entry ≈ 200 ± 15, exit ≈ 278 ± 15.
- A 180° right hairpin gives Right, about 180°.
- An S-bend (left, then right) gives 2 corners in order, numbered 1 and 2, with `end(1) <= start(2)`.
- A gentle 15° bend with R = 1000 m gives no corner.
- The 90° case with deterministic noise of ±0.3 m still gives 1 corner.
- A closed stadium loop (2 × 180°) gives 2 corners.
- Degenerate input (empty, 1 point, all points the same) gives no corner.
- `segment_time` gives the right value inside the distance driven and `None` past the end.

### T33: `tl-dev corners <file> [--run N]` · effort low

**Files:** `apps/tl-dev/src/main.rs` (subcommand `Corners`), `apps/tl-dev/src/recording.rs` (function `corners`).

- Open the recording with `tl_games::open_recording(path, &[])`, the same way `recording::runs` does.
- Without `--run`, use the fastest finished run (`tl_analysis::fastest_finished`), else the first one. `--run` is 1-based, like the viewer's run names.
- Print one row per corner: number, `L`/`R`, angle, entry, apex, exit, start, end (m, no decimals) and the corner time from `segment_time` (s, 2 decimals).
- After the table, print the number of corners and the run length.
- No tests beyond compiling; clippy must pass.

### T33b: Tune the constants (not an agent task)

- Run `cargo run -p tl-dev -- corners <file>` on several ACR recordings (different stages) and LMU recordings (different circuits).
- Check the number and order of corners against the map: chicanes, hairpins, long sweepers and fast kinks.
- If needed, adjust the constants in `corners.rs` and the tests in a separate commit.

### T34: Viewer: corner state, zoom, selector, keyboard · effort high

**Files:** `apps/tl-viewer/src/corners.rs` (new), `main.rs` (fields, `mod`, call in `ui`), `plots.rs` (zoom in `central` and `finish_plot`), `panels.rs` (only the axis change in `top_bar`), `tests.rs`.

1. New fields in `Viewer`:
   - `corners: Option<CornerSet>`, where `CornerSet { key: (PathBuf, usize), list: Arc<[Corner]>, path: Arc<(Vec<f64>, Vec<[f32; 2]>)> }`. `path` is the result of `run_path`, kept for the maps in T35.
   - `selected_corner: Option<usize>`.
   - `zoom_to: Option<(f64, f64)>`.
2. `Viewer::update_corners()`, called at the start of `ui()` after `receive`:
   - Find the reference run with `delta_reference(&self.shown_runs())`.
   - If its key differs from the cached one, find the corners again with `tl_analysis::run_path` and `find_corners`, and set `selected_corner = None`.
   - With no run shown, set `corners = None`.
3. Pure helpers, tested in `tests.rs`:
   - `corner_x_range(c, reference_run, axis) -> Option<(f64, f64)>`: Distance gives `(start, end)`. Time gives the `time_at_distance` values of the reference run.
   - `step_corner(selected, len, forward) -> Option<usize>`: from `None`, forward gives the first corner and back gives the last. It stops at both ends.
4. `Viewer::select_corner(Option<usize>)`:
   - `Some` sets `selected_corner` and `zoom_to = corner_x_range(...)`.
   - `None` clears the selection and sets `reset_view = true`. T36 uses this function too.
5. `corner_bar(ui)`: one row at the top of `central()`, above the plots `ScrollArea`.
   - Contents: `Corner:`, ◀, a ComboBox (`Whole run`, then `T3  L 85°`, ...), ▶, and `n corners` in weak text.
   - Without corners, show `No corners found`.
   - Hover text: corners are found on the reference run (the fastest finished one).
6. Keyboard: in `central()`, when egui does not want keyboard input (check the method name in egui 0.38, e.g. `egui_wants_keyboard_input`), ArrowLeft and ArrowRight call `step_corner` and `select_corner`. This keeps the channel filter field working.
7. Zoom:
   - `central()` takes `zoom_to` (`std::mem::take`, like `reset`) and requests a repaint.
   - `finish_plot` gets a new parameter `zoom: Option<(f64, f64)>`. When it is set, it calls `pu.set_plot_bounds_x(lo..=hi)` after the auto-bounds branch, on every linked plot in the same frame.
   - Before writing code, check in the egui_plot 0.39 source (`~/.cargo/registry/src/*/egui_plot-0.39*/`) how `set_plot_bounds_x` works together with `link_axis` and auto-bounds. Say in the report what you found.
8. Axis change in `top_bar`: with a corner selected, set `zoom_to` for the new axis instead of a full reset.

### T35: Viewer: corner markers on plots and maps · effort medium

**Files:** `apps/tl-viewer/src/plots.rs`, `map.rs`, `panels.rs` (passing parameters only), `corners.rs` (helper only), `tests.rs`.

1. In `corners.rs`: `corner_marks(set, reference_run, axis) -> Vec<CornerMark { number, x_apex, x_start, x_end }>`, with the same conversion as `corner_x_range`. Test it in `tests.rs`.
2. In `plots.rs`: helper `draw_corner_marks(pu, marks, selected, y_range)`, called in `channel_plot` and `delta_plot`.
   - Every corner: a thin, dim `VLine` at `x_apex`.
   - Text `T{n}` near the top of the y range, but only when at most 40 apexes fall in the visible x range (`pu.plot_bounds()`).
   - The selected corner: a semi-transparent `Polygon` from `x_start` to `x_end` over the full y range.
   - Markers must not change hovering or the fixed y axis.
3. In `map.rs`:
   - Full map: only the selected corner. Draw the reference path from `start` to `end` (from `CornerSet::path`) as a thick white line, plus the label `T{n}` at `apex_pos`.
   - Close-up map: `T{n}` labels at `apex_pos` for every corner (they clip to the view), and the selected corner highlighted the same way.
   - New parameters come from `info_panel` in `panels.rs`.

### T36: Viewer: corner times table · effort medium

**Files:** `apps/tl-viewer/src/corners.rs`, `panels.rs` (`info_panel`), `tests.rs`.

1. Pure function `corner_times(corners, runs: &[&Run]) -> Vec<Vec<Option<f64>>>` using `tl_analysis::segment_time`. Test it.
2. In `info_panel`, between the maps and the cursor values, add a `CollapsingHeader` "Corner times" (open by default) with a `ScrollArea` (max height 300, its own `id_salt`) and a striped `Grid`:
   - Columns: `#` (a `selectable_label` `T3`), `L 85°`, then one per shown run (header in the run's colour).
   - The reference run shows its time, e.g. `4.32`.
   - Other runs show the difference, e.g. `+0.12` or `-0.05`: red for a loss, green for a gain. The hover text gives the absolute time. Show `-` when the run did not reach the corner.
   - A row click calls `Viewer::select_corner(Some(i))`. Apply it after the panel, so the borrow of `shown_runs` ends first.
   - When the selection changes, the selected row calls `scroll_to_me`.
3. Show the table only when there are corners.

### T37: README · effort low

**Files:** `README.md`.

- A short section in the viewer part: corner by corner (selector, ◀/▶, arrow keys, corner times table).
- Say that corners are found from the track geometry of the reference run, and that the numbering may change when the reference changes.

## Manual check (after all tasks)

The review cannot see the viewer. Check by hand:

- Picking T3 in the selector zooms every plot and the close-up map to the third corner.
- ◀/▶ and the arrow keys work, and the channel filter still takes text.
- It works on the Distance and Time axes, also when switching the axis with a corner selected.
- On an LMU lap, numbering starts at the line.
- Comparing two recordings of the same stage gives sensible differences in the table.
- "Whole run" and a double click reset the view.
