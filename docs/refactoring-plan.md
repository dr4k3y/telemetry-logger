# Refactoring plan

A plan for cleaning up the workspace, split into small tasks that can be handed to agents (written for Haiku 5.5) one by one. Phase 0 fixes the overlay crash found during testing of 0.3.0; the other phases change no behaviour unless a task says so.

Each task names its files, steps, tests and checks. Line numbers are left out on purpose: they move as tasks are merged, so tasks refer to functions and types.

---

## Overlay crash in 0.3.0 (fixed by Phase 0)

**Evidence:**

- **Windows Application log:** 9 `APPCRASH` events for `tl-overlay.exe` 0.3.0 on 2026-12-05. Every one is `0xc0000005` (access violation) in `USER32.dll` at offset `0x246b2`.
- **`%LOCALAPPDATA%\telemetry_logger\overlay.log`:** each crashed instance logs `session: ...` and then nothing. There is no `exiting` line. The next instance starts only when the logger reloads its settings (`overlay started` in `logger.log`).
- **Minidump in `%LOCALAPPDATA%\CrashDumps`:** the fault is inside `DrawTextW`, reading address `0x2`, and `DrawTextW` was called from `Canvas::text`. `0x2` is the dangling pointer of an empty `Vec<u16>`. `DrawTextW` reads the first character even when the count is 0.

**Where the empty text comes from:** `apps/tl-overlay/src/widgets/delta.rs`, `frame()`, the info line `parts.join("   ")`. The string is empty when all of these hold:

- "show reference" is off,
- there is no predicted time yet (no reference, or the run has just started),
- there is no final result.

This happens at the first drawn frame of every run, which is why the crash lines up with the `session:` lines. Edit mode and preview always have text, so they never crash. With "show reference" on, the info line is never empty, so the overlay runs fine.

**Why it stayed gone:** `App::update_overlay` in `apps/tl-logger/src/tray.rs` starts the overlay only when the logger starts and when the settings are reloaded. A crashed overlay is never noticed or restarted, and nothing records why it died:

- the release profile has `panic = "abort"`,
- the overlay has no console,
- the logger does not log the overlay's exit code.

**Second way to end up with no overlay (race, not in these logs):** only one overlay may run, guarded by `OVERLAY_MUTEX`. Two cases lose it:

- The viewer's **Test** or **Place** button starts a one-shot `tl-overlay --preview` or `--edit`. If the logger starts its own overlay while the one-shot still runs, the logger's copy exits at once. The logger still logs `overlay started`, and when the one-shot ends nothing is left running.
- After a quick logger restart, the old overlay holds the mutex for up to 2 s, until its next idle tick notices that the logger is gone.

Phase 0 fixes the crash and both of these cases.

---

## Rules for every agent (paste at the top of each task prompt)

```text
Repository: E:\Repos\telemetry_logger (Rust 2024 workspace; apps are Windows-only).
Create a branch from `devel` named refactor/<task-id>. Read docs/architecture.md first.
Do ONLY the task below. Do not change behaviour unless the task says so.
Line numbers are hints only: find code by the function/type names given.
If the code does not match the description (moved, renamed, already done),
skip that item and say so in your report. Do not guess.
Comments and docs in English, short plain sentences, matching the surrounding
style (British spelling: colour, centred). Every `unsafe` block keeps an accurate
`// SAFETY:` comment.
Never raise thread priority. The logger must never compete with the game.
Add no new dependencies unless the task says so.
Finish with all three, and all must pass:
  cargo fmt --all
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace --locked
Report: files changed, items skipped (and why), test summary.
```

**Order:**

- Do the phases in order.
- Tasks in the same phase touch different files, so they can run in parallel, each in its own git worktree. Merge them in ID order and run the checks again after each merge.
- In Phase 3, run one task at a time.

## Task overview

| ID | Title | Size | After |
|---|---|---|---|
| **Phase 0: overlay fixes** ||||
| T01 | `Canvas::text` skips empty text | S | – |
| T02 | Delta widget: no empty info line | S | – |
| T03 | Overlay exit code when already running, panic logging | S | – |
| T04 | Logger restarts an overlay that exited | M | T03 |
| **Phase 1: local clean-ups** ||||
| T05 | tl-win hygiene | M | Phase 0 |
| T06 | tl-format hygiene | S | Phase 0 |
| T07 | tl-analysis shared units, generic `column`, tests | M | Phase 0 |
| T08 | tl-logger config helpers | S | Phase 0 |
| T09 | tl-overlay `app.rs` small fixes | S | Phase 0 |
| T10 | tl-games small fixes | S | Phase 0 |
| **Phase 2: game crates and apps** ||||
| T11 | tl-acr clean-ups | M | Phase 1 |
| T12 | tl-lmu clean-ups | M | Phase 1 |
| T13 | Viewer: split the settings and overlay tabs | S | Phase 1 |
| T14 | Viewer: panels and plots | M | Phase 1 |
| T15 | Viewer: loading, update, naming | S | Phase 1 |
| T16 | Logger tray: errors, pure helpers | S | Phase 1 |
| **Phase 3: structural, one at a time** ||||
| T17 | Shared attach and Steam metadata helpers | M | Phase 2 |
| T18 | Shared decoder skeleton in tl-analysis | M | T17 |
| T19 | tl-capture: split thread loops | M | T18 |
| T20 | `LiveFollower` in tl-live | M | T19 |
| T21 | Testable reference loader, shared recording search | M | T20 |
| T22 | Split `tray.rs` into modules | M | T21 |
| T23a–c | New crate `tl-settings` (ends the app-to-app dependency) | L | T22 |
| T24 | `Placement` struct | S | T23c |
| T25 | Split `tl-win/src/overlay.rs`, `Canvas::text` with `Rect` | M | T24 |
| T26 | `OwnedHandle` in tl-win | M | T25 |
| T27 | tl-dev clean-ups (low priority) | M | any time after Phase 2 |

**Not planned (on purpose):**

- Making ACR simulator metadata match LMU: it changes recordings.
- Changing the `StopReason` of an interrupted file: it changes file content.
- Replacing `anyhow` at the decoder boundary.

---

## Phase 0: overlay fixes

### T01: `Canvas::text` skips empty text (bug fix) · S

**Files:** `crates/tl-win/src/overlay.rs`

1. At the top of `Canvas::text`, return early when `text.is_empty()`, before selecting the font.
2. Update the `// SAFETY:` comment on the `DrawTextW` block. It must say that the buffer is non-empty because `DrawTextW` reads the first character even with a count of 0, and that the buffer outlives the call.

**Test:** add `empty_text_draws_nothing` to the tests module:

- Make a 40×20 canvas and `fill_rect` it.
- Copy the pixel bytes, the same way the test `draws_into_the_canvas` reads them.
- Call `text(.., "", ..)`.
- Assert that the bytes are unchanged.

Without the fix this test crashes the test binary.

### T02: Delta widget never produces an empty info line (bug fix) · S

**Files:** `apps/tl-overlay/src/widgets/delta.rs`

1. In `frame()`, the branch `else if show_info` builds `parts`. Return `None` when `parts` is empty, using `(!parts.is_empty()).then(|| (parts.join("   "), DIM))`.
2. Keep the frame size as it is: it comes from `cfg.size_units()`, so the overlay does not jump.

**Test:**

- Use `cfg.show_reference = false` and a `DeltaView` with every field `None` and `new_best = false`.
- Assert that `frame(..).info` is `None`.
- Assert that its height equals the height with `show_reference = true`.

### T03: Overlay exit code when already running, and panic logging · S

**Files:**

- `apps/tl-logger/src/lib.rs`
- `apps/tl-logger/src/applog.rs`
- `apps/tl-logger/src/main.rs`
- `apps/tl-overlay/src/main.rs`
- `apps/tl-overlay/src/app.rs`, only the line that builds the log path
- `apps/tl-viewer/src/main.rs`

**Steps:**

1. Add `pub const OVERLAY_EXIT_ALREADY_RUNNING: i32 = 3;` to `lib.rs`, with a doc comment.
2. In the overlay's `main`, in the branch where another instance is already running, call `std::process::exit(tl_logger::OVERLAY_EXIT_ALREADY_RUNNING)` after passing the request on.
3. In `applog.rs`, add two functions:
   - `pub fn path_for(name: &str) -> PathBuf`, which is `default_path().with_file_name(format!("{name}.log"))`.
   - `pub fn log_panics(path: PathBuf)`. It takes the default hook and sets a hook that opens `AppLog::open(path.clone())`, writes `PANIC in thread <name>: <info>`, and then calls the default hook. With `panic = "abort"`, the hook still runs before the abort.
4. Call `log_panics` first thing in each `main`:
   - logger: `AppLog::default_path()`
   - overlay: `path_for("overlay")`
   - viewer: `path_for("viewer")`
5. In `app.rs`, use `path_for("overlay")` instead of `with_file_name("overlay.log")`.

**Test:** test `path_for` in `applog.rs`.

### T04: Logger notices when the overlay exits and restarts it · M (after T03)

**Files:**

- `crates/tl-win/src/process.rs`
- `apps/tl-logger/src/overlay_process.rs`
- `apps/tl-logger/src/tray.rs`

**Steps:**

1. **`tl-win`:** add `ProcessWatch::wait(&self)`, which blocks with `WaitForSingleObject(handle, INFINITE)`. Test it: spawn `cmd /C exit 0`, then `wait()` returns.
2. **`OverlayProcess::start`:** add a parameter `on_exit: impl FnOnce() + Send + 'static`.
   - After the spawn, run `ProcessWatch::open(child.id())`.
   - Start a thread named `tl-overlay-watch` that calls `wait()` and then `on_exit()`.
   - If opening the watch fails, log nothing here and return the process anyway.
3. **`OverlayProcess`:** add `pub fn exit_code(&mut self) -> Option<i32>`, built from `try_wait()` and `status.code()`.
4. **Pure policy in `overlay_process.rs`** (no Windows calls; unit-tested):
   ```rust
   pub struct RestartPolicy { exits: Vec<Instant> }
   impl RestartPolicy {
       /// When to start the overlay again after it exited with `code`; None = give up.
       pub fn after_exit(&mut self, code: Option<i32>, now: Instant) -> Option<Duration>
       pub fn reset(&mut self)
   }
   ```
   - `code == Some(OVERLAY_EXIT_ALREADY_RUNNING)`: return `Some(3 s)`, not counted.
   - Any other exit: record `now`, drop records older than 60 s, and return `None` if more than 3 remain. Otherwise return `Some(2 s)`.
   - Make the 3 s, 2 s, 60 s and 3 named constants.
   - **Tests:** already running always retries; a fourth crash within 60 s gives up; a crash after 60 s counts again; `reset` clears.
5. **`tray.rs`, new `App` fields:**
   - `overlay_exited: Arc<AtomicBool>`
   - `overlay_policy: RestartPolicy`
   - `overlay_retry: Option<(Instant, ThreadTimer)>`
6. **`tray.rs`, `update_overlay`:**
   - Pass an `on_exit` closure that sets `overlay_exited` and calls `waker.wake()`.
   - Log `overlay started (pid N)`.
   - Clear `overlay_retry` when no overlay is wanted.
7. **`tray.rs`, `handle`, in the `Wake | Timer` branch:**
   - If `overlay_exited.swap(false, AcqRel)` is true, call a new `on_overlay_exit()`.
   - If `overlay_retry` is due, clear it and call `update_overlay()`.
8. **`tray.rs`, `on_overlay_exit()`:**
   - Take `self.overlay`. If it is `None` (stopped on purpose) or still running, put it back if needed and return.
   - Log `overlay exited (code 0x{:08X})`, formatting the code as `u32`.
   - On `Some(d)` from the policy, set `overlay_retry = Some((now + d, ThreadTimer::start(d_ms)))`.
   - On `None`, log `overlay keeps exiting; it starts again when the settings change`.
9. **`tray.rs`, `reload_config`:** call `overlay_policy.reset()` before `update_overlay()`.

**Manual check:**

- End `tl-overlay.exe` in Task Manager. `logger.log` shows the exit code and the overlay starts again within 2 s.
- Click **Test** in the viewer while the overlay is switched off, then switch it on. The overlay is running within a few seconds after the preview ends.

---

## Phase 1: local clean-ups (parallel)

### T05: tl-win hygiene · M

**Files:** `crates/tl-win/src/*`

1. **Test bug:** `mapping.rs` tests build names with `"Local\tl_win_test_..."`. The `\t` is a TAB. Change them to `"Local\\tl_win_test_..."`, as `ui.rs` does.
2. Add `pub fn from_wide(buf: &[u16]) -> String` next to `wide` in `lib.rs`. It reads up to the first NUL. Use it in `process.rs` (`find_process`) and `registry.rs`. Test it.
3. Add a private helper `check(ok: BOOL) -> io::Result<()>` that returns `last_os_error` on 0. Use it in `thread.rs`, `disk.rs`, `timer.rs` and `ui.rs` (`NamedEvent::signal`).
4. Replace local constants with the windows-sys ones that are already in the enabled features:
   - `SYNCHRONIZE` in `process.rs` becomes `PROCESS_SYNCHRONIZE`.
   - Use the `THREAD_*` constants in `thread.rs`.
   - Use `TIMER_ALL_ACCESS` and `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` in `timer.rs`.
   - Keep the `VK_*` and `MK_CONTROL` constants in `overlay.rs`.
5. In `overlay.rs`:
   - Do not cache a null font from `CreateFontW`: skip drawing instead.
   - Skip `FillRect` when `CreateSolidBrush` returns null.
   - Add `# Safety` notes to `unsafe extern "system" fn add` and `wndproc`.
   - Mention `SetForegroundWindow` in the `SAFETY` comment of `set_interactive`.
6. In `mapping.rs`, make `copy_to` call `copy_range_to(0, dst)` after its length check.

### T06: tl-format hygiene · S

**Files:** `crates/tl-format/src/*`

1. `header.rs` re-implements the key/value encoding that `codec.rs` provides as `encode_kv`/`decode_kv`. Make `header.rs` call the codec functions. The wire format must not change; the existing round-trip tests prove it.
2. Give `decode_kv` the trailing-bytes check that `decode_events` has.
3. Several writers would panic on oversized input: `bytes.rs` (around `put_str`/`put_bytes`), `codec.rs` `encode_kv`, `header.rs` and `writer.rs`. Return `io::ErrorKind::InvalidInput` instead, like `write_frames`. Add a test for each changed function.
4. Remove `Reader::format_version` if it has no callers. Make `Writer::get_ref` `#[cfg(test)]` if only tests use it.

### T07: tl-analysis shared units, generic `column`, tests · M

**Files:**

- `crates/tl-analysis/src/*`
- in `crates/tl-acr/src/`: `channels.rs`, `lib.rs`, `analysis.rs`, `tests/analysis.rs`
- in `crates/tl-lmu/src/`: `channels.rs`, `analysis.rs`

**Steps:**

1. Add `tl_analysis::units` with these items, and use them in both game crates:
   - `pub const ZERO_CELSIUS_K: f64 = 273.15;` (the literal `-273.15` appears in tl-acr `channels.rs` and `lib.rs`, and in tl-lmu `channels.rs`)
   - `pub const RAD_TO_DEG: f32`
   - `pub const WHEELS: [&str; 4]`
2. Make `recording::column` generic (`column<T>(hint) -> Vec<T>`) and remove the f64 copies in both decoders.
3. Remove `read_stage`. Its only user is `tl-acr/tests/analysis.rs`, which should use `read_info(..).and_then(|i| i.stage)`.
4. Add unit tests in `recording.rs` for:
   - the `frame_count` cap,
   - `stage_key_of`: trimming and empty names give `None`,
   - `Run::time_of`.

### T08: tl-logger config helpers · S

**Files:**

- `apps/tl-logger/src/config.rs`
- `apps/tl-logger/src/overlay_config.rs`
- `apps/tl-logger/src/tray.rs`: only `capture_params` and the `auto_record` save
- `apps/tl-viewer/src/settings.rs`: only the zstd range

**Steps:**

1. Add `const GIB: f64` for the two `(1u64 << 30)` uses.
2. Add `pub const ZSTD_LEVEL_RANGE: RangeInclusive<i32> = 1..=19`. Use it in `capture_config` and in the viewer's slider. Do not add new clamping.
3. In `DeltaOverlay::clamped`, take the fallback values from `Self::default()`. Remove the repeated literals.
4. Add `Config::edit(path, f: impl FnOnce(&mut Config)) -> Result<()>`, which loads, applies `f` and saves. Use it in:
   - `tray.rs` for `auto_record`,
   - `overlay_config::save_delta_placement`.
5. Move `tray::capture_params` to `Config::pipeline_params(&self)` in `config.rs`, together with its test `auto_record_and_output_do_not_restart_capture`.

### T09: tl-overlay `app.rs` small fixes · S

**Files:** `apps/tl-overlay/src/app.rs`

1. In `on_window_event`, replace `.clamp(*SCALE_RANGE.start(), 3.0)` with the full `SCALE_RANGE` bounds.
2. In `tick`, remove the first `one_shot && !edit` check inside the `preview_until` block. The check after it covers the same case. Keep the behaviour.
3. Replace the bare `1.0` s in `poll_game` with a constant `ALIVE_EVERY_S`.
4. Replace the 1920×1080 / 96 DPI fallback in `render` with a named `const FALLBACK_MONITOR: Monitor`.
5. Make `area()` return `tl_logger::overlay_config::Area`.

### T10: tl-games small fixes · S

**Files:** `crates/tl-games/src/lib.rs`

1. Replace the four `if sim { X::simulated() } else { X::new() }` constructors with one generic helper.
2. Add a test for `RecordRate::effective`. Cover 0, `None`, values below and above `native_hz`, and `native_hz` itself.
3. Update the crate doc comment: it says "later tl-lmu" and is missing `tl-live`.

---

## Phase 2: game crates and apps (parallel)

### T11: tl-acr clean-ups · M

**Files:** `crates/tl-acr/**`

1. Replace magic offsets with the layout:
   - `read_i32(4)` for the graphics status becomes `offset_of!(Graphics, status)`.
   - `read_i32(0)` for the packet id becomes `Page::packet_id_offset()`. Both appear in `source.rs` and `live.rs`.
2. Use `Page::X.name()` instead of the string literals in `source.rs`.
3. Write one helper that turns bytes into UTF-16 units; it replaces the copies in `field.rs`, `analysis.rs` and `live.rs`.
4. In `analysis.rs`, use `parse_clock_units` instead of `parse_clock(&wstr(..))`, which allocates for every sample.
5. Remove the unused public items `Page::mapping_name` and `AcrSource::torn_copies`. First check that nothing calls them: `cargo build --workspace` must pass.
6. Remove the tests in `layout.rs` that repeat those in `field.rs`. Share one test helper for filling UTF-16 text.
7. Add a test that the decoder rejects another game or layout, like `tl-lmu/tests/analysis.rs`.
8. Move the pure `phase` and `session_key` out of the `#[cfg(windows)]` module so their tests run everywhere.
9. Change the "333 Hz" comment in `source.rs`, and the one in `tl-capture/src/block.rs`, to "about 320 Hz (see `native_hz` in tl-games)".

### T12: tl-lmu clean-ups · M

**Files:**

- `crates/tl-lmu/**`
- `crates/tl-games/src/lib.rs`: page names only

**Steps:**

1. Add `fn player_records(&mut self) -> Option<(Scoring, Telemetry)>`. It replaces 3 copies: 2 in `source.rs` and 1 in `live.rs`.
2. Replace `SCORING_OFFSET + 104/108/112` with `offset_of!`. Do the same for the Vec3 component offsets (`+ 16`, `+ 8 * i`).
3. Use the named byte constants in `layout.rs` where `source.rs` unpacks the array by position. Remove `OPTIONS_LOCATION_OFFSET` if it is still unused.
4. Add `pub const TELEMETRY_PAGE` and `SCORING_PAGE` to `lib.rs` and use them in the crate and in `tl-games`. In `tl-games`, also use the ACR `"physics"` name through `tl_acr::Page::Physics.name()`.
5. Add `fn is_new_lap(..)`. It replaces the 2 copies of the new-lap test in `laps.rs`.
6. Add `Builder::scalar(name, offset, unit, scale)` for the many `add(name, name.into(), ..)` calls in `channels.rs`.
7. Add tests for:
   - `cstr`,
   - `session_name`,
   - the backwards branch of `Unwrapper`.

### T13: Viewer, split the settings and overlay tabs · S

**Files:**

- `apps/tl-viewer/src/settings.rs`
- `apps/tl-viewer/src/overlays_tab.rs`

1. Split `general()` (about 140 lines) into `output_section`, `capture_section`, `games_section` and `advanced_section`.
2. Split `OverlaysTab::show()` (about 190 lines) into reference, show options, placement and buttons.
3. Add `fn form_grid(id) -> egui::Grid` for the 7 repeats of `.num_columns(2).spacing([12.0, 6.0]).min_col_width(LABEL_WIDTH)`.
4. Replace `message: Option<(bool, String)>` with `enum Message { Info(String), Error(String) }`.

The UI must look the same.

### T14: Viewer, panels and plots · M

**Files:**

- `apps/tl-viewer/src/panels.rs`
- `apps/tl-viewer/src/plots.rs`

1. **Bug:** the "Update to" tooltip in `version_button` contains a long run of spaces. Write it as `"...are closed and started again; ..."`. Also use `\n` instead of the raw line breaks in both `format!` strings.
2. **Bug:** the channel filter lowercases the filter but not the channel names. Compare `name.to_lowercase().contains(&filter)`.
3. Extract the channel grouping as a pure `fn group_channels(catalog, filter) -> Vec<(field, Vec<usize>)>` and test it.
4. Split `side_panel()` into `recordings_list`, `runs_list` and `channels_tree`.
5. Split `plots::central()` into `delta_plot` and `channel_plot`. Add a `merge_range` helper for the two repeated folds.

### T15: Viewer, loading, update and naming · S

**Files:**

- `apps/tl-viewer/src/loading.rs`
- `apps/tl-viewer/src/update.rs`
- `apps/tl-viewer/src/main.rs`

**Steps:**

1. In `loading.rs`, `receive()` checks `if !add` twice; merge the checks.
2. Comment the ignored `send` results of the worker threads.
3. In `update.rs`, change `lock().expect(..)` to `lock().unwrap_or_else(PoisonError::into_inner)`. Write the repository path once, as a `REPO` constant.
4. In `main.rs`, rename `struct Settings` to `ViewerState`, along with its uses. It is stored under `eframe::APP_KEY`, so saved state is kept. Do not rename `SettingsWindow`.

### T16: Logger tray, errors and pure helpers · S

**Files:**

- `apps/tl-logger/src/tray.rs`
- `apps/tl-logger/src/icons.rs`
- `apps/tl-logger/src/overlay_process.rs`
- `apps/tl-logger/src/captures.rs`
- `apps/tl-logger/src/bin/cli.rs`
- `apps/tl-logger/src/report.rs`
- `apps/tl-logger/src/lib.rs`

**Steps:**

1. Log the failures that are dropped today with `self.log.line`:
   - viewer start,
   - Explorer, Notepad,
   - `ThreadTimer::start(..).ok()`.
2. Extract `fn look(s: &StatusSnapshot) -> Look` from `refresh()` and test it. Add `Look::ALL` with a test that `Icons` covers each look in order.
3. Add `pub fn sibling_exe(name: &str) -> Option<PathBuf>` and the exe name constants to `lib.rs`. Use them in `viewer_exe` and `overlay_exe`.
4. Add `Captures::game_names()` (3 repeats) and `fn format_mb(bytes)` (`tray.rs`, `cli.rs`, `report.rs`).

---

## Phase 3: structural (one task at a time)

### T17: Shared attach and Steam metadata helpers · M

**Files:**

- `crates/tl-capture/src/process.rs` and `steam.rs`
- `crates/tl-acr/src/source.rs` and `live.rs`
- `crates/tl-lmu/src/source.rs`

**Steps:**

1. Move the attach logic, copied 3 times, into `tl_capture::process`. Every copy does the same two things:
   - treats `NotFound` as `Ok(false)`,
   - finds the game process or the simulator pid.
2. Add `tl_capture::steam` helpers for the cached build id and the GAME, LAYOUT and GAME_BUILD metadata entries.
3. Keep each game's current behaviour: ACR also looks up the build id for the simulator.

### T18: Shared decoder skeleton in tl-analysis · M

**Files:**

- `crates/tl-analysis/src/*`
- `crates/tl-acr/src/analysis.rs`
- `crates/tl-lmu/src/analysis.rs`

**Steps:**

1. Add `check_game(header, id, layout)`, `page_id(header, name, size)` and a `Preloader` (wanted indices, preloaded columns, `frame_t`, chunks). Use them in both decoders.
2. Keep the error texts unchanged.
3. Move run building in ACR `analysis.rs` into `build_runs`.

The existing `tests/analysis.rs` of both games must pass unchanged.

### T19: tl-capture, split the thread loops · M

**Files:**

- `crates/tl-capture/src/sampler.rs`
- `crates/tl-capture/src/writer.rs`
- `crates/tl-capture/src/capture.rs`

**Steps:**

1. Split `Sampler::run` (about 110 lines) into `try_attach`, `decide`, `apply`, `report` and `wait`.
2. Split writer `run` into one function per message.
3. Extract `min_interval(page, rates)` from `Sampler::new` and test it.
4. In `capture.rs`, when the sampler or writer thread panicked, the join result is ignored today. Put a message in the status error instead.

`tests/pipeline.rs` must pass unchanged.

### T20: `LiveFollower` in tl-live · M

**Files:**

- `crates/tl-live/src/` (new `follower.rs`)
- `apps/tl-overlay/src/app.rs`

**Steps:**

1. Move `poll_game` into `tl_live::LiveFollower`. It owns:
   - `Vec<Box<dyn LiveSource>>`,
   - `active`, `next_attach`, `next_alive`, `session`, `driving`,
   - the `DeltaTracker`.

   It returns events (attached, exited, new session with stage, run completed) that the app logs.
2. Test it with a fake `LiveSource`: attach, exit, session change, completed run.
3. Extract the pure `fn tick_ms(edit_or_preview, driving, enabled, active) -> u32` from `schedule` and test it.

### T21: Testable reference loader, shared recording search · M

**Files:**

- `apps/tl-overlay/src/reference.rs`
- `crates/tl-analysis/src/`
- `crates/tl-format/src/lib.rs`
- `apps/tl-viewer/src/files.rs`, `panels.rs` and `overlays_tab.rs` (the `"tlr"` literals)
- `crates/tl-capture/src/writer.rs`

**Steps:**

1. Make `Loader::start` take `wake: impl Fn() + Send + 'static` instead of `Waker`.
2. Test that the newest request wins and that the cache is reused while a file's size and modification time stay the same.
3. Add `pub const EXTENSION: &str = "tlr"` to tl-format and `tl_analysis::find_recordings(dir, depth)`. Use them in the overlay and in the viewer's `files.rs`, keeping each one's depth.
4. Share one "fastest finished run" predicate between `tl-live/src/reference.rs` and the viewer (`labels.rs`, `plots.rs`). **Behaviour note:** tl-live also requires `stage_time > 0`. Keep that rule and document it.

### T22: Split `tray.rs` into modules · M

**Files:** `apps/tl-logger/src/tray.rs`, which becomes `tray/mod.rs` with these submodules:

| Module | Contents |
|---|---|
| `args.rs` | `Args`, `quit_running` |
| `status.rs` | `status_text`, `truncate`, `look`, with their tests |
| `overlay.rs` | the overlay supervision from T04 |
| `mod.rs` | `App` and `run` |

Moving code only.

### T23: New crate `tl-settings` (ends the app-to-app dependency) · L

**Why:** `tl-viewer` and `tl-overlay` depend on the app `tl-logger`. The rules in `docs/architecture.md` do not allow that, and it builds `tray-icon` into them.

Do it in 3 merges.

**T23a:**

1. Create `crates/tl-settings` and move these into it with `git mv`:
   - `config.rs`, `overlay_config.rs`, `applog.rs`,
   - the IPC constants and `notify_settings_changed`,
   - `overlay_exe`/`sibling_exe`.
2. Add it to `[workspace.dependencies]`.
3. Keep `pub use` re-exports in `tl-logger/src/lib.rs` so nothing else changes.
4. In `crates/tl-games/tests/architecture.rs`, classify `tl-settings` as registry-level, like `tl-games`.
5. Update the table in `docs/architecture.md`.

**T23b:**

1. Switch `tl-viewer` and `tl-overlay` to `tl-settings` and remove their `tl-logger` dependency.
2. Add an assertion to `architecture.rs`: no app depends on a crate in `apps/`.

**T23c:** remove the re-exports from `tl-logger`.

### T24: `Placement` struct · S

**Files:**

- `tl-settings` `overlay_config.rs`
- `apps/tl-overlay/src/app.rs`
- `apps/tl-viewer/src/overlays_tab.rs`

**Steps:**

1. Group `monitor`, `x`, `y` and `scale` into `Placement` with `#[serde(flatten)]`, so the TOML does not change.
2. Add a test that an old `config.toml` text still loads.
3. Add `DeltaOverlay::size_px(dpi)`, used by the overlay and by the viewer's preview.

### T25: Split `tl-win/src/overlay.rs` · M

**Steps:**

1. Split the file into submodules: `monitors`, `window` (class, `wndproc`, `OverlayWindow`) and `canvas`.
2. Change `Canvas::text` to take a `Rect` and a `TextStyle { px, bold, color, align }`. This removes the `too_many_arguments` allow.
3. Update `widgets/delta.rs` `paint`.

### T26: `OwnedHandle` in tl-win · M

1. Replace the raw `HANDLE` fields that have a hand-written `Drop` with `std::os::windows::io::OwnedHandle`. This covers:
   - `ProcessWatch`,
   - `timer.rs`,
   - `SingleInstance`, `NamedEvent`,
   - the mappings.
2. Keep the `Send`/`Sync` impls only where they are still needed.

### T27: tl-dev clean-ups (low priority) · M

1. Move the `NtQueryEvent` FFI in `lmu.rs` into `tl-win`.
2. Make the LMU event names constants in `tl-lmu`.
3. Use `offset_of!` instead of `off + 12` and `SCORING_OFFSET + 68`.
4. Compute percentiles with one tested helper; there are three versions today, in `lmu.rs`, `probe.rs` and `trace.rs`.
5. Separate the measuring loops from the reports.

---

## Verification

**After every task:**

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `cargo test --workspace --locked`

These are the same checks as `.github/workflows/ci.yml`.

**Phase 0, end to end:**

1. **Reproduce first:**
   - Set "show reference" off in the viewer's Overlays tab.
   - Run `tl-dev sim`, then `tl-logger --sim` (or a real ACR stage).
   - Before the fix, `tl-overlay` crashes when the run starts. A new `APPCRASH` appears in Event Viewer and `overlay.log` stops without `exiting`.
2. **After T01 and T02:** the overlay shows `--.--` with an empty info line and keeps running.
3. **After T03:** a forced panic in a debug build writes a `PANIC` line to `overlay.log`. Remove the panic afterwards.
4. **After T04:** run the manual checks listed under T04.
5. Check that no new `tl-overlay.exe` crash events appear:
   ```powershell
   Get-WinEvent -FilterHashtable @{LogName='Application'; Id=1000} | ? Message -match 'tl-overlay'
   ```

**Phase 2 and 3:**

- The viewer must open old recordings with the same channels and runs. Use the existing `tests/analysis.rs` of both games, and open a few files from `Documents\TelemetryLogger` by hand.
- An existing `config.toml` must load unchanged (T08, T23, T24).
