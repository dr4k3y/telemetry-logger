# Overlay widgets

A widget is a small panel drawn over the game. It shows live values from the game, such as speed, gear, pedals, engine speed or a graph of the last seconds. You build widgets in the viewer. The overlay program (`tl-overlay.exe`) draws them while you drive, in windowed or borderless mode.

Each enabled widget has its own window, so you can place it anywhere on any monitor. The time delta is a built-in widget and is set up on the same tab.

## Creating a widget

1. Open the viewer, go to Settings > Overlays and click **New widget...**.
2. Choose **Empty widget**, or one of the templates (Speed and gear, Pedals, RPM shift lights, Pedal overlap, Steering wheel).
3. The overlay editor opens. Add elements, set their properties and click **Save**.

The templates share one look: a graphite background (`#14161a` at alpha `e0`, about 88 % opaque), a corner radius of 8, and 8 design units of padding inside the edges. Their text sizes are 14, 20, 36 or 84 (the built-in templates use 14, 36 and 84). Their colours are the overlay's data colours, the same as the time delta.

To edit a widget later, click **Edit...** on its row. **Duplicate** copies it and **Delete** removes it after a confirmation.

**Export...** saves one widget as a `.toml` file. **Import...** loads such a file as a new widget with a new id, so an import never replaces an existing widget.

## The editor

- **Canvas:** the widget is drawn at its real size in design units. Click an element to select it. Drag it to move it, or drag one of its handles to resize it. Ctrl + mouse wheel zooms the view.
- **Snapping:** elements snap to a grid and to the edges of other elements. Hold Shift while dragging to turn snapping off.
- **Keyboard:** arrow keys move the selected element by 1 unit (Shift: 10 units). Delete removes it. Ctrl+Z and Ctrl+Y undo and redo.
- **Element list:** lists the elements in draw order.
- **Properties:** the settings of the selected element, or of the widget when nothing is selected.
- **Computed channels:** named formulas that other elements can use. See [the formula language](#the-formula-language).
- **Preview data:** choose animated sample values, or a recording. See [preview data](#preview-data).

## Element kinds

| Kind | Shows | Main settings |
|---|---|---|
| Label | Fixed text | text, size, bold, colour, alignment |
| Value | One value as text | source, format, size, bold, alignment, colour, colour thresholds |
| Bar | One value as a filled bar | source, minimum, maximum, horizontal or vertical, colour, background, colour thresholds |
| Graph | The history of one or more values | lines (source and colour), seconds shown (default 10), minimum, maximum, grid |
| Shift lights | A row of rev lights | rpm source, maximum rpm source, number of lights, first and last light in %, flash level in %, colours, off colour |
| Steering wheel | A wheel turned by the steering input | steering source, lock source, default lock, colours, rim width |

The **Steering wheel** turns by steering times half the lock (the lock-to-lock rotation in degrees). The lock comes from the game when it publishes one, else from the per-car table (Settings), else from the element's default lock.

A **Value** has a format style:

- **Number:** a plain number with a set number of decimals, and an optional prefix and suffix.
- **Gear:** `R`, `N`, `1`, `2`, ...
- **Time:** `m:ss.mmm`.
- **Delta:** a signed time difference such as `+0.123`.

Times and deltas show 3 decimals (milliseconds) unless fewer are set.

**Colour thresholds** change the colour of a value. A threshold colour applies from its value upwards, and the highest threshold that the value has reached is used.

A missing or invalid value is shown as "–".

## Sources

Every element reads its value from one source. The channel picker in the editor offers the four kinds below.

### Common channels

Common channels have the same meaning in every game, so a widget works in every game that maps them. The table shows which games map each channel. The units come from `crates/tl-analysis/src/common.rs`; the mappings are in `crates/tl-acr/src/analysis.rs` and `crates/tl-lmu/src/analysis.rs`.

| Key | Name | Unit | ACR | LMU |
|---|---|---|---|---|
| `speed` | Speed | km/h | yes | yes |
| `gear` | Gear | -1 reverse, 0 neutral, 1 first | yes | yes |
| `rpm` | Engine speed | rpm | yes | yes |
| `max_rpm` | Maximum engine speed | rpm | yes | yes |
| `throttle` | Throttle | % | yes | yes |
| `brake` | Brake | % | yes | yes |
| `clutch` | Clutch | % | yes | yes |
| `steering` | Steering | -1 (left) to 1 (right) | yes | yes |
| `fuel` | Fuel | l | yes | yes |
| `water_temp` | Water temperature | °C | yes | yes |
| `steering_lock` | Steering lock (lock-to-lock wheel rotation) | ° | from the per-car table | yes |

### Game channels

A game channel is any channel the running game publishes to the overlay, such as ACR's `wheel_load FL`. The picker lists the channels of the game in a tree. A game channel has no value in another game, so its element shows "–" there.

### Computed channels

A computed channel is a formula with a name, for example `pedal_balance = throttle - brake`. Any element can use it, so one formula can feed a value, a bar and a graph.

### Timing values

Timing values come from the lap timing of the overlay: `delta` (the time difference to the reference), `predicted` (the predicted time), `run_time` (the time of the current run) and `reference` (the reference time). They are available in formulas and elements in the same way as channels.

## The formula language

Use formulas in computed channels, and in any element that has a formula field.

- **Numbers:** `3.6`, `-1`, `2e3`.
- **Names:** common channels (`speed`), timing values (`delta`) and other computed channels, by their name.
- **Game channels:** in braces, with the game id and a colon: `{acr:wheel_load FL}`. The channel name may contain spaces.
- **Operators:** `+`, `-`, `*`, `/`, unary minus and parentheses. Usual precedence applies: `*` and `/` before `+` and `-`.
- **Functions:** `abs(x)`, `min(a, b)`, `max(a, b)` and `clamp(x, lo, hi)`.
- **Limits:** parentheses, function calls and minus signs may nest 16 levels deep, and a formula may have up to 256 parts.
- **Missing values:** if a channel has no value, a result is not a number (for example a division by zero), the element shows "–".

Examples:

| Formula | Meaning |
|---|---|
| `throttle - brake` | throttle minus brake (a bar can show it from -100 to 100) |
| `speed / 3.6` | speed in m/s |
| `rpm / max_rpm * 100` | engine speed as a percentage of the maximum |
| `min(throttle, brake)` | the overlap of throttle and brake |

Names of computed channels cannot refer to each other in a loop. The editor reports an error for a broken formula, with its position, and the widget cannot be saved until it is fixed.

## Preview data

The editor can show the widget with two kinds of data:

- **Sample values:** animated values inside the range of each channel. They work without a game or a recording, and show the layout and the colours.
- **A recording:** pick a recording and the editor plays its values back, with a slider to move through it. Only the channels of the recording's channel page can be shown: the physics page for ACR and the telemetry page for LMU. Channels of other pages, channels of other games and timing values show "–".

## Placing widgets

Place widgets in Settings > Overlays, in **Position and look**:

- Choose the widget, the monitor, and a position as X and Y in percent of the monitor. Six presets are available: top left, top, top right, bottom left, bottom and bottom right.
- Drag the widget's box in the thumbnail. The delta is shown as a plain box in the thumbnail.
- Set the size and the opacity. Opacity goes from 20 % to 100 %.
- **Save and show test overlay** shows the overlays with sample values for 10 seconds.
- **Position on screen...** shows every enabled widget with a yellow frame. Drag each one where you want it. Ctrl + mouse wheel changes the size of the widget under the mouse. Enter or Esc, or **Done positioning**, ends. Positions are saved at once.

The position is stored as a share of the monitor, so it stays right after a change of resolution, and the overlay always stays on screen.

## Steering lock per car

The steering wheel element needs the lock-to-lock rotation of the wheel. Le Mans Ultimate publishes it; Assetto Corsa Rally does not, so Settings > Overlays > **Steering lock per car** holds a table for it. Each row has a game, a car name and the lock in degrees (90 to 1440). The overlay uses the row for the car you are driving, and the element's own default lock for a car that is not in the table.

The car name must be the name the game reports, the same one recordings store (for example `SkodaFabiaRSRally2`). The match ignores case and surrounding spaces. To find the name, open a recording of that car in the viewer: the car is shown in the title of the plot area and in the file name row. While a recording is open, the table also offers **Add open recording's car**, which adds a row with that name. Rows without a car name block Save. The table is saved with the other overlay settings.

## Performance

- The overlay reads only the pages that enabled widgets of the running game need, and decodes only the channels they use.
- Each widget redraws at 5 to 30 times per second (default 20). The overlay redraws a widget only when its content changes.
- Widgets have no transparent background. Use the opacity setting to make a widget see-through. The text is always opaque.
- Widgets are not drawn in exclusive fullscreen. Use windowed or borderless mode.
