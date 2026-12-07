# GUI polish plan (T116–T127): one consistent look, every feature kept

## Context

The viewer runs on egui's default look and follows the Windows light/dark setting, but about 40 hard-coded chrome colours only work on a dark background. The same concept is drawn in many ways:
- error red: 3 versions;
- warning: 5 versions;
- success green: 3 versions;
- section headers: `heading` / strong label / plain or strong `CollapsingHeader`;
- tabs: `selectable_value` with strong text, plain, or radios;
- form grids: 3 different spacings;
- buttons: small and normal mixed for the same action, Delete/Trim/Discard have no danger style, and there are no icons (corner arrows are painted triangles).

The tray and the in-game overlay have their own palettes. The built-in delta widget already reuses the run colours by hand.

Goal: one dark "motorsport" theme (graphite background, one accent colour, clear section headers, rounded cards), shared UI components, and icons, applied to the viewer, the overlay editor, the in-game overlay templates and the tray. **No feature is removed and no behaviour changes**, apart from the forced dark theme.

User decisions:
- **Scope: everything.** That means the viewer and its editor, the overlay (templates and the delta widget) and the tray.
- **Style: dark, motorsport.** The theme is always dark and no longer follows the Windows setting.
- **An icon font is allowed** as a new dependency (`egui-phosphor`, viewer only).

Fixed constraints:
- **Data colours keep their values:** `RUN_COLORS`, `UNFINISHED`, `FASTEST`, `GAIN`/`LOSS`, `PLAYHEAD`, `EDIT_OUTLINE`, and everything `widget_preview::paint_list` paints, which must match the GDI overlay.
- No change to TOML keys, the `.tlr` format, saved user widgets or keyboard shortcuts.
- Chrome constants stay separate from data constants, even when the value is equal. For example `DROP_LINE` equals `RUN_COLORS[0]` and the update-button green equals `GAIN`.

## How the plan is run

The plan runs the same way as `docs/simplify-plan.md`:
- Each task is one subagent with `isolation: "worktree"`, and its first step is `git reset --hard <GUI-revamp sha>`.
- The main session reviews each result with `review-agent-task` and commits `T1xx: <title>` on the `GUI-revamp` branch (merged into `devel` when the plan is done).
- The standard rules block from simplify-plan is pasted into each prompt, with one change: "Add no new dependencies" becomes "except egui-phosphor in T117".
- `review-agent-task` knows this plan (`docs/gui-polish-plan.md`).

Waves:
- **Wave 1 (one after another):** T116 → T117 → T118, the foundation.
- **Wave 2 (in parallel, disjoint files):** T119, T120, T121, T122, T123, T124.
- **Wave 3 (in parallel):** T125, T126, then T127 (docs).

### Model and effort choice

The scale is the one in `docs/cleanup-plan.md`:
- `opus·high` for the shared core used by every other task;
- `sonnet·high` for UI with a real regression risk;
- `sonnet·medium` for well-described local changes;
- `haiku` for mechanical work and docs.

| ID | Agent | Why |
|---|---|---|
| T116 | opus · high | Sets the look of the whole app (Visuals, spacing, fonts) and the chrome/data colour split. Every later task builds on it, and a wrong choice here repeats everywhere. |
| T117 | sonnet · medium | Picks the right dependency version, registers a font and re-exports names. Local, but needs judgment if no version matches egui 0.38. |
| T118 | opus · high | The API of shared components used by six parallel tasks. It must be stable before wave 2, because a redesign later would mean conflicts in every file. |
| T119 | sonnet · high | The most visible screen: four files, update-button states, keyboard shortcuts, and the corner-arrow change with its tests. |
| T120 | sonnet · high | A hand-painted table with columns that drop out as the panel narrows. Easy to break the layout maths. |
| T121 | sonnet · high | Plot layout is guarded by the 0.5 px reserve test and the plot-drag bench. Chrome only, but close to fragile code. |
| T122 | sonnet · medium | One file with clear swaps (tabs, sections, Trim confirmation, footer). |
| T123 | sonnet · medium | Small files and clear swaps. The thumbnail stays untouched. |
| T124 | sonnet · high | The largest area: a separate viewport, many files, the unsaved-changes dialog, and shortcuts that must keep working. |
| T125 | sonnet · high | A palette moved across crates (values must not change), template redesign, and reading the GDI canvas (`unsafe`, report only). |
| T126 | haiku · medium | Colour constants and menu label texts, plus their tests. |
| T127 | haiku · medium | Docs from finished code. Medium, not low, because `architecture.md` must stay accurate. |

## Tasks

### T116: Theme module and palette · opus·high
- New `apps/tl-viewer/src/theme.rs`:
  - `pub fn apply(ctx: &egui::Context)` forces the dark theme (`ctx.set_theme(ThemePreference::Dark)`). It sets `Visuals`: graphite panels and window fills, one accent colour (selection, hyperlinks, focus), corner radius 6 for widgets and 8 for windows, soft window shadow, extreme/faint bg for the table stripes. It also sets `Spacing` (item spacing, button padding, an indent that matches the fixed spacing scale `S=4, M=8, L=12, XL=24`) and `TextStyle` sizes (Heading, Body, Small, Monospace, Button).
  - Semantic chrome colours: `ACCENT`, `TEXT_MUTED`, `OK`, `WARN`, `ERROR`, `DANGER` (button fill), `DROP_LINE`, `GRIP`, `CANVAS_BG`, `CANVAS_GRID`.
  - Proportional text uses Segoe UI when present. This extends `widget_preview::install_segoe_fonts`: Segoe goes first in `FontFamily::Proportional`, and the existing named families stay for the preview.
- Call it in `main.rs` next to `install_segoe_fonts` (`main.rs:74`). The editor viewport shares the `Context`, so the theme reaches the editor too.
- `ui_common::ERROR`/`OK` become re-exports of `theme` (no call sites change yet).
- Test: `tests/util.rs` builds its test viewer with `theme::apply`. The bench smoke test (`tests/bench.rs:359`) still passes.

### T117: Icon font · sonnet·medium
- Add `egui-phosphor` to `apps/tl-viewer/Cargo.toml`, in the version whose egui dependency is 0.38, and check that `cargo deny check` passes (MIT licence).
  - If no version matches egui 0.38, stop and report. The fallback is painter-drawn icons, as in `corners.rs:176`.
- `theme::icons`: register the font in `theme::apply`, and re-export the few icons the app uses under app names (`OPEN`, `COMPARE`, `SETTINGS`, `FOLDER`, `REFRESH`, `PLAY`, `PAUSE`, `PREV`, `NEXT`, `ADD`, `REMOVE`, `DELETE`, `EDIT`, `DUPLICATE`, `EXPORT`, `IMPORT`, `UNDO`, `REDO`, `SAVE`, `WARNING`, `UPDATE`, `UP`, `DOWN`). Use the "regular" variant only.

### T118: Shared components in `ui_common.rs` · opus·high
Each component gets a short doc comment and a unit test where there is logic.
- `section(ui, title)`: one section-header style (strong, accent-coloured underline, spacing M above). It replaces `heading()` used as a section title.
- `collapsing(ui, title, …)`: a `CollapsingHeader` with the same header text style everywhere.
- `form_grid(ui, id, label_width, …)`: one form grid with spacing [12, 6]. The label width is a parameter (Settings 170, editor properties 90). It replaces `settings.rs:23` and `properties.rs:246`, and the widget list uses it too.
- `segmented(ui, &mut value, &[(v, label)])`: one tab/segmented control for settings tabs, Sessions/Leaderboard, game filters, zoom and X axis.
- `primary_button`, `danger_button`, `icon_button(icon, tooltip)`, `icon_text_button(icon, text)`: one button size per role. Small buttons are used only inside table rows.
- `confirm_inline(ui, id, question) -> Option<bool>`: the existing inline "Delete? Yes/No" pattern from `overlays_tab/list.rs`, generalised. It is used only where a confirmation already exists (widget Delete, Trim), so behaviour does not change.
- `Message` gains `Warn`. `empty_state(ui, icon, text)` and `status_spinner(ui, text)` are added.

### Wave 2: apply the components (each task touches only its files)
All six tasks follow one pattern:
- Replace local colours with `theme::*`, headers with `section`, and tabs with `segmented`.
- Use `danger_button` for destructive actions and `icon_text_button` for toolbar buttons.
- Keep each label's text (an icon may be added in front of it).
- Keep every control, tooltip, context menu and shortcut.

**T119: Main window and panels · sonnet·high**
- Files: `panels.rs`, `playback.rs`, `corners.rs` (UI only), `map.rs` (chrome only).
- Top bar: icon buttons, `segmented` X axis, a status chip for warnings and errors, and an update button with an accent fill.
- Runs list: the "x" button becomes an icon `REMOVE` with a tooltip.
- The corner ◀/▶ painted triangles become icons. `triangle_points` is deleted only if nothing else uses it; its tests go with it.
- Info panel: section cards.

**T120: Recordings panel · sonnet·high**
- File: `recordings_panel.rs`.
- The table colours (stripe, hover, current row) come from `theme`. The header uses the muted style. Game filter buttons and the view switch use `segmented`. "+" becomes the icon `ADD`.
- The column-dropping logic and its tests (`:821`, `:895`) stay unchanged.

**T121: Plot chrome · sonnet·high**
- File: `plots.rs`.
- The grip, drop line and floating label use `theme`, and the label uses `TextStyle` instead of a fixed `FontId(14)`.
- The decode failure uses `ERROR` with an icon instead of weak text.
- No layout change, so `reserve_plot_space` and the test `plots/tests.rs:129` keep passing, and the handle ids used by `tests/bench.rs:390` stay.

**T122: Settings window · sonnet·medium**
- Files: `settings.rs`.
- Tabs use `segmented`, sections use `section`, and "Advanced" uses `collapsing`.
- The Trim confirmation uses `confirm_inline` and `danger_button`, with `WARN` text.
- Footer: Save becomes `primary_button`. Defaults is drawn as a secondary button.

**T123: Overlays tab · sonnet·medium**
- Files: `overlays_tab/*`.
- The widget list uses `form_grid` and icon buttons in each row (Edit, Duplicate, Export, Delete as danger). Its error colour becomes `theme::ERROR`, and "Position and look" becomes a `section`.
- The "Done positioning" literal is replaced by the `EDIT_OUTLINE` constant.
- The Steering Delete/Add buttons use the same row-button size as the widget list.
- The thumbnail's screen colours stay as they are (preview).

**T124: Overlay editor · sonnet·high**
- Files: `overlay_editor/*`.
- Top bar: icons for Undo, Redo, Save and Close. Left and right panels use `section` and the shared `form_grid`.
- The Up/Down/Duplicate/Delete buttons become icon buttons with tooltips, and Delete is drawn as danger. There is still no confirmation, because undo exists.
- The "Unsaved changes" dialog: Save is primary and Discard is danger.
- `properties.rs` `WARN` and `preview/mod.rs` `YELLOW` become `theme::WARN`. Use "All games" in the same casing as `ui_common::games_text`.
- Canvas background and grid use `theme::CANVAS_*` (same look). `EDIT_OUTLINE` is not changed.

### Wave 3

**T125: In-game overlay look · sonnet·high**
- New `crates/tl-widgets/src/palette.rs` holds the data colours as `Rgb`: the run colours, `GAIN`, `LOSS`, `BEST`, `UNFINISHED`, overlay background and text.
  - `delta.rs` uses it, and the viewer's `RUN_COLORS`/`FASTEST`/`UNFINISHED`/`GAIN`/`LOSS` are built from it. The values stay the same, so there is one source.
- Refresh the 5 `templates.rs` templates so they share one style: one background (`#14161ae0`-like graphite from `delta.rs` `BACKGROUND`), radius 8, consistent padding, text sizes on a fixed scale, accent colours from the palette. This affects new widgets only; saved widgets are untouched. `every_template_is_valid` still passes.
- Check that the GDI text in `crates/tl-win/src/overlay/canvas.rs` uses antialiased quality (`ANTIALIASED_QUALITY`/ClearType). Report the finding only and change nothing. Changing it would be a separate decision, because it affects the GDI pixel tests.

**T126: Tray · haiku·medium**
- `apps/tl-logger/src/icons.rs`: state colours aligned by value with the palette (Recording = `LOSS` red, Attached = warning amber, Paused = accent). `tl-logger` does not depend on `tl-widgets`, so the values are copied with a comment that names the source, keeping the logger small.
- `tray/mod.rs`: consistent menu labels (sentence case, "..." for items that open a window). The ids and behaviour stay the same. Update the `status.rs` tests only where the text changes.

**T127: Docs · haiku·medium**
- `docs/architecture.md`: the `theme.rs` and `ui_common` components, the rule "chrome colours come from `theme`, data colours from `tl_widgets::palette`", and the icon font.
- `docs/overlay-widgets.md`: the template look.
- Add a "Results" section to `docs/gui-polish-plan.md`.

## Critical files
- `apps/tl-viewer/src/main.rs` (palette, start-up), `ui_common.rs`, new `theme.rs`, `widget_preview.rs` (fonts)
- `panels.rs`, `recordings_panel.rs`, `plots.rs`, `settings.rs`, `overlays_tab/*`, `overlay_editor/*`, `corners.rs`, `playback.rs`
- `crates/tl-widgets/src/{templates.rs,delta.rs,build.rs}`, new `palette.rs`
- `apps/tl-logger/src/{icons.rs,tray/mod.rs}`

## Verification
- After every task: `cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, and after T117 also `cargo deny check`.
- Run the viewer with the `run` skill and take screenshots before T116 and after each wave 2 task. Go through this feature checklist:
  - **Main window:** open, compare and remove a file; X axis; map on and off; play/pause with Space; corners with ←/→; drag plots; channel filter.
  - **Recordings and leaderboard:** the "+" button; the "Use as overlay reference" menu; narrow the panel so columns drop out.
  - **Update:** the update button states.
  - **Settings:** every tab, Save/Defaults, and Trim with Cancel.
  - **Overlays tab:** New, Edit, Duplicate, Export, Import and Delete (with confirmation); "Position on screen" and the thumbnail drag; delta and steering sections.
  - **Overlay editor:** add every element kind; Ctrl+Z/Y, arrows and Delete; computed channels with an error; preview from a recording; the unsaved-changes dialog.
- Overlay: create each template, start "Save and show test overlay", and compare it in game or on the desktop. Check that an existing saved widget looks the same as before.
- Tray: every state icon (waiting, attached, recording, paused, warning badge) and every menu item.

## Results

All tasks T116 to T127 are done. Each line gives the commit subject.

- T116 (`T116: Theme module and palette`): `theme.rs` with the dark theme, chrome colours, spacing scale and text sizes. Segoe UI goes first in the proportional family. `main.rs` calls `theme::apply`.
- T117 (`T117: Icon font`): egui-phosphor 0.15.0, "regular" variant. `theme::icons` names, added as the last proportional fallback.
- T118 (`T118: Shared components in ui_common.rs`): `section`, `collapsing`, `form_grid` and `row`, `segmented`, `AppButton` and its constructors, `confirm_inline`, `empty_state`, `status_spinner`, `Message`.
- T119 (`T119: Main window and panels`): icon buttons, X axis as a `segmented` control, a status chip, an accent update button. The corner arrows are icons.
- T120 (`T120: Recordings panel`): table colours from `theme`, `segmented` game filter and view switch, "+" as an icon. Column dropping is unchanged.
- T121 (`T121: Plot chrome`): grip, drop line and floating label from `theme`, decode error with an icon. No layout change.
- T122 (`T122: Settings window`): `segmented` tabs, `section` headers, "Advanced" as `collapsing`, Trim confirmed with `confirm_inline` and `danger_button`, Save as `primary_button`.
- T123 (`T123: Overlays tab`): `form_grid`, icon buttons per row, Delete as danger, "Position and look" as a `section`, "Done positioning" uses `EDIT_OUTLINE`.
- T124 (`T124: Overlay editor`): icons in the top bar and on the row buttons, Save primary and Discard danger in the unsaved-changes dialog, canvas colours from `theme::CANVAS_*`.
- T125 (`T125: In-game overlay look`): `crates/tl-widgets/src/palette.rs` holds the data colours. The five templates share one background, radius 8, padding and text scale.
- T126 (`T126: Tray`): tray state colours copied by value from the palette and theme, with comments naming the source. Menu labels in sentence case, "..." on items that open a window.
- T127 (`T127: Docs`): `architecture.md` (viewer look, colour rule, icon font), `overlay-widgets.md` (template look), the tray label in `README.md`, and this section.

Notes:

- T117: `cargo deny check` fails on the licence check for every crate, because `deny.toml` has no `[licenses]` section. This was already the case before the plan. CI checks advisories only.
- T118: `segmented` takes a closure (`|s| s.option(v, label)`) instead of a slice, so each option can carry a tooltip. `confirm_inline` leaves the pending state to the caller. `Message::Warn` was dropped as unused.
- T119: the painted corner triangles and their two tests were removed, because the icons replace them.
- T121: frame bench after the change: `hover_distance` 6.60 ms mean, `play_time_full` 6.19 ms, `play_time_zoom` 2.44 ms, `sessions_500` 5.71 ms, `leaderboard_500` 5.64 ms. There is no base comparison, because the machine was busy.
- T123: the placement grid keeps a label width of 170 (review fix).
- T125: GDI text uses `CLEARTYPE_QUALITY` on an opaque DIB, and alpha is applied afterwards in `finish()`. Template backgrounds blend over black in `slots.rs`, so they look slightly darker in game than in the viewer preview. No change was made.
- T126: "Starting..." is kept as the initial status text (review fix).
- Manual check: viewer screenshots of the main window, Settings (General and Overlays) and the overlay editor look consistent. The full feature checklist and the in-game overlay check are still to be done by the user.
