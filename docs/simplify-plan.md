# Simplify plan (T101–T115): readability and less code

## Context

After the cleanup (T66–T89) and the recordings panel (T90–T100) the workspace has ~45k lines of Rust, of which ~14k are tests. The code is already free of dead-code allows and big game-specific branches, but two read-only audits found duplicated helpers, long UI functions, overlapping delta types and heavily duplicated test fixtures. Goal: shorter, easier-to-read code, no behaviour change.

User decisions:
- **Tests stay on `devel`** (no separate branch: refactoring needs them). They are slimmed down: shared fixtures, duplicate tests removed, big inline `#[cfg(test)]` modules moved to `<module>/tests.rs` files.
- **Commits go straight to `devel`.**
- **No compatibility code is removed** (`Config::migrate`, old-config tests, `.tlr` v1 reading all stay).

Expected saving: ~600 production lines and ~500 test lines, plus ~10 long functions split.

## How the plan is run

- Each task = one subagent (Agent tool, `isolation: "worktree"`, model/effort from the table). First step: `git reset --hard <devel sha>`. Tasks in one wave touch different files and run in parallel.
- Subagents do not commit. Main session reviews with `review-agent-task`, commits `T1xx: <title>` on `devel`, then runs fmt/clippy/test again before the next merge.
- Model choice follows the table in `docs/cleanup-plan.md`: `opus·high` unsafe/threads/shared memory, `sonnet·high` logic with regression risk, `sonnet·medium` well-described local changes, `haiku` mechanical moves and docs.

### Rules for every agent (paste at the top of each task prompt)

```text
Repository: E:\Repos\telemetry_logger (Rust 2024 workspace; apps are Windows-only).
You work in your own git worktree. First run: git reset --hard <devel sha given below>.
Read docs/architecture.md and docs/simplify-plan.md (Context and your task card).
Do ONLY your task. Do not change behaviour unless the card says so.
Do not change TOML keys, the .tlr format or runs_version.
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
Report: files changed, items skipped (and why), tests removed (names), test summary.
```

## Tasks

| ID | Title | Agent | Wave | Files |
|---|---|---|---|---|
| T101 | Small reuse and visibility fixes | haiku · medium | 1 | `overlay_editor/computed.rs`, `leaderboard.rs`, `tl-win/src/overlay/window.rs`, `tl-capture/src/{steam,events}.rs`, `tl-lmu/src/{layout,channels}.rs` |
| T102 | Shared run-splitting helpers, `CommonChannel` table | sonnet · high | 1 | `tl-analysis/src/{common,series,lib}.rs`, `tl-acr/src/{runs,analysis}.rs`, `tl-lmu/src/{laps,analysis}.rs` |
| T103 | tl-widgets: serde defaults, long builders | sonnet · medium | 1 | `tl-widgets/src/{widget,build,templates}.rs` |
| T104 | tl-settings placement helpers | haiku · medium | 1 | `tl-settings/src/overlay_config.rs` (no `DeltaOverlay` changes) |
| T105 | Recordings panel tables | sonnet · medium | 1 | `recordings_panel.rs` |
| T106 | Plots, viewer construction, loading | sonnet · medium | 1 | `plots.rs`, `main.rs`, `loading.rs` |
| T107 | Form rows, property editor, dialogs | sonnet · medium | 1 | `ui_common.rs`, `overlay_editor/{properties,mod}.rs`, `overlay_editor/preview/mod.rs`, `settings.rs`, `panels.rs`, `files.rs`, `overlays_tab/{delta,list}.rs` |
| T108 | tl-dev duplicates | haiku · medium | 1 | `apps/tl-dev/src/{lmu,sim,probe,stats}.rs` |
| T109 | `AcrLive` wraps `AcrSource` | opus · high | 2 | `tl-acr/src/{live,source}.rs` |
| T110 | One set of delta types | sonnet · high | 2 | `tl-live/src/delta.rs`, `tl-widgets/src/delta.rs`, `tl-settings/src/overlay_config.rs`, `tl-overlay/src/widgets/delta.rs` |
| T111 | Crate test fixtures | sonnet · medium | 3 | `tl-format` (`test_util` behind `test-util` feature), `crates/*/tests/*`, test modules using `Header {..}` / temp dirs |
| T112 | Widget and live test builders | sonnet · medium | 3 | `tl-widgets/src/{sample,build/tests}.rs`, new `tl-widgets/src/test_util.rs`, `tl-live/src/{follower,values/tests}.rs`, `tl-games/tests`, `tl-acr`/`tl-lmu` `analysis.rs` tests |
| T113 | Viewer test utilities and bench | sonnet · medium | 3 | `apps/tl-viewer/src/{tests.rs,bench.rs}` → `src/tests/`, test modules of `recordings_panel`, `summaries`, `leaderboard`, `plots`, `corners`, `map`, `labels` |
| T114 | Inline test modules to files (move only) | haiku · medium | 4 | every file with an inline test module > 150 lines |
| T115 | Docs and results | haiku · low | 5 | `docs/architecture.md`, `docs/simplify-plan.md` |

### T101 Small reuse and visibility fixes
- `computed.rs`: use `ui_common::ERROR` instead of its own `0xff7070`.
- `leaderboard.rs`: literal `"–"` → `tl_widgets::format::MISSING`.
- Remove unused `tl_win::overlay::window::is_interactive`.
- `pub(crate)`: `tl_capture::steam::find_build_id`, `tl_capture::events::phase_data`, `tl_lmu::layout::ACTIVE_VEHICLES_OFFSET` (check callers first).
- `tl-lmu/src/channels.rs`: `vec3`/`wheel`/`one` → one `const fn spec(name, shape, kind, unit, scale)`.

### T102 Shared run-splitting helpers (sonnet · high: run boundaries must not move)
- `tl_analysis::header_class(header, classes)` used by both `summarize`.
- `tl_analysis::series::split_at(len, is_break) -> Vec<Range<usize>>` used by `split_runs` (ACR) and `split_laps` (LMU).
- `series::running_max` gains a start value / finite filter; `split_laps`'s hand loop uses it. Prove equality with a test on the old loop's output before removing it.
- `split_laps`: lap-building closure → `fn lap(..)`; `is_complete` takes `(&Lap, &Lap, &[TelemSample], track_length)`, drop `too_many_arguments`.
- `CommonChannel`: `ALL` + three matches → one const table.
- `runs_version` unchanged; existing `tl-acr/tests`, `tl-lmu/tests` must pass unchanged.

### T103 tl-widgets
- `widget.rs`: the ~17 one-line serde default fns → a small `defaults!` macro.
- `build.rs`: `graph` → `grid_lines` + `decimated_points`; `element` → `Lights`/`Wheel` built from `From<&ElementKind>`.
- `templates.rs`: four loop-over-`TEMPLATES` tests → one.

### T104 tl-settings placement helpers
- `Placement::clamped()` used by `CustomWidgetConfig::clamped` and `DeltaOverlay::clamped`.
- `OverlaysSection::widget_mut(id)` used by `placement_mut`, `opacity_mut`.
- Inline `save_delta_placement` into its test.

### T105 Recordings panel
- `list_rows(id, len, row_fn) -> Option<Action>` on top of existing `table_row`, `plus_button`, `Look`; used by `sessions` and `leaderboard`.
- `Column::px` / `Column::share` constructors.
- `leaderboard` (191 lines) → `board_choice_grid`, `board_columns`, rows; `sessions` → `session_columns` + rows.
- Day label via `labels::format_day` instead of `format_date(..).split(' ')`.

### T106 Plots, viewer, loading
- `delta_plot`, `channel_plot` → methods of `PlotFrame`; remove both `too_many_arguments` allows; shorten `central` (corner marks / order setup helper).
- `Viewer::new` and `for_bench` share a private `base(..)`; inline `refresh_files`.
- `loading.rs`: `reset_x_view()`; `receive` → `on_opened` / `on_loaded`.
- Run the frame bench after merge; no scenario slower.

### T107 Forms and dialogs
- Fix: `properties.rs` `wheel_props` "Lock from a source" hover text has ~25 stray spaces (lost line continuation). Only behaviour change in the plan.
- `ui_common::row(ui, label, add_contents)` replaces the label/control/`end_row` pattern (~40 uses); merge `settings.rs::form_grid` and `properties.rs::grid` if spacing allows, else keep both.
- `properties::show`: pass `&mut ElementKind` into each `*_props` instead of unpacking fields (~40 lines).
- `files::tlr_dialog(dir)` for the 5 `.tlr` file dialogs.
- One `games_text` for `overlay_editor/mod.rs::games_menu` and `overlays_tab/list.rs` (keep the current capitalisation of each caller's text, or pick one and note it).
- `preview/mod.rs`: use `ui_common::ERROR`.

### T108 tl-dev
- `stats::spread(sorted) -> [f64; 4]` for `lmu::print_report` and `probe::PageStats::summary`.
- One `set_nul_terminated<T>` for `lmu::set_str` / `sim::set_wstr`; share script parsing if the formats match.
- `probe::report_line` uses `tl_analysis::gear_label` (ACR raw value offset by one).

### T109 `AcrLive` wraps `AcrSource` (opus · high: shared memory attach/detach)
- Follow `LmuLive`: hold an `AcrSource`, call its `attach`/`observe`; add `AcrSource::graphics_id()`. Remove duplicated attach/detach, `refresh_static` and the zeroed-physics phase check. Keep every `// SAFETY:` comment accurate.

### T110 One set of delta types (sonnet · high)
- `DeltaTracker` returns `tl_widgets::delta::DeltaValues`; `RefSource::label()` for the reference text; remove `tl_live::DeltaView` and the conversion `values()` in `tl-overlay/src/widgets/delta.rs`.
- `RefSource` and `tl_settings::ReferenceMode`: keep one, re-export the other.
- `DeltaOverlay` holds `#[serde(flatten)] look: DeltaLook` only if `placement_keys_stay_at_the_top_level_in_order` and the TOML round-trip tests pass unchanged; otherwise skip that step.

### T111 Crate test fixtures
- `tl_format::test_util` (feature `test-util`, enabled from dev-dependencies; no new external crates): `Header::test(pages, meta)` replaces the 29 hand-written `Header {..}`; `temp_dir(name)` replaces ~12 temp-dir helpers.
- `tl-format/tests/common/mod.rs`: one `Rng`. `tl-acr/tests/common/mod.rs`: one `set_clock`.
- Drop `rejects_other_games_and_layouts` duplicates (covered by `tl-analysis` `check_game_reports_wrong_and_missing_values`); keep one smoke test per game.

### T112 Widget and live test builders
- `tl_widgets::test_util` (`#[cfg(any(test, feature = "test-util"))]`): `com`, `graph`, `widget`, `value` builders, used in `sample.rs`, `build/tests.rs`, `tl-live/src/values/tests.rs`.
- One fake `LiveSource` in tl-live tests.
- `common_channel` tests from both `analysis.rs` → one test over all decoders in `tl-games/tests`.

### T113 Viewer test utilities
- `src/tests/mod.rs` (old `tests.rs`) + `src/tests/util.rs`: headless draw, `summary(..)`, `file_entry(..)`, `seeded_viewer`; used by `bench`, `recordings_panel`, `plots`, `summaries`, `leaderboard`.
- `bench.rs` → `src/tests/bench.rs`.
- Corner/map/label tests from `tests.rs` move to `corners.rs`, `map.rs`, `labels.rs` test modules.
- `corners.rs`: four `triangle_points` tests → two.

### T114 Inline tests to files (move only, one agent, after wave 3)
- Every inline `#[cfg(test)] mod tests { .. }` over 150 lines becomes `#[cfg(test)] mod tests;` with `<module>/tests.rs` (the pattern of `tl-widgets/src/build/tests.rs`, `tl-live/src/values/tests.rs`). Main ones: `overlay_config.rs`, `recording_values.rs`, `summaries.rs`, `plots.rs`, `geometry.rs`, `recordings_panel.rs`, `eval.rs`, `compile.rs`, `sample.rs`, `sampler.rs`, `tl-analysis/src/{corners,recording,decode}.rs`, `canvas.rs`, both `delta.rs`, `session.rs`, `follower.rs`, `runs.rs`, `laps.rs`, `computed.rs`. Test count unchanged.

### T115 Docs
- `architecture.md`: new helpers (`split_at`, `header_class`, test-util features, delta types). Results table in `docs/simplify-plan.md` with commit, notes, and production/test line counts before and after.

## Verification
- After every commit on `devel`: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`. Test count goes down only where a card removes tests (T103, T111, T112, T113); the reviewer checks each removed test is listed.
- After wave 1 and wave 3: frame bench `cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench`; no slower scenario.
- Line count before/after (production vs test) recorded in Results.
- By hand: viewer recordings panel (Last sessions, Leaderboard, "+" and reference menu), overlay editor property forms and the wheel hover text, settings tab, open-file dialogs; overlay delta in ACR and LMU (T109, T110); an existing `config.toml` loads with the same values.

## Results

| Task | Commit | Notes |
|---|---|---|
| T101 | d0d34b8 | `ACTIVE_VEHICLES_OFFSET` kept `pub`: unused anywhere, `pub(crate)` would fail clippy |
| T102 | 6f77486 | Reviewer reverted the `CommonChannel` table: longer and less clear than the matches. `is_complete` takes a small `LapEnds` (the live tracker has no `Lap`) |
| T103 | 7f7bf29 | `Lights::of`/`Wheel::of` return `Option` instead of `From`; four template tests merged into `every_template_is_valid` |
| T104 | 8143b0f | – |
| T105 | 636a961 | `labels::format_day` added; no net line saving, shorter functions |
| T106 | ec9d29a | – |
| T107 | 9748d19 | Grids not merged (spacing 12 vs 10, label width 170 vs 90) |
| T108 | 234f689 | Reviewer kept the gear `match` (`gear_label` version was longer); `parse_script` not shared (formats differ) |

Frame bench after wave 1 (mean / p95 ms): hover_distance 6.41/7.50, play_time_full 5.51/6.40, play_time_zoom 2.38/2.93, sessions_500 5.24/5.72, leaderboard_500 5.10/5.73. Before (T106 baseline): 6.76/7.33, 6.02/6.58, 2.64/3.19, 6.00/7.10, 5.67/6.59. No scenario slower.
| T109 | 7c15603 | Capture path unchanged. Overlay side: one extra physics id read per poll (as LMU), graphics id read only while driving, build id looked up once on attach |
| T110 | 8cd9645 | `RefSource` moved to tl-widgets (tl-live has no serde; shared crates may not use tl-settings), `ReferenceMode` is an alias. Flatten kept TOML byte-identical. Removed `the_view_gives_the_same_values` (conversion gone) |
| T111 | b0592c1 | `tl_format::test_util` behind `test-util` (Cargo.lock +2 lines). Reviewer kept a wrong-layout case: ACR test rejects another game, LMU test another layout |
| T112 | 3bf67ec | `tl_widgets::test_util`, one fake `LiveSource` in tl-live, `tl-games/tests/common_channels.rs` replaces the per-game channel tests (3 out, 3 in) |
| T113 | f248466 | `src/tests/{mod,util,bench}.rs`; four `triangle_points` tests → two. No net line saving (shared helpers carry doc comments) |

Frame bench after wave 3 (mean / p95 ms): hover_distance 6.24/6.70, play_time_full 5.94/6.49, play_time_zoom 2.39/3.03, sessions_500 5.24/5.80, leaderboard_500 5.20/6.03. Tests: 541 passed, 0 failed.
| T114 | 1bd0860 | 19 test modules moved; follower, leaderboard, recordings_panel and corners stay inline (under 150 lines). Move verified line by line |
| T115 | see git log | Done in the main session: `architecture.md` (delta types, `split_at`/`header_class`, a Tests section) |

Lines of Rust (crates and apps), before (86f9dce) → after: production 31 311 → 31 253 (−58), tests 13 627 → 13 485 (−142). Far below the estimate (~600 / ~500): most tasks split long functions and removed duplicates but added named helpers and doc comments, and the reviewer reverted two changes that made code longer. The gain is mostly readability: no `too_many_arguments` allows left in the viewer and LMU laps, ~10 long functions split, one set of delta types, and production files no longer carry long test modules (e.g. `overlay_config.rs` 1203 → 503 lines). Tests: 545 → 541 (merged, none lost).
