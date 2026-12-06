# Overlay creator plan (custom widgets from live game data)

Saved as `docs/overlay-creator-plan.md` after approval (in English, same format as `docs/gui-performance-plan.md`). Tasks refer to functions and types, not line numbers. Next free ID: T46.

## Context

**Today:** one overlay only, the time delta. `tl-overlay.exe` (separate process, Win32 GDI, no egui) reads the game through `tl_live::LiveSource`, which only exposes timing (`LiveState`: driving, session, run time/distance). `OverlaysSection` has one field (`delta`), `app.rs` has one `OverlayWindow`, `OverlaysTab::show` takes `&mut DeltaOverlay`, `save_delta_placement` is hard-wired.

**Goal:** users build their own widgets from the data the games publish, with four element kinds: value/text, bar/gauge, trace graph, shift lights. Decisions taken with the user:
- A **widget is a panel**: one on-screen window holding several elements laid out inside it. The time delta becomes one widget among others.
- The **editor is a separate viewer window** (own egui viewport), not part of Settings.
- The editor supports **simple channel arithmetic**: channel − channel, channel × channel, `+ − × ÷` with constants, parentheses (e.g. `throttle - brake`, `speed_kmh / 3.6`, `rpm / max_rpm * 100`).
- The Settings **Overlays tab is reorganised**; the **"Position and look"** section stays and places **every** widget (delta and custom).
- **All commits go to the branch `overlay-creator` only** (created from `devel`); nothing is committed to `devel` or `main`.

**Principles (from project goals):** minimal resources in the overlay: read only pages that an enabled widget of the running game needs, decode only bound channels, evaluate expressions only for enabled widgets, skip redraws when the drawn content is unchanged, no per-tick allocations, never raise thread priority. The overlay never touches the logger's recording.

**Out of scope:** per-pixel transparent backgrounds (GDI text does not write alpha: every widget keeps a panel background with opacity, like the delta), LMU scoring-page channels, images/icons, scripting (loops, conditions, functions beyond the list below).

## Design

### Data path (overlay process)
```
LiveSource::read_page(page, buf) ──> LiveValues (tl-live) ──────────────> tl_widgets::build(widget, values) ──> DisplayList
   (raw bytes, per game)              Channel::value(), computed channels       pure, quantised, PartialEq          │
                                      (Expr::eval), history rings for graphs                                        ▼
                                                                          GDI executor (tl-overlay) / egui executor (viewer)
```
- **Channel catalogue without a file:** `GameDecoder::live_channels() -> Vec<Channel>` (default empty): ACR physics + graphics + static pages (`page_channels`), LMU telemetry (`telemetry_channels`). `Channel.page` already matches `PageDesc.name`.
- **Common channels** so one widget works in every game: `tl_analysis::CommonChannel { Speed, Gear, Rpm, MaxRpm, Throttle, Brake, Clutch, Steering, Fuel, ... }` and `GameDecoder::common_channel(c) -> Option<&'static str>` (default `None`).
- **Element source:** `Source::Common(CommonChannel) | Source::Channel { game, name } | Source::Computed(name) | Source::Timing(TimingValue)`.

### Channel arithmetic (computed channels)
- A widget owns a list of named computed channels: `Widget.computed: Vec<Computed { name, formula: String }>`. Any element can bind to `Source::Computed(name)`, so one formula is reused by several elements (value + bar + graph).
- Formula language (parsed in `tl-widgets`, recursive descent, no new dependency):
  - operands: number constants (`3.6`, `-1`), common channels by name (`speed`, `throttle`, `rpm`, `max_rpm`), game channels in braces (`{wheel_load FL}`), other computed channels by name;
  - operators `+ - * /`, unary minus, parentheses; functions `abs`, `min(a, b)`, `max(a, b)`, `clamp(x, lo, hi)`;
  - precedence as usual; results are `f32`.
- Stored as text in the config (readable, hand-editable), parsed once at load into `Expr` (tree: `Const | Source | Neg | Bin(op, a, b) | Call(fn, args)`).
- Evaluation: `Expr::eval(&dyn Fn(&Source) -> Option<f32>) -> Option<f32>`; a missing channel, division by zero or a non-finite result gives `None` (drawn as "–").
- Validation: unknown names, syntax errors (with column), cycles between computed channels and depth > 16 are rejected with a message in the editor; the overlay skips invalid ones and logs once.
- `Widget::required_sources()` expands computed channels down to their leaves, so `LiveValues` only reads what formulas need. Graph history is kept for the computed value itself.

### Model (new shared crate `crates/tl-widgets`, game-neutral, serde)
```rust
pub struct Widget { id: u32, name: String, enabled: bool, games: Vec<String> /* empty = all */,
    size: (f32, f32) /* design units */, background: Rgba, radius: f32, redraw_hz: u8,
    computed: Vec<Computed>, elements: Vec<Element> }   // placement + opacity live next to it in tl-settings
pub struct Element { rect: URect, kind: ElementKind }
pub enum ElementKind { Label{..}, Value{source, format, px, bold, align, colours: Vec<Threshold>},
    Bar{source, min, max, orientation, colours}, Graph{sources: Vec<(Source, Rgb)>, seconds, min, max},
    ShiftLights{count, first_pct, last_pct, flash_pct, colours} }
pub enum DrawOp { Rect{r, color, radius}, Text{r, text, px, bold, color, align},
    Polyline{points, color, width}, Circle{c, radius, color} }
pub fn build(w: &Widget, v: &dyn Values, unit: f32) -> DisplayList   // pure, unit-tested
```
Values are quantised to their display precision before building, so `DisplayList: PartialEq` replaces the `DeltaFrame` redraw test. The delta widget is ported to the same display list, so the viewer can preview every widget with real content.

### Config
`OverlaysSection { delta: DeltaOverlay, widgets: Vec<CustomWidgetConfig> }` → `[[overlays.widgets]]`, where `CustomWidgetConfig { #[flatten] widget, #[flatten] placement, opacity }`. `WidgetId { Delta, Custom(u32) }`; `save_widget_placement(path, WidgetId, Placement)` replaces `save_delta_placement`. `size_px(units, scale, dpi)` becomes a free function used by both kinds. Old config files load unchanged.

### Overlays tab (reorganised)
```
Widgets
  [x] Time delta      built-in   all games   [Options ▾]
  [x] Pedals          custom     all games   [Edit…] [Duplicate] [Delete]
  [ ] RPM lights      custom     LMU         [Edit…] [Duplicate] [Delete]
  [New widget…] [Import…] [Export…]
Position and look                 (kept, now for every widget)
  Widget    [combo: selected widget]  (also chosen by clicking it in the thumbnail)
  Monitor   [combo]          Position  X % Y %   [6 presets]
  [thumbnail: all enabled widgets on this monitor drawn with real content, selected one outlined, any can be dragged]
  Size / Opacity             (of the selected widget)
  [Position all on screen…] [Save and show test overlay]
Time delta options (collapsing: Reference, Show)
```

### Editor window (viewer viewport "Overlay editor")
Left: element palette, element list (order = draw order) and the **Computed channels** list (add / rename / delete; formula field with live parse result, error marker, current sample value; "Insert channel…" picker inserts `{name}`). Centre: canvas in design units with zoom, grid and snapping; drag/resize elements; drawn by the egui executor. Right: properties of the widget or selected element; channel picker = common channels, computed channels, then the game's channel tree (reuse `group_channels`). Preview data: animated sample values, or a recording (T58). Undo/redo by snapshots (widgets are small). Save writes `config.toml` through `Config::edit` and signals the overlay.

## How the plan is run
- Create the branch `overlay-creator` from `devel` (`d58a839` at the time of writing). **Every commit of this plan goes to `overlay-creator`**; never commit or merge into `devel` or `main` (merging the finished branch is the user's decision).
- **Every task is done by its own subagent** (Agent tool, `isolation: "worktree"`, worktree based on the current `overlay-creator` head), with the model and effort from the "Agent" column. Tasks in the same wave run in parallel.
- **Subagents do not commit.** They leave their changes uncommitted in the worktree and report. The main session reviews each one with the `review-agent-task` skill, applies the diff to `overlay-creator` and commits it there as one commit per task (`T49: channel arithmetic ...`). The temporary worktree is then removed; no other branch is kept or pushed.
- If a review finds problems, the same subagent is resumed (SendMessage) with the findings, instead of starting a new one.
- Agent rules block (pasted at the top of each task prompt): repo path and worktree; read `docs/architecture.md` and this file's Context + Design; do only the task, skip and report anything that does not match; British spelling; `// SAFETY:` comments on unsafe blocks; no new external dependencies; never raise thread priority; do not commit; finish with `cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`; report files changed, items skipped, test summary.

### Waves (parallel groups)
| Wave | Tasks | Starts when |
|---|---|---|
| 1 | T46, T47, T48 | branch created |
| 2 | T49, T52, T53 | T48 committed |
| 3 | T50, T51 | T46, T47, T49 committed (T51 only needs T48) |
| 4 | T54, T55 | wave 3 committed |
| 5 | T56, T57 | T55 committed |
| 6 | T58, T59, T60 | wave 5 committed |
| 7 | T61 | all committed |

Tasks of one wave touch different files (see the Files column); where two touch the same crate's `lib.rs` (module lines only), the second one is applied after the first is committed.

### Model and effort choice
| Agent | Used for | Why |
|---|---|---|
| `opus` · high | T47, T51, T54, T57 | unsafe shared memory, the core builder, the multi-window message loop, the large editor UI: hard to get right, expensive to review again |
| `sonnet` · high | T49, T50, T52, T56, T58 | well-specified but tricky logic (parser, evaluation order, AA rasteriser, drag/selection UI, recording playback) |
| `sonnet` · medium | T46, T48, T60 | plain types and mappings with clear tests |
| `haiku` · medium | T53, T55, T59, T61 | small, mechanical: serde config, executor mapping, templates, docs |

## Task overview

| ID | Title | Size | Agent | Wave | After | Files |
|---|---|---|---|---|---|---|
| **Phase 1: data** |||||||
| T46 | Channel catalogue and common channels per game | M | sonnet · medium | 1 | – | `tl-analysis/channel.rs`, `recording.rs`; `tl-acr`, `tl-lmu` `analysis.rs`/`channels.rs` |
| T47 | Live raw pages from `LiveSource` | M | opus · high | 1 | – | `tl-live/source.rs`, `tl-acr/live.rs`, `tl-lmu/live.rs` |
| T48 | Widget model crate `tl-widgets` (types, serde) | M | sonnet · medium | 1 | – | new `crates/tl-widgets`, `tl-games/tests/architecture.rs` |
| T49 | Channel arithmetic: formula parser, `Expr`, evaluation, validation | M | sonnet · high | 2 | T48 | `tl-widgets/expr.rs` |
| T50 | `LiveValues`: resolve, read, decode, computed channels, history | M | sonnet · high | 3 | T46, T47, T49 | `tl-live/values.rs` |
| **Phase 2: drawing and config** |||||||
| T51 | Display list builder for all element kinds + delta port | L | opus · high | 3 | T48 | `tl-widgets/build.rs`, `tl-overlay/widgets/delta.rs` |
| T52 | Canvas primitives (rounded rect, AA polyline, circle) + GDI executor | M | sonnet · high | 2 | T48 | `tl-win/overlay/canvas.rs`, `tl-overlay/widgets/mod.rs` |
| T53 | Config: `[[overlays.widgets]]`, `WidgetId`, generic placement save | S | haiku · medium | 2 | T48 | `tl-settings/overlay_config.rs` |
| **Phase 3: overlay process** |||||||
| T54 | Multi-window overlay app | L | opus · high | 4 | T50–T53 | `tl-overlay/app.rs`, `tl-logger/tray/overlay.rs` |
| **Phase 4: viewer** |||||||
| T55 | egui executor and widget preview | S | haiku · medium | 4 | T51 | `tl-viewer/widget_preview.rs` |
| T56 | Overlays tab reorganisation, "Position and look" for all widgets | M | sonnet · high | 5 | T53, T55 | `tl-viewer/overlays_tab.rs`, `settings.rs` |
| T57 | Overlay editor window (incl. computed channels panel) | L | opus · high | 5 | T46, T49, T55 | `tl-viewer/overlay_editor/*`, `main.rs` |
| **Phase 5: extras** |||||||
| T58 | Editor preview from a recording | M | sonnet · high | 6 | T57 | `tl-viewer/overlay_editor/preview.rs` |
| T59 | Templates, import/export | S | haiku · medium | 6 | T56, T57 | `tl-widgets/templates.rs`, `overlays_tab.rs` |
| T60 | Timing values as sources | S | sonnet · medium | 6 | T50 | `tl-live/values.rs`, `tl-widgets` |
| T61 | Docs | S | haiku · medium | 7 | all | `docs/architecture.md`, README |

---

### T46: Channel catalogue and common channels · M
**Steps:**
1. `tl_analysis::CommonChannel` (enum, serde, `ALL`, `key()` = formula name such as `max_rpm`, `label()`, `unit()`): Speed, Gear, Rpm, MaxRpm, Throttle, Brake, Clutch, Steering, Fuel, WaterTemp (only what both games publish).
2. `GameDecoder::live_channels(&self) -> Vec<Channel>` and `common_channel(&self, CommonChannel) -> Option<&'static str>`, both with defaults.
3. ACR: physics + graphics + static via `page_channels`; LMU: `telemetry_channels()`. Fill the common maps.
4. Gear label helper (R/N/1..) in `tl_analysis::units`.
**Tests:** every common name resolves to a channel of `live_channels()` for both games; names unique per game.

### T47: Live raw pages · M
**Steps:**
1. `LiveSource` default: `fn read_page(&mut self, page: &str, buf: &mut Vec<u8>) -> bool { false }` (copies the latest consistent page; reuses `buf`).
2. ACR: the existing maps (`copy_consistent`, `packet_id`); LMU: `copy_stable` on the player's telemetry record (`player_index`).
3. Only called for pages a widget needs; no allocation once `buf` has grown.
**Tests:** with the simulator mappings (`--sim`, `tlsim_*`): read bytes decode to the values the simulator wrote.

### T48: Widget model crate · M
**Steps:** create `crates/tl-widgets` (shared crate: serde, `tl-analysis` for `CommonChannel`). Types from the Design section: `Widget` (incl. `computed`), `Element`, `ElementKind`, `Source`, `Computed`, `Format` (decimals, prefix, suffix, gear/time styles), `Threshold { at, color }`, `Rgb/Rgba`, `URect`, `DrawOp`, `DisplayList`, trait `Values { fn get(&self, &Source) -> Option<f32>; fn history(&self, &Source) -> &[f32]; }`. Add the crate to the shared list in `tl-games/tests/architecture.rs`.
**Tests:** TOML round trip of a widget with every element kind and a computed channel; unknown fields ignored, missing fields defaulted.

### T49: Channel arithmetic · M
**Steps:**
1. `tl_widgets::expr`: tokenizer + recursive-descent parser for the language in Design → `Expr`; `ParseError { column, message }`.
2. `Expr::eval(&self, get: &dyn Fn(&Source) -> Option<f32>) -> Option<f32>` (no allocation; `None` on missing input, ÷0, NaN/inf).
3. `Expr::sources()` (leaves); `Widget::compile(&self) -> CompiledWidget` resolves computed names, detects cycles and depth > 16, returns per-channel errors; `required_sources()` expands to leaves.
4. `Expr::to_formula()` (pretty print) for round trips.
**Tests:** precedence (`1 + 2 * 3`), unary minus, parentheses, functions, braces with spaces (`{wheel_load FL}`), errors with column, ÷0 → `None`, cycle `a = b + 1; b = a` rejected, parse → print → parse equality.

### T50: LiveValues · M
**Steps:** `tl_live::LiveValues` implements `tl_widgets::Values`. `set_needs(game, &[CompiledWidget])` resolves leaf `Source`s → `Channel` via `live_channels`/`common_channel`, groups by page. `update(&mut dyn LiveSource)` reads only the needed pages into reused buffers, decodes leaves, then evaluates computed channels in dependency order; pushes into fixed-size rings for graph sources (capacity = seconds × tick Hz). Unresolved sources give `None`.
**Tests:** fake `LiveSource` with byte pages; only needed pages are read; computed `throttle - brake` and `speed / 3.6` give expected values; ring wraps.

### T51: Display list builder · L
**Steps:** `tl_widgets::build(widget, values, unit, edit, phase)` for Label, Value (format, thresholds), Bar (horizontal/vertical, thresholds), Graph (polyline per source, min/max, grid lines), ShiftLights (lit count from rpm/max_rpm or any source with 0..100 %, colours, flash at `flash_pct` toggled by `phase`). Quantise values to display precision. Edit mode adds an outline. Port `widgets/delta.rs` to emit the same `DrawOp`s (`delta_layout` stays the source of sizes).
**Tests:** golden display lists per element kind; a change below display precision gives an equal list; delta output matches the old layout rectangles.

### T52: Canvas primitives + GDI executor · M
**Steps:** in `Canvas`: `fill_round_rect`, anti-aliased `polyline` and `fill_circle` drawn straight into the DIB bits (after `GdiFlush`, before `finish`); text stays GDI. `tl-overlay/widgets/mod.rs::paint(&DisplayList, &mut Canvas, opacity, radius)`.
**Tests:** pixel checks like `draws_into_the_canvas`.

### T53: Config · S
**Steps:** `OverlaysSection.widgets: Vec<CustomWidgetConfig>`; `any_enabled()` covers them; `WidgetId`; `save_widget_placement(path, WidgetId, Placement)` (delta keeps its TOML keys); `size_px(units, scale, dpi)` free function; `clamped()` for custom widgets (sizes, opacity, `redraw_hz` 5..=30); `next_widget_id()`.
**Tests:** old config loads; `[[overlays.widgets]]` round trip incl. formulas; placement save touches only that widget.

### T54: Multi-window overlay app · L
**Steps:**
1. `App` holds `Vec<Slot { id: WidgetId, compiled, window, canvas, shown: Option<(DisplayList, i32, i32)>, drawn_at }>`; `reload_settings` compiles widgets (invalid computed channels logged once) and reconciles slots (create/destroy windows by id).
2. Per tick: `LiveValues::set_needs` from enabled widgets whose `games` match the running game; `update`; build and present each slot; per-slot redraw cap from `redraw_hz` (delta keeps 10 Hz).
3. Tick interval while driving = fastest enabled `redraw_hz` (max 30 Hz, default 20); thread priority unchanged.
4. Edit mode: all slots interactive; `WindowEvent::Moved/Scale` from a slot's window saves that slot's placement. Preview shows all enabled widgets with sample values.
5. Logger: check `tray/overlay.rs` still starts/stops on `any_enabled()`.
**Tests:** slot reconciliation (pure part), tick interval table.
**Manual check (user):** two widgets + delta in ACR; drag each in edit mode; `tl-overlay` CPU in Task Manager stays near the delta-only level.

### T55: egui executor · S
**Steps:** `widget_preview.rs`: draw a `DisplayList` into an `egui::Painter` at any scale; load `segoeui.ttf`/`segoeuib.ttf` from `C:\Windows\Fonts` as an extra font family when present, so previews match GDI. `SampleValues` (animated sine per leaf source within its range; computed channels evaluated with the same `Expr::eval`).

### T56: Overlays tab reorganisation · M
**Steps:** layout from Design. Widget list with enable, edit (opens the editor on that widget), duplicate, delete (confirm). "Position and look" works on the selected `WidgetId`: monitor, X/Y, presets, size, opacity; thumbnail draws every enabled widget on that monitor with `widget_preview`, selected one outlined, clicking selects, dragging moves only the widget under the pointer. Delta's Reference/Show move into a collapsing "Time delta options". `follow_edit` reloads all placements. `validate`/`defaults` cover widgets (invalid formulas block Save with a message).
**Manual check (user):** drag several widgets in the thumbnail; "Position all on screen…" moves all real windows.

### T57: Overlay editor window · L
**Steps:** separate viewport opened from the Overlays tab (`show_viewport_immediate`), state `OverlayEditor { draft: Widget, selected, undo, redo, game }`. Panels as in Design, incl. the Computed channels panel (formula field re-parsed on change, error underline at the column, live value from `SampleValues`, "Insert channel…" picker). Element move/resize with handles, snapping to a 2-unit grid and to other elements' edges, arrow keys nudge. Property editors per kind; channel picker lists common, computed and game channels. Save → `Config::edit` + overlay settings event; closing with unsaved changes asks.
**Tests:** pure helpers (snapping, resize clamping, undo stack, rename of a computed channel updates references).

### T58: Preview from a recording · M
Pick a `.tlr`; decode the leaf channels with `Channel::value` over its frames (reuse `Preloader`/`ChannelSource`), evaluate computed channels per frame; play/scrub slider feeds `Values` (graph history from frames before the cursor).

### T59: Templates, import/export · S
Built-in templates as TOML strings in `tl-widgets` (Speed + gear, Pedals bars + trace, RPM shift lights with `rpm / max_rpm * 100`, Tyre temps). Export/import one widget as `.toml` (new id on import).

### T60: Timing values as sources · S
`Source::Timing(Delta | Predicted | RunTime | Reference)` filled from `DeltaTracker::view()` in `LiveValues`; usable in formulas (`delta`, `run_time`); "time"/"delta" format styles.

### T61: Docs · S
`docs/architecture.md`: overlay section (crates, data path, new widget = no code), fix the outdated `tl-win/src/overlay.rs` path; user notes on the editor and the formula language.

## Not planned (on purpose)
| Item | Why |
|---|---|
| Transparent widget background | GDI text writes no alpha; would need a different text renderer |
| Conditions, loops, user functions in formulas | Simple arithmetic was asked for; keeps evaluation cheap and safe |
| Drawing inside the game (injection) | Against the project's rules; windowed/borderless only |
| LMU scoring-page channels | Not in the channel tables today; later task |

## Verification
- After every task: `cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (architecture test covers the new crate); `git branch --show-current` is `overlay-creator` before each commit.
- End-to-end (user): in the editor create a widget with a value, a bar, a graph and shift lights, plus a computed channel `throttle - brake` shown as a bar and `speed / 3.6` as a value; save, enable; run ACR (and LMU) in borderless: live values while driving, hidden in menus; a formula with a missing channel shows "–"; "Position all on screen…" drags every widget; the Settings thumbnail shows the same positions; an old `config.toml` with only `[overlays.delta]` still works; `tl-overlay` CPU stays low with widgets disabled (no pages read).

## Follow-up: steering wheel element (T62–T65)

### Context
The user wants a steering wheel that turns with the telemetry, as a new element kind in custom widgets. The wheel turns by `steering × lock / 2` (steering is -1..1 in both games, lock = lock-to-lock degrees of the car).

Where the lock comes from (researched):
- **LMU:** published live in telemetry, `visual_steering_wheel_range` (f32, degrees, `crates/tl-lmu/src/layout.rs`, offset 660; also `physical_steering_wheel_range`). Not exposed as a channel yet. Works for every car automatically.
- **ACR:** not in shared memory (`Static` has no steering field). Car data is in encrypted UE5 `.pak/.ucas`; the setup save (`%LOCALAPPDATA%\acr\Saved\SaveGames\CarSetupsDataSaveSlot.sav`) has no lock; no public per-car list exists. **Decision (user): a per-car table in settings** `car_model → degrees` (ACR `Static.car_model`, the same string recordings store as `meta::CAR`), with the element's own default (540°) for unknown cars.
- Look (user): rim + spokes only (no angle text, no colour thresholds).

Precedence of the lock: game telemetry (if > 0) → per-car table → element's `lock_deg`.

### Tasks

| ID | Title | Agent | Wave | Files |
|---|---|---|---|---|
| T62 | `CommonChannel::SteeringLock`, LMU channel, ACR steering range check | sonnet · medium | 1 | `tl-analysis/common.rs`, `tl-lmu/{channels,analysis}.rs`, `tl-acr/{analysis,layout}.rs`, `tl-widgets/sample.rs` |
| T63 | Car name from `LiveSource`, per-car lock table, fallback in `LiveValues`, overlay wiring | sonnet · high | 2 | `tl-live/{source,values}.rs`, `tl-acr/live.rs`, `tl-settings/overlay_config.rs`, `tl-overlay/app.rs` |
| T64 | `ElementKind::SteeringWheel`: model, builder, editor, template | sonnet · high | 2 | `tl-widgets/{widget,build,templates}.rs`, `tl-viewer/overlay_editor/{model,properties,computed}.rs` |
| T65 | "Steering lock per car" table in the Overlays tab + docs | sonnet · medium | 3 | `tl-viewer/overlays_tab.rs`, `settings.rs`, `docs/overlay-widgets.md`, `docs/architecture.md` |

#### T62
1. `CommonChannel::SteeringLock` ("steering_lock", "Steering lock", unit "°", doc: lock-to-lock wheel rotation in degrees); add to `ALL`.
2. LMU: channel `steering_wheel_range` from `visual_steering_wheel_range` (f32, "°") in `channels.rs`; `common_channel(SteeringLock) => "steering_wheel_range"`. ACR: `None`.
3. Adjust the "every common channel resolves" tests to allow `SteeringLock` missing in ACR.
4. `SampleValues`: `SteeringLock` → constant 540.
5. ACR `steer_angle`: layout comment says "Radians", the common mapping assumes -1..1. Check the max |steer_angle| in a real ACR recording (`tl-dev` or a quick test over a `.tlr` in the user's output folder); fix the layout doc comment, or add a scale if it really is radians. Report the finding.

#### T63
1. `LiveSource::car(&mut self) -> Option<String>` (default `None`), called with `track()` on session change. ACR: `wstr(&statics.car_model)`. LMU: `vehicle_name` (not needed for the lock, but keeps it game-neutral).
2. Settings: `OverlaysSection.steering_locks: Vec<SteeringLock { game: String, car: String, degrees: f32 }>` (`[[overlays.steering_locks]]`), `clamped` 90..=1440, lookup `steering_lock(game, car) -> Option<f32>`. Old files load unchanged.
3. `LiveValues::set_fallback(CommonChannel, Option<f32>)`: used when the common channel is unmapped, missing, or ≤ 0. Graph history and formulas see the same value.
4. Overlay `app.rs`: on session change/reload, look up the table with `(game_id, car)` and set the `SteeringLock` fallback; clear it on detach.
**Tests:** table lookup + TOML round trip; `LiveValues` fallback vs telemetry precedence with the fake source.

#### T64
1. `ElementKind::SteeringWheel { source (default common steering), lock_source: Option<Source> (default common steering_lock, `opt_source`), lock_deg: f32 = 540, color: Rgb = white, marker: Rgb = red-orange, rim_width: f32 = 4 }`; add to `Widget::sources()`.
2. Builder in `build.rs`: angle = `clamp(steer, -1, 1) × lock / 2` where lock = `lock_source` value if > 0 else `lock_deg`; quantise angle to 0.5° (equal lists → no redraw). Draw with existing ops only, rotated about the rect centre (diameter = min(w, h) − rim_width): rim as closed `Polyline` (48 segments), 3 spokes (left, right, bottom) as `Polyline`s, hub `Circle`, top-centre marker as a short thick `Polyline` in `marker`. Missing steering → wheel at 0°. No new `DrawOp`, so both executors need no change.
3. Editor: palette entry "Steering wheel" (default 100×100), properties (steering source, lock source, default lock °, colours, rim width), `computed.rs` rename handling for both sources.
4. Template "Steering wheel" in `templates.rs` (wheel + small throttle/brake bars).
**Tests:** angle for steer 0 / 1 / -0.5 with lock 540 and 900 (marker position); lock source missing → `lock_deg`; tiny steering change below 0.5° → equal display list; TOML round trip.

#### T65
1. Overlays tab, collapsing "Steering lock per car": rows (game combo, car text, degrees drag 90–1440, delete), "Add". Car names suggested from the recordings' `meta::CAR` if the viewer already has them indexed; otherwise free text. Saved through `Config::edit`; overlay reloads.
2. Docs: `docs/overlay-widgets.md` (element table row, `steering_lock` common channel: LMU from telemetry, ACR from the table; precedence), `docs/architecture.md` (`LiveSource::car`), plan Results rows.

### Verification
- After each task: `cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`; `git branch --show-current` = `overlay-creator` before commit.
- Manual (user): editor shows the wheel turning with sample values; LMU: wheel reaches full lock exactly when the in-game wheel does, for two cars with different locks; ACR: add the car to the table, the wheel matches the in-game wheel at full lock; unknown ACR car uses 540°.

## Results

Filled in by the reviewer after each task.

| ID | Commit | Notes |
|---|---|---|
| T46 | 987db69 | Common channels per game; groundwork `CommonChannel` in 63ee9fb done by the main session; LMU Steering not mapped (unit %) |
| T47 | 89a2106 | Live raw pages; interrupted by a usage limit, finished by the reviewer |
| T48 | 0ddcf73 | Widget model crate `tl-widgets` |
| T49 | 193d7b9 | Channel arithmetic: formula parser and evaluation |
| T50 | 12a9487 | `LiveValues`: needed pages, computed channels, history |
| T51 | 2cf81e0 | Display list builder for all element kinds; delta ported |
| T52 | cdbabc8 | Canvas primitives and GDI executor |
| T53 | d7df414 | Config: `[[overlays.widgets]]`, `WidgetId`, placement save |
| T54 | 989cd72 | Multi-window overlay app |
| T55 | ac59b1c | egui executor and widget preview |
| T56 | 797638f | Overlays tab reorganisation; delta in the thumbnail is a stand-in box |
| T57 | 7779a79 | Overlay editor window; interrupted by a usage limit, finished by a sonnet agent |
| T58 | 7d9f8ac | Editor preview from a recording; covers only the recorded channel page |
| T59 | 1d12759 | Templates, import and export |
| T60 | 9f7c6bf | Timing values as sources |
| T61 | docs | Docs: `architecture.md`, `overlay-widgets.md`, README |
| T62 | 26905ff | ACR `steer_angle` measured -1..1 in real recordings (not radians); sign not verified |
| T63 | a91342d | `LiveSource::car`, `[[overlays.steering_locks]]`, `LiveValues::set_fallback`; overlay wiring not tested in a game |
| T64 | 42b1573 | Steering wheel element (rim, 3 spokes, hub, top marker), editor properties, template |
| T65 | see git log | "Steering lock per car" in the Overlays tab, saved with Save; car names come from the recordings open in the viewer (button per car), else free text; rows without a car block Save |
