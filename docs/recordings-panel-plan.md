# Recordings panel plan (Last sessions + Leaderboard)

Tasks refer to functions and types, not line numbers. Task IDs T90 to T100. Next free ID: T101.

## Context

**Today:** the viewer's left panel lists `.tlr` file names (`apps/tl-viewer/src/panels.rs`, `Viewer::recordings_list`), newest first, with a game filter, a "+" compare button and a "Use as overlay reference" menu.

**Goal:** the panel offers two views:
- **Last sessions:** recent sessions without file names. Each row shows the stage/track, car, class/group, session date and best time.
- **Leaderboard:** ACR: choose a stage, LMU: choose a track; optionally narrow to one car **or** one class (`docs/acr-cars.md`, `docs/lmu-cars.md`). One row per car: its best finished run (ACR) or complete lap (LMU) over all recordings.

Telemetry loads from both views. A leaderboard row opens the recording with exactly that run/lap ticked.

**Decisions taken with the user:**
- Run and lap times are not in the header. The viewer computes a per-recording summary on a background thread and caches it as JSON in `%LOCALAPPDATA%\telemetry_logger\viewer-summaries.json`, keyed by path + size + mtime. Old recordings work too.
- One leaderboard row per car (its best time).
- Clicking a row opens the file and selects that run/lap.
- All commits go to the branch `recordings-panel` (created from `devel`).

**Facts:**
- ACR shared memory has no class field: the class is a lookup from the `car` header value in `tl-acr`. Real values seen: `Skoda Fabia RS Rally2`, `Hyundai i20N Rally2` (ASCII, class as last word). `tl-dev info <file>` prints the header.
- LMU keeps the class in the recorded scoring frames (`ScoringFrame { info: Scoring, player: VehicleScoring }`, field `VehicleScoring.vehicle_class`). Real `car` value: `Aston Martin Vantage AMR LMGT`.
- Stages are grouped with the existing `stage_key_of`.
- Run numbering of `split_runs` (ACR) and `split_laps` (LMU) is the same as `Recording.runs[i].index`.
- "Selected run" in the viewer is `Open.shown: Vec<bool>`.
- `serde_json` is already a tl-viewer dependency. tl-analysis has no serde: the cache uses serde DTOs inside the viewer.

**Principles:** the viewer depends only on shared crates, `tl-games` and `tl-settings` (`crates/tl-games/tests/architecture.rs`); game-specific logic goes through `GameDecoder`. Minimal resources: one summary thread, idle when there is no work, never raise thread priority, no decoded recordings kept in memory, summaries read only the pages they need.

## Design

```
files::list (header only: game, track, car, start, size, mtime) ──Msg::Listed──> Viewer.files
        └─> SummaryWorker.submit(seq, root, keys)   [1 thread, default priority, blocks when idle]
               cache hits ──Msg::Summaries{batch}──┐
               misses: tl_games::summarize_recording(path) ──Msg::Summary{one}──┤──> Viewer.summaries
               cancelled when a newer seq arrives; paused while a recording is opening
Leaderboard rows = pure fn over (files, summaries, game, track, CarFilter), cached until inputs change
Row click = open_file_at(path, add, Some(RunPick{index, time})) → Msg::Opened → tick only that run
```

## Tasks

| ID | Title | Agent | Wave | After |
|---|---|---|---|---|
| T90 | Summary types, `GameDecoder` hooks, richer `FileInfo`, tl-games wrappers | sonnet · medium | 1 | – |
| T91 | ACR car → class lookup | sonnet · medium | 1 | – |
| T92 | LMU class normalisation | haiku · medium | 1 | – |
| T93 | Open a recording with a chosen run | sonnet · medium | 1 | – |
| T94 | ACR `summarize` (graphics page only) | sonnet · high | 2 | T90, T91 |
| T95 | LMU `summarize` (class from scoring) | sonnet · high | 2 | T90, T92 |
| T96 | Summary worker and JSON cache | opus · high | 2 | T90, T93 |
| T97 | Leaderboard and session row models, date labels | sonnet · medium | 2 | T90 |
| T98 | Side panel UI | opus · high | 3 | T93, T96, T97 |
| T99 | `class` header entry in new recordings | sonnet · medium | 4 | T94, T95 |
| T100 | Docs | haiku · medium | 4 | T98 |

Wave 1 tasks touch separate files and run in parallel. In wave 2, T96 and T97 both add a `mod` line to `apps/tl-viewer/src/main.rs`: merge one, then the other.

### T90: Summary types and decoder hooks
**Files:** `crates/tl-analysis/src/recording.rs`, `crates/tl-analysis/src/lib.rs`, `crates/tl-games/src/lib.rs`, callers of `FileInfo` (e.g. `crates/tl-acr/tests/analysis.rs`, `apps/tl-overlay`).
```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunTime { pub index: usize, pub time: f32 }   // finished runs only

#[derive(Debug, Clone, PartialEq)]
pub struct RecordingSummary {
    pub game: String, pub car: String, pub track: String,
    pub class: Option<String>,      // one of the decoder's car_classes(); None = unknown
    pub start_unix_ms: i64,
    pub run_count: usize,
    pub finished: Vec<RunTime>,     // recording order; time finite and > 0
}
impl RecordingSummary {
    pub fn of(rec: &Recording, class: Option<String>) -> Self;
    pub fn from_runs(header: &Header, runs: impl IntoIterator<Item = (usize, f32, bool)>, class: Option<String>) -> Self;
    pub fn best(&self) -> Option<RunTime>;     // lowest time, first wins a tie (as fastest_finished)
    pub fn stage(&self) -> Option<String>;     // stage_key_of(game, track)
}
```
- `GameDecoder` additions with defaults: `summarize(&self, path) -> Result<RecordingSummary>` (default: `open(path, &[])` + `of(.., None)`), `car_classes(&self) -> &'static [&'static str]` (default `&[]`, display order), `runs_version(&self) -> u32` (default 1; bump when run splitting or finish rules change).
- `FileInfo` gets `car: String`, `track: String`, `start_unix_ms: i64`, still filled by a header-only `read_info`.
- tl-games: `summarize_recording(path) -> Result<RecordingSummary>`, `car_classes(game) -> &'static [&'static str]`, `runs_version(game) -> u32`. Re-export the new types.
- **Tests:** `from_runs` drops unfinished, NaN and zero times; `best` tie rule; `stage()` equals `stage_key_of`; default `summarize` equals `of(open(..))` on a synthetic file.

### T91: ACR car → class lookup
**Files:** new `crates/tl-acr/src/cars.rs`, `crates/tl-acr/src/lib.rs`.
```rust
pub const CLASSES: &[&str] = &["H1","H2","H3","B1","B2","A8","K11","WR","R5","Rally4","Rally2","S"];
pub fn class_of(car: &str) -> Option<&'static str>;
```
- Normalise: lowercase, fold diacritics (š→s, ë/é→e, ...), non-alphanumeric → space, split into words.
- Rules (every word of a rule present in the name), most specific first, from `docs/acr-cars.md`:
  - S: `[delta, s4, evo2]`, `[italtecnica]` (before B1)
  - B1: `[delta, s4]`
  - A8: `[integrale]`, `[impreza]`; B2: `[037]`
  - H1: `[131]`, `[stratos]`, `[quattro]`; H2: `[alpine, a110]`, `[124]`; H3: `[mini, cooper]`, `[fulvia]`, `[gta]`
  - K11: `[306]`; WR: `[206]`, `[xsara]`; R5: `[polo]`; Rally4: `[208]`; Rally2: `[i20n]`, `[fabia]`
- No rule matched: a class word as a whole word (`rally2`, `rally4`, `r5`, `wrc` → WR, `h1`, `h2`, `h3`, `a8`, `k11`). A bare "Group B"/"Gr.B" stays unknown.
- Otherwise `None`. A comment says how to add a car (`tl-dev info <file>` shows the real name).
- **Tests:** the two real names; every car of `docs/acr-cars.md` written as in the doc; unknown and empty names; case and punctuation ignored.

### T92: LMU class normalisation
**Files:** new `crates/tl-lmu/src/classes.rs`, `crates/tl-lmu/src/lib.rs`.
```rust
pub const CLASSES: &[&str] = &["Hypercar","LMP2","LMP3","LMGT3","GTE"];
pub fn normalise_class(raw: &str) -> Option<&'static str>;
pub fn class_from_car(car: &str) -> Option<&'static str>;
```
- `normalise_class`: uppercase, keep letters and digits; contains `HYPER` or equals `LMH`/`LMDH` → Hypercar; contains `LMP2` → LMP2; `LMP3` → LMP3; `LMGT3` or `GT3` → LMGT3; `GTE`/`LMGTE` → GTE; else `None`.
- `class_from_car` (fallback): whole word `LMGT3`, or `LMGT` as the last word → LMGT3; `LMP2`; `LMP3`. Never guess GTE or Hypercar from the car name.
- **Tests:** each mapping; `Aston Martin Vantage AMR LMGT` → LMGT3; `Aston Martin Vantage AMR` → None.

### T93: Open a recording with a chosen run
**Files:** `apps/tl-viewer/src/loading.rs`, `main.rs` (field types), `panels.rs` (only what the type change needs), `tests.rs`.
```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunPick { pub index: usize, pub time: f32 }
impl Viewer {
    pub(crate) fn open_file_at(&mut self, ctx: &egui::Context, path: PathBuf, add: bool, pick: Option<RunPick>);
    // open_file(ctx, path, add) stays and calls open_file_at(.., None)
}
pub(crate) fn pick_run(runs: &[Run], pick: RunPick) -> Option<usize>;
fn show_only(open: &mut Open, i: usize);
```
- `pick_run`: run `index` when finished and its time is within 5 ms of `pick.time`; else the finished run nearest to `time` within 50 ms; else `None`.
- The pick travels with the loading entry and is applied in `Msg::Opened` after `Open::new`: `show_only` (only that run ticked). Not found: keep all runs ticked and show "The chosen run was not found; showing all runs".
- File already open: with `add`, tick that run, no reload; without `add` and it is the only open file, `show_only` and reset the view, no reload.
- **Tests:** `pick_run` exact, shifted index found by time, unfinished run at the index, no match; reopening the open file with a pick does not reload.

### T94: ACR `summarize`
**Files:** `crates/tl-acr/src/analysis.rs`, `crates/tl-acr/tests/analysis.rs`.
- Open, find the graphics page, `scan_pages` with the graphics page as main page and no other pages or channels: the physics page is never decompressed.
- `split_runs` → `RecordingSummary::from_runs(header, ..., cars::class_of(car))`. `car_classes()` → `cars::CLASSES`.
- Share the graphics sample collection with `open` through a helper; `open` behaves as before.
- **Tests:** on the synthetic recording, `summarize` and `open` agree on index, time and finished for every run; `run_count` matches; an unknown car gives `class: None`.

### T95: LMU `summarize`
**Files:** `crates/tl-lmu/src/analysis.rs`, `crates/tl-lmu/tests/analysis.rs`.
- Scan the telemetry and scoring pages, collecting only the samples `split_laps` needs (no positions, no channel columns).
- Class: first non-empty `vehicle_class` read from the scoring frame (`size_of::<Scoring>() + offset_of!(VehicleScoring, vehicle_class)`) → `normalise_class`, else `class_from_car(car)`.
- `car_classes()` → `classes::CLASSES`. Share the sample collection with `open`.
- **Tests:** synthetic recording with class `"GT3"`: laps equal `open`, class LMGT3; empty class with car `"X LMP2"` → LMP2.

### T96: Summary worker and JSON cache
**Files:** new `apps/tl-viewer/src/summaries.rs`; `files.rs`, `loading.rs` (`Msg`), `main.rs`; `crates/tl-settings` (`data_dir()`, used by `AppLog::default_path`).
- `FileEntry` gets `track`, `car`, `start_unix_ms` (from `read_info`), `size`, `mtime_ms`.
- `SummaryWorker { start(tx, ctx, cache_path), idle(), submit(seq, root, Vec<FileKey>), set_paused(bool) }`; `FileKey { path, size, mtime_ms }`.
- Worker loop: block on `recv()`; drain to the newest job; load the cache once; send one `Msg::Summaries { seq, items, done, total }` with every fresh entry; then compute misses one at a time, newest file first. Before each file stop if a newer seq exists; while paused (a recording is opening) wait in 50 ms steps. Each decode inside `catch_unwind`. Send `Msg::Summary { seq, path, result, done, total }` and request a repaint. Errors are cached too. Save every 10 results and at the end (write `.tmp`, then rename). Drop entries under `root` that are not listed; keep entries from other folders.
- Cache: `{ version, entries: [{ path, size, mtime_ms, game, runs_version, summary | error }] }`. Missing, corrupt or old-version file → empty cache. An entry is fresh when size, mtime and the game's `runs_version` match.
- Viewer: `summaries: HashMap<PathBuf, Result<RecordingSummary, String>>`, `summary_progress: (usize, usize)`, `summary_gen: u64` (bumped on every change). Messages with an old seq are ignored. On `Msg::Listed` keep summaries of listed paths only, then submit. `set_paused(!loading.is_empty())` each frame. `for_bench` uses `idle()`.
- Never change thread priority.
- **Tests:** cache round trip; corrupt JSON → empty; staleness on size, mtime or runs_version; pruning keeps other folders; end-to-end on two synthetic ACR files in a temp folder (first run computes 2, second submit is served from cache, a newer seq cancels the older job).

### T97: Leaderboard and session row models, date labels
**Files:** new `apps/tl-viewer/src/leaderboard.rs`, `labels.rs`, `main.rs` (mod line).
```rust
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub(crate) enum CarFilter { #[default] All, Class(String), Car(String) }
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub(crate) struct BoardChoice { pub track: Option<String>, pub filter: CarFilter }
pub(crate) struct Row { car, class: Option<String>, time: f32, gap: f32, path: PathBuf, run: RunPick, start_unix_ms: i64 }
pub(crate) fn tracks(files: &[FileEntry], game: &str) -> Vec<(String, usize)>;   // from headers
pub(crate) fn cars<'a>(s: impl IntoIterator<Item = &'a RecordingSummary>, game: &str, track: &str) -> Vec<String>;
pub(crate) fn rows<'a>(s: impl IntoIterator<Item = (&'a Path, &'a RecordingSummary)>, game: &str, track: &str, filter: &CarFilter) -> Vec<Row>;
pub(crate) struct SessionRow { stage: String, car: String, class: String, date: String, best: String }
pub(crate) fn session_row(f: &FileEntry, s: Option<&Result<RecordingSummary, String>>, offset_s: i64) -> SessionRow;
```
- `rows`: one row per car, its best finished run over all files of that stage (`stage_key_of`); sort by time; `gap = time - first`; a tie goes to the earlier date. Unknown class rows appear only with `All` or their car filter.
- `session_row`: stage/car/date from the header; class and best from the summary; "…" while not computed, "?" for an unknown class, "–" for no finished run or a summary error.
- `labels.rs`: `format_date(unix_ms, offset_s) -> "YYYY-MM-DD HH:MM"` (days-to-calendar conversion, no new dependency); `local_offset_s()` from `tl_win::time::local_time()` vs `SystemTime::now()`, rounded to 15 min; `format_gap(s) -> "+1.234"`.
- **Tests:** best per car across files; unfinished runs ignored; class and car filters; gaps; tie-break; `session_row` states; `format_date` for 1970-01-01, 2024-02-29 and a date with an offset.

### T98: Side panel UI
**Files:** new `apps/tl-viewer/src/recordings_panel.rs`; `panels.rs`, `main.rs`, `tests.rs`.
- `recordings_panel(ui)`: heading "Recordings", folder row as today, tab row `selectable_value` "Last sessions" | "Leaderboard" (pattern of `settings.rs` `tab_bar`), progress line "Reading run times: n/N" with a spinner while incomplete.
- **Last sessions:** game filter (All/ACR/LMU) as today; striped `Grid` in a `ScrollArea`, newest first, columns `+ | Stage/Track | Car | Class | Date | Best` from `session_row`. No file names; the tooltip shows file name, path, number of finished runs. Clicking the row opens the file (`open_file`, all runs ticked). "+" compares (enabled only for the same stage), context menu "Use as overlay reference", rows of other stages drawn weak.
- **Leaderboard:** game buttons (`tl_games::GAMES`, no "All"); required `ComboBox` "Stage" (ACR) / "Track" (LMU) with recording counts; filter `ComboBox`: "All cars", classes from `tl_games::car_classes`, separator, cars on this stage. Striped `Grid`: `+ | # | Car | Class | Time | Gap | Date`. Clicking a row → `open_file_at(path, false, Some(run))`; "+" → `open_file_at(path, true, Some(run))`, enabled only for the same stage; same context menu. Empty states: "Choose a stage", "No finished runs yet", "Reading run times…". Rows cached by `(summary_gen, game, track, filter)`.
- `ViewerState` (`#[serde(default)]`): `side_view: SideView { Sessions, Leaderboard }`, `board_game: Option<String>`, `boards: HashMap<String, BoardChoice>`. Old saves still load.
- **Tests:** an old `ViewerState` JSON loads; a headless `draw` in both views does not panic; with seeded files and summaries the leaderboard has one row per car.

### T99: `class` header entry in new recordings
**Files:** `crates/tl-format/src/lib.rs` (`meta::CLASS = "class"`), `crates/tl-acr/src/source.rs`, `crates/tl-lmu/src/source.rs`, both `analysis.rs`.
- ACR `session_meta` writes `cars::class_of(car)` when known; LMU writes `normalise_class` of the player's scoring `vehicle_class`.
- Both `summarize` prefer the header class when present.
- **Tests:** the existing `session_meta` tests with a known car and class.

### T100: Docs
**Files:** `docs/architecture.md`, `.claude/skills/review-agent-task/SKILL.md`.
- "What a game provides": `summarize`, `car_classes`, `runs_version` (bump on run splitting changes).
- A short "Viewer recordings panel" section: worker, cache location, cancellation, pausing; ACR class table in `tl-acr/src/cars.rs` and how to add a car.
- Add this plan to the skill's list of plans.

## Checks
1. `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`. The architecture test passes.
2. Manual, on a real recordings folder:
   - progress counts to the number of files and the cache file appears; after a restart times show at once;
   - an ACR stage shows one row per car with the right class, the time matches `tl-dev runs <file>`;
   - LMU Monza shows the Aston Martin as LMGT3;
   - clicking a row opens the file with only that run ticked; "+" adds a run to the comparison;
   - summarising uses at most one core and returns to idle.

## Results

All tasks T90 to T100 are done.

- T97: `tracks` and `session_row` take plain values instead of `FileEntry`.
- T98: the panel hides low-priority columns when it is narrow. The tooltip shows everything. `FileEntry.label` is removed.
- T99: the tests cover the summarize header preference. `session_meta` needs live shared memory, so it is not tested directly.
