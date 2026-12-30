<div align="center">

```
 /$$$$$$$$ /$$$$$$  /$$$$$$   /$$$$$$  /$$$$$$$   /$$$$$$  /$$$$$$$$ /$$$$$$$$
|_____ $$ |_  $$_/ /$$__  $$ /$$__  $$| $$__  $$ /$$__  $$| $$_____/|__  $$__/
     /$$/   | $$  | $$  \__/| $$  \__/| $$  \ $$| $$  \ $$| $$         | $$
    /$$/    | $$  | $$ /$$$$| $$      | $$$$$$$/| $$$$$$$$| $$$$$      | $$
   /$$/     | $$  | $$|_  $$| $$      | $$__  $$| $$__  $$| $$__/      | $$
  /$$/      | $$  | $$  \ $$| $$    $$| $$  \ $$| $$  | $$| $$         | $$
 /$$$$$$$$ /$$$$$$|  $$$$$$/|  $$$$$$/| $$  | $$| $$  | $$| $$         | $$
|________/|______/ \______/  \______/ |__/  |__/|__/  |__/|__/         |__/
```

  <img src="assets/screenshots/distant-lod-landscape.png" alt="Historical ZigCraft terrain landscape screenshot" width="100%" />

  # ⚡ ZigCraft ⚡

  [![Rust](https://img.shields.io/badge/Rust-2024-orange.svg?logo=rust)](rust-toolchain.toml)
  [![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

  A voxel sandbox with a custom Rust engine, SDL3 and Vulkan.
</div>

ZigCraft is an AI-assisted solo project by
[OpenStaticFish](https://github.com/OpenStaticFish). Explore a seeded world,
edit blocks across chunk boundaries, inspect live lighting, change the weather
and return to saved worlds. The landscape above is a historical project
screenshot. The [migration log](docs/rust-migration.md) records the transition
to Rust and the compatibility checks.

## Play on Linux

Install [devenv](https://devenv.sh/) and a Vulkan driver for your GPU.
The renderer selects Vulkan 1.3 dynamic rendering when available and
supports [traditional render passes](crates/renderer/README.md) back to Vulkan 1.0.
The development shell supplies Rust, SDL3, the shader compilers and the
local graphics tools. The first build can take several minutes.

```sh
devenv shell
cargo xtask doctor
cargo run --locked --release
```

Open **World Library** to create or load a save. To try a world directly,
run one of these commands in the same shell.

```sh
cargo run --locked --release -- --auto-world normal --seed 42 --auto-preset high
cargo run --locked --release -- --auto-world overworld-v2 --dynamic-weather
cargo run --locked --release -- --auto-world flat --save-dir ./my-world
cargo run --locked --release --features rmlui -- --ui rmlui
```

A direct generator launch without a save directory is temporary. The world
library lives under `~/.local/share/zigcraft/saves`. Graphics preferences
are in `~/.config/zigcraft/settings.json`. Action bindings use
`$XDG_DATA_HOME/zigcraft/settings.json`, defaulting to
`~/.local/share/zigcraft/settings.json`. To try an isolated library and
settings, pass `--data-dir <directory>`. Back up existing saves before
trying a development build. The [save recovery guide](crates/world/README.md#import-and-recovery)
explains the legacy metadata and region backups and how to restore them.

## Default controls

| Input | Action |
| --- | --- |
| W A S D, mouse | Move and look |
| Space, left Shift, left Ctrl | Jump or fly up, crouch or fly down, sprint |
| Double-tap Space in creative mode | Toggle flight |
| Left and right mouse buttons | Break and place a block |
| 1–9, scroll wheel | Select a hotbar slot |
| I, M | Open inventory or the world map |
| Left click in inventory | Pick up a stack, then click to place it. Dragging swaps two stacks. |
| Dawn, Noon, Dusk, Night in inventory | Set the world clock to 06:00, 12:00, 18:00 or 00:00 |
| =, −, Space in the map | Zoom in, zoom out, recenter |
| Esc, Tab | Pause or go back, release or capture the pointer |
| F12, N | Toggle creative mode or freeze the sun |
| F, T, V | Toggle wireframe, textures or VSync |
| F2, F3, F4, F5 | FPS and world telemetry, developer panels, timings, block lighting and textures |
| F6 | Inspect the targeted block's shadow cascade and texel coordinates |
| U, K, G | Shadow preview, next cascade, shadow factor |
| F7, F8, F10, F11 | Geometry prepass, SSAO, fog, light volume overlay |
| H, J | Frustum and chunk inspectors |

Bindings are editable in Settings. Player actions also accept SDL gamepads.
The default build includes the Dear ImGui inspector. Build with
`--no-default-features` for lightweight egui diagnostics and F3 controls.
Both the default egui menu and the
optional RmlUi menu use the same session transitions and settings.

## Engine layout

The [Cargo workspace](Cargo.toml) separates CPU simulation, scene extraction,
device resources and local tooling. The game runs at 60 fixed simulation
steps per second. Rendering and streaming progress independently.

| System | Where to start |
| --- | --- |
| Startup, command line and shutdown | [Game executable](apps/zigcraft/src/main.rs) |
| Input, windows, controllers, diagnostics and sound | [Platform](crates/platform/src/lib.rs) |
| Movement, interactions, inventory and actors | [Game rules](crates/game/README.md) |
| Time of day, wind, climate, atmosphere and cloud geometry | [Environment](crates/environment/README.md) |
| Blocks, coordinates, lighting and collision queries | [Voxel data](crates/voxel/src/lib.rs) |
| Overworld, Overworld V2, Flat and Shadow Test | [Generators and reports](crates/worldgen/README.md) |
| Streaming, CPU meshing, lighting and region saves | [World runtime](crates/world/README.md) |
| Menus, map, HUD and developer UI | [Client](docs/ui-architecture.md) |
| Texture packs, material maps, HDR and fonts | [Assets](crates/assets/src/lib.rs) |
| Frame contracts, camera, visibility and Vulkan | [Renderer](crates/renderer/README.md) |
| Shader compilation, layouts and validation | [Shaders](assets/shaders/README.md) |
| Local developer commands | [Cargo task runner](tools/xtask/src/main.rs) |

The renderer supports four cascaded shadows, PBR materials, reverse-Z,
reflections, fog, volumetric lighting, post-processing and adaptive
resolution. Full-resolution UI follows the scene composition. The production
terrain mesher uses worker-owned CPU snapshots. Compute meshing and temporal
occlusion remain separate experimental tests.

## Verify locally

Run from the development shell. GPU checks use temporary game data and
bounded subprocesses. The presentation test brings up a private Weston
compositor. Offscreen checks only need a Vulkan device.

```sh
cargo xtask check --cpu-only
cargo xtask check --all-features
cargo xtask soak --world normal --rounds 12
cargo xtask graphics all --rmlui
cargo xtask graphics dpi --rmlui
cargo xtask replay --validation
cargo xtask capture --output screenshots/terrain.png -- --auto-world normal --settle
```

For a new machine, use `cargo xtask doctor --rmlui`. For GPU problems,
check `vulkaninfo --summary` and retry with `--safe-mode`. Use
`--auto-preset low` or a shorter render distance on constrained devices.
The default log is `logs/zigcraft.log`. Crash reports contain local
metadata under `zigcraft-minidumps/`. On GNU/Linux and Apple targets a panic
report can include the first native return address from the panic hook.
This marks where stack capture began. Signal reports leave the field empty.
The reports omit source paths, panic messages, and stack contents.

- [Command reference and previous option mappings](docs/commands.md)
- [Rust feature parity and local verification results](docs/rust-parity.md)
- [Rust CI and test guardrails](docs/ci-test-guardrails.md)
- [Contributing and testing](CONTRIBUTING.md)
- [Lighting fixtures and image comparison](docs/lighting-phase0-baselines.md)
- [Benchmarks](docs/benchmarks/README.md) and [frame profiles](docs/profiling.md)
- [Issues](https://github.com/OpenStaticFish/ZigCraft/issues),
  [discussions](https://github.com/OpenStaticFish/ZigCraft/discussions) and
  [security policy](SECURITY.md)

## Assets and licensing

The project code uses the [MIT license](LICENSE). Preserve third-party
notices, including the terrain generator attribution in
[zc-worldgen](crates/worldgen/README.md) and the font license in the assets.

**The supplied textures are development placeholders.** Some come from
external packs, including Classic Faithful 64x Jappa. ZigCraft does not claim
ownership of these assets. Read the [texture notice](assets/textures/README.md)
and replace placeholders with original or clearly licensed assets before any
public release or redistribution. Use `cargo xtask assets process pbr-test 512
--dry-run` to inspect the pack conversion and `cargo xtask assets check --all`
to check budgets and notices.

`cargo xtask package` stages a movable Linux **local development** installation.
It uses the host loader, recorded native library paths and installed GPU
driver. The package manifest lists its files and native dependencies.
