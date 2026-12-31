# Player interface

Both menu frontends render a snapshot of the same Rust state machine.
`zc_client::menu::Menu` owns the active screen, world catalog, creation
wizard, modal state and editable preferences. The host handles transitions
that need a session change, file writes or a platform operation. The menu
cannot create a graphics device or mutate a live world directly.

## Frontends

- The default uses egui. Layout and widgets are in
  [menu/immediate.rs](../crates/client/src/menu/immediate.rs).
- Use `cargo run --locked --features rmlui -- --ui rmlui` for the retained
  frontend. The [RmlUi documents](../assets/ui/rmlui/) and stylesheet
  supply the layout. `zc-rmlui` owns the documents, listeners, generated
  textures, geometry and input translation. The C++ bridge in
  [libs/rmlui_bridge](../libs/rmlui_bridge/) is limited to library interop.
  The default build leaves the native bridge out. Requesting RmlUi without
  the feature produces a startup error with the build flag.
- The HUD, inventory, map and save warnings are shared. The feature-gated
  Dear ImGui inspector provides the full developer panels. Without it,
  the [egui inspector](../crates/client/src/interface/basic.rs) provides
  the original F3 controls. Both use the same [spatial measurements](../crates/client/src/hud/spatial.rs)
  for the shadow probe, frozen frustum and LPV slice.

The [interface](../crates/client/src/interface.rs) routes SDL input to the
active screen, releases held game inputs on transitions and manages cursor
capture and text input. UI libraries emit geometry, texture changes and clip
rectangles through the renderer. UI draws use the display resolution even
when the 3D scene is scaled.

## Player styles and home navigation

Use `crate::gui::theme` for egui and the matching roles in
[menu.rcss](../assets/ui/rmlui/menu.rcss) for retained controls. The home
document loads those defaults before its local layout. Sizes are logical
points (`dp`), not framebuffer pixels. Use 14 for details, 16 for body
copy, 18 for navigation, 20 for the primary action and icons, 27 for
panel headings and 40 for the home title. Leave 10 between controls;
aim for at least 40 high (48 on home, 56 for Play). Compact retained
layouts reduce these dimensions when the physical viewport requires it.

| Role | Value | Usage |
| --- | --- | --- |
| Panel / row | `#17222A` / `#243139` | Opaque backing over variable terrain |
| Text / muted | `#F5F8F4` / `#AFC2C7` | Labels / supporting text |
| Mint / ink | `#A2E9AE` / `#111B22` | Primary surface / its label |
| Selected | `#2D5349` | Add a leading rail to mark the current row |
| Warning | `#FFAE96` | Name the destructive action or prefix the error |

Use `indicator` with custom egui targets, including fields and list rows.
Hover lifts the surface, press insets the top edge, keyboard focus outlines
the target, and disabled controls are struck through. Keep the focus ring
visible on a selected item. Set the disabled state on the control itself;
styling alone does not prevent activation.

HUD readouts can pair `TEXT` and `MUTED` with `PANEL` behind glyphs and
use `ICON` for slot symbols. Map controls can reuse the same `ROW`, `TARGET`
and focus treatment, and mark a selected layer with a rail. Keep these in
screen space: neither camera zoom nor render resolution scales UI points.
Passive HUD elements must not request focus.

For a contrast check, use preview seeds `3` (Snow Tundra) and `9` (Forest)
at 1280×720, scale 1, with default settings. The first `home` capture in
the keyboard replay uses the preview spawn and camera. Compare the panel
interior (348×420 at x=92, y=150) across seeds within each frontend:
the opaque surface should give identical pixels, including text and focus.

![egui above RmlUi, with snow on the left and forest on the right](home-contrast.webp)

`zc_rmlui::HOME` orders the Rust actions for both frontends. Tab moves
from Play to Settings, Resource packs, Sky & lighting and Quit game;
Shift+Tab reverses it. On return, `Page::home_origin` identifies the opener.
The [keyboard replay](../tests/replays/keyboard.json) reopens Settings
with Enter, then reverses to Play. For a native-size 1080p comparison
alongside the UI and DPI suites, run the following for `immediate` and
`rmlui` in the graphics shell:

```sh
timeout 360s cargo run --locked --features rmlui -- --skip-present \
  --width 1920 --height 1080 --ui-scale 1 --ui immediate \
  --ui-replay tests/replays/keyboard.json --replay-output screenshots/immediate-1080
```

## Library, creation and settings

The library keeps its selection by save directory across refreshes. The
first row marks the most recently played world. Up/Down on the keyboard or
d-pad moves the selection, scrolling it into view. D-pad Right/Left follows
Tab/Shift+Tab through the list, detail actions and footer. Play opens the selected save. Delete
and Delete all worlds each require an explicit confirmation. Invalid names
stay in the editor; storage failures go through the host's error path.

New world → **Create and play** uses the displayed generator and a random
seed if left blank. **Choose terrain** or Enter takes the longer route
through generator selection and review. Returning to Details preserves
the generator and the chosen seed. A word is a reproducible seed; a decimal
number must fit an unsigned 64-bit value.

The six Settings tabs edit a draft. Changed rows show the active value
alongside the draft, and the footer tracks changes across tabs. Apply
reports success only after the host commits the changes. Cancel or Escape
discards them and returns to the opener, including pause. Resource packs
and Sky & lighting apply on selection instead.

The paired recordings below show egui on the left and RmlUi on the right
at 1280×720, UI scale 1. From top to bottom: the previous library, the new
library, creation, a camera edit before Apply, invalid rename and pause.
The new recordings use Cedar Hills (Overworld, seed 4242) in both views.

![Matched offscreen menu recordings](menu-flows.webp)

## World controls

The passive HUD accepts no keyboard, pointer or clipboard events. It
shows the selected block name, bound shortcuts, stack counts and active
creative and flight modes. A dash in a shortcut badge means unbound.
The mode labels move to the lower left when the timing panel or shadow
preview is visible. Save warnings take priority over passive diagnostics.
F2 includes position, chunk queues, time of day, sunlight and region
role. F5 reports the selected block, neighboring face, both light samples,
tile indices and pack. These readouts work without the ImGui feature.

F4 shows frame time, the latest completed GPU pass times, visible and
culled terrain, streaming queues and live graphics resources. J shows the
generator and seed, chunk states, region, radius and CPU budget. Generation
and mesh queues include their assigned jobs. A chunk with several visible
mesh parts counts once. F3 opens the inspector and releases the pointer.
F3 or Escape returns to play.

Inventory clicks carry a slot by index. The item stays in that slot until
the player places it, so closing the inventory or losing focus is safe.
Placing on an occupied slot carries its previous contents. Clicking outside
cancels and dragging performs a single swap. Arrows or the D-pad move
focus between slots and time presets. Use UI Confirm (Enter or the south
button by default) to pick up, place or return a stack. The time presets
share the same clock fractions as the inspector and preserve the frozen-sun
setting.

The [HUD replay](../tests/replays/hud.json) exercises both menu frontends
in the UI and DPI suites. It checks hotbar changes, stack IDs and counts,
map return, interrupted carries and drags, and the total number of world
edits. To replay at a different aspect ratio, scale `pointer` and `click`
coordinates around the center of the original 1280×720 frame:
`point = framebuffer_center + ui_scale * (point - [640, 360])`.

See the [before/after crops](hud-comparison.webp) and [frontend comparison](hud-matrix.webp)
at 1280×720 (1×), 2560×1440 (2×) and 2520×1080 (1.5×). These use the normal
generator, seed 4242, spawn camera, default settings with distance 5, and
the frozen clock at noon, midnight and dusk with diagnostic readouts.

Opening inventory or the map holds the player in place. Wind, actors and
the clock keep their fixed updates. N freezes or resumes the sun and F12
switches creative mode on either screen. Opening the map with M from the
inventory returns to the inventory on close. The pause menu suspends play.

The map draws the grid, coordinate labels, player and scale bar in the
current view even during texture generation. The grid and scale use power-of-two
block intervals, with the origin fixed at world coordinates (0, 0).
Keyboard pan, zoom and recenter ease to a destination. The worker renders
that destination while the UI reprojects the previous texture. Dragging
and cursor-anchored wheel zoom update the displayed view immediately.

## Changing a menu

1. Add a typed page action and its state transition. Validate that the
   current page and any active modal permit the action. For preferences,
   bind the control to the draft and apply it through the host.
2. Supply the same action in both layouts. Escape external text when
   composing document markup. Include keyboard and controller focus order.
3. Check the CPU transition test and add a recording under
   [tests/replays](../tests/replays/). Assert the resulting screen, settings
   or saved state as well as capturing the change.
4. Run the two local suites below. Review the captured pages for clipping,
   alignment, text contrast and hit targets at each scale.

```sh
cargo xtask graphics ui --rmlui --output screenshots/ui
cargo xtask graphics ui --no-default-features --output screenshots/basic-ui
cargo xtask graphics dpi --rmlui --output screenshots/dpi
cargo xtask graphics dpi --no-default-features --output screenshots/basic-dpi
```

The recordings use temporary game data. Each replay frame, including a
wait, advances the simulation and UI clock by 1/60 second. By default a
click presses and releases on consecutive frames, so a slow software
renderer cannot turn it into a long press. Each recording has a separate
five-minute wall-clock limit.

The recordings cover the world library, world creation, settings, inventory,
the map, pausing and returning to the title. Both [egui](../tests/replays/menu.json) and
[RmlUi](../tests/replays/menu-rmlui.json) rename the selected world, reopen
it with the original seed, cancel deletion and finally confirm removal.
The recordings check the selected name, open dialog and entry count at
each transition. They submit an empty rename, correct it in place, apply
and discard camera edits, resume a paused world, and finish by creating a
world with defaults in one click. The [probe recording](../tests/replays/probe.json)
descends until the ground is within reach, toggles F6 and checks the target
and [shadow probe](lighting-architecture.md#shadow-diagnostics) state. The
[egui inspector recording](../tests/replays/basic-inspector.json)
checks both ways to close F3. It changes the clock, probe, LPV, slice and
frustum with the mouse and confirms the targeted grass block stays intact.
The DPI checks replay the menus and, when selected, the egui inspector at
1920×1080 and 2560×1440.

`cargo xtask graphics presentation` creates a private Weston compositor.
It tests swapchain resizing and VSync, launches the game with SDL dummy
sound, then presents the keyboard journey with a missing audio driver.
Ordinary `--ui-replay` runs offscreen. Add `--window` to use the swapchain
or `--window --skip-present` to create an SDL window and render offscreen.
All three modes use a fresh temporary library.

## Closing a world

The host asks the current session to save pending edits before returning to
the title, opening another world or closing the window. A failed close in
interactive play leaves the world locked and shows a warning in the pause
screen. Fix the storage problem and close again to retry. Scripted sessions
report an error to the invoking process if their final save fails.
