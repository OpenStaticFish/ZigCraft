# Rust feature parity

This pass compared the running Rust game and its source with the last
pre-port Zig revision, `6346dc24`. The Rust starting point was `13a19d95`.
All eight regressions identified in the initial review have working Rust
implementations. The pass also found differences in simulation while menus
are open, map navigation, startup feedback and the optional developer UI.

## What changed in play

| Control or feature | Restored behavior |
| --- | --- |
| M | World-aligned X/Z grid, coordinate labels, scale bar, blocks per screen pixel and player direction. Pan, keyboard zoom and recenter ease to their destination. Drag and wheel zoom follow the pointer immediately. |
| Hotbar | Slots 1–9 show their number and stack count. The selected slot stays outlined. |
| Player state | The HUD shows creative and flight status independently. |
| Inventory clock | Dawn, Noon, Dusk and Night set 06:00, 12:00, 18:00 and 00:00. A frozen clock stays frozen. |
| F5 | Target and adjacent face coordinates, sky and block light, RGB components, tile indices and active pack. |
| Inventory stacks | Click to carry, click to place. An occupied slot hands back its previous contents. Dragging still swaps stacks. Closing or cancelling a pickup leaves the item in its source slot. |
| View distance | Preferences, F3, saved settings and the command line accept radii above 64. J shows both requested and active radii. |
| Older Vulkan drivers | The backend selects traditional render passes and core synchronization when dynamic rendering and synchronization2 are unavailable. See [device requirements](../crates/renderer/README.md#device-requirements). |

Inventory and the map stop player movement and edits while the clock, wind
and actors continue on fixed ticks. N and F12 still work. Opening the map
from inventory returns there on close. The pause screen suspends play.
Direct launches show loading feedback until the initial terrain and mesh
uploads finish.

The release executable under Cargo’s `target` directory can also start
from another working directory. It recognizes the Craftination checkout by its
workspace and application manifests. A moved installation uses its own
`share/craftination/assets` first. The explicit `--assets` override still wins.

F2 reports player position, queues, time, sunlight and region role. F4
reports GPU pass times, terrain visibility, draws and live resources.
J includes generator, seed, chunk states, queues and memory use. A build
without ImGui has its own F3 controls. Both inspectors use the same
measurements for the F6 shadow probe, H frustum and F11 light volume slice.
See [player interface](ui-architecture.md) for the controls and tests.

Panic reports can include the first native return address from the hook on
GNU/Linux and Apple targets. It identifies the start of stack capture and
may differ from the instruction that caused the panic. Signal handlers
keep using prebuilt metadata without unwinding.

## How much terrain loads

The default CPU terrain allowance stays at 1 GiB. `--world-budget-mb`
or `ZIGCRAFT_WORLD_BUDGET_MB` changes it for a session. The GPU mesh
budget is separate. The [streaming planner](../crates/world/src/stream.rs)
fits the requested disk to estimated memory before allocating targets.
[Memory accounting](../crates/world/README.md#memory-and-persistence)
explains which allocations count and when the active radius can shrink.

- With an 8 GiB allowance, a test planned the full 72-chunk disk. A second
  test generated a narrow arrival strip and published a current, nonempty
  Flat mesh 72 chunks away. That test kept fewer than 240 resident chunks
  and used under 64 MiB of accounted terrain storage. Loading the entire
  disk at 72 was outside this check.
- With a 64 MiB budget and a request of 96, the release game selected
  radius 10. The initial Flat capture had 9 ready and 308 pending chunks.
  The settled capture had 317 ready, none pending and no loading banner.

## Compatibility checks

All checks ran locally with bounded graphics processes and temporary game
data. Builds used two low-priority threads on one physical core. The
[original migration log](rust-migration.md#rollback-exercise) also records
the earlier save import and rollback exercise.

| Area | Result |
| --- | --- |
| Workspace | Dependency rules across 18 packages, formatting, Clippy, 258 tests and 66,992 deterministic fuzz cases passed. The client also passed tests and Clippy without default features. |
| Legacy files | [Fixtures](../crates/client/tests/legacy.rs) check all 46 original actions, primary and alternate bindings across three formats, and all 72 typed settings on load and save. Explicit saved FOV is honored. |
| Terrain | All four generators launched. The optimized 1.3-million-column survey reproduced the original report checksum. Editing a boundary updated both meshes and a new process reproduced the saved image. |
| GPU | 42 SPIR-V modules and the shadow layout passed validation. The Radeon ran 25 device tests, the resize and VSync test, seven weather image pairs and four actor image pairs. |
| UI | egui and RmlUi menu recordings passed at 1280×720, 1920×1080 and 2560×1440. The [lightweight inspector replay](../tests/replays/basic-inspector.json) changed controls at all three scales with a grass block in reach and left it intact. |
| Vulkan 1.0 | Forced compatibility rendering passed integration on the Radeon. Presentation passed on the Radeon and Lavapipe under private Weston. The optional robustness2 probe ran on the modern path and reported unavailable on the 1.0 path. |
| Release | The checkout executable and a relocated local package both found 81 tiles and five presets from an empty directory. The package verified 80 asset files and 50 native libraries. It launched a Flat world from a path with spaces. |

The 27 tests skipped by the regular CPU run were the 25 device tests,
the private presentation test and the optimized survey above.

### Lighting

The [lighting matrix](lighting-phase0-baselines.md) covers eight scenes
and seven output channels at 1920×1080. Each row below compares
116,121,600 pixels. The existing linear RGB tolerances stayed unchanged.

| Reference and candidate | Passed | Pixels differing | Pixels over tolerance |
| --- | ---: | ---: | ---: |
| Archived Zig direct shadows and Rust `--legacy-lighting` on Vulkan 1.3 | 56/56 | 92 | 0 |
| Archived Zig direct shadows and Rust `--legacy-lighting` on Vulkan 1.0 | 56/56 | 92 | 0 |
| Pre-cutover Rust and standard Rust on Vulkan 1.3 | 56/56 | 0 | 0 |
| Standard Rust on Vulkan 1.3 and Vulkan 1.0 on the same Radeon | 56/56 | 0 | 0 |

The largest channel difference from Zig was about 1.571/255. The
archived comparison selects the old projection and direct shadow draws.
Ordinary play keeps the corrected projection and normal draw selection.
The comparison reports for the two Zig reference runs were identical.
Local reports are named `comparison.json` under `screenshots/parity-zig-modern`,
`screenshots/parity-zig-final`, `screenshots/parity-normal` and
`screenshots/parity-vk10-normal`, in table order.

### Limits

The hardware was a Radeon RX 5700 XT running RADV. Selecting the 1.0 API
on that driver and on software Vulkan exercises the fallback code. Actual
older devices still need the required formats, resource limits and queue
support. No physical Vulkan 1.0-only GPU was available. This pass did
not repeat sustained benchmarks. The earlier [frame pacing findings](benchmarks/port-results.md#recorded-comparisons)
remain inconclusive. GPU meshing and temporal occlusion were disabled in
the original production renderer and remain experimental.

## Repeating the checks

Use the [local commands](commands.md) from the workspace root. Run one
graphics command at a time. The lighting comparison additionally requires
the archived reference images.

```sh
devenv shell -- cargo build --locked --release
devenv shell -- cargo xtask doctor --binary target/release/craftination
devenv shell --profile unit -- cargo xtask check --all-features -j 2
devenv shell --profile unit -- cargo test --locked -p zc-client --no-default-features
devenv shell --profile unit -- cargo test --locked --release -p zc-worldgen --test diagnostics all_default_reports_are_byte_compatible
timeout 600s devenv shell --profile graphics -- cargo xtask graphics all --rmlui
timeout 600s devenv shell --profile graphics -- cargo xtask graphics dpi --rmlui
timeout 600s devenv shell --profile graphics -- env ZIGCRAFT_VULKAN_COMPAT=1 cargo xtask graphics ui --no-default-features
timeout 600s devenv shell --profile graphics -- env ZIGCRAFT_VULKAN_COMPAT=1 cargo xtask graphics dpi --no-default-features
timeout 600s devenv shell --profile graphics -- env ZIGCRAFT_VULKAN_COMPAT=1 cargo xtask graphics integration
timeout 600s devenv shell --profile graphics -- env ZIGCRAFT_VULKAN_COMPAT=1 cargo xtask graphics presentation
```
