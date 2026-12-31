# Rust command reference

Run commands from the repository root in `devenv shell`. Use
`devenv shell --profile graphics -- cargo xtask graphics smoke` for a
one-shot check. Cargo puts the game in `target/debug/craftination` or
`target/release/craftination` by default. For interactive play use `cargo run
--locked --release`. For automated runs use the bounded helpers below
or wrap the process in `timeout`.

## Build and verification

| Earlier workflow | Rust command |
| --- | --- |
| Build / run | `cargo build --locked` / `cargo run --locked` |
| ReleaseFast | `cargo build --locked --release` |
| Format all files | `cargo fmt --all`, then `cargo fmt --all -- --check` |
| Type check | `cargo check --locked --workspace --all-targets` |
| Broad test suite | `cargo xtask check --all-features` |
| Focused tests | `cargo test --locked -p zc-game movement` |
| `test-engine-rhi` | `cargo test --locked -p zc-render-api` |
| `test-engine-graphics` | `cargo test --locked -p zc-renderer -p zc-vulkan`, then `cargo xtask graphics integration` |
| CPU-only tests | `cargo xtask check --cpu-only` |
| Dependency policy | `cargo xtask check --boundaries` |
| Bounded fuzz roots | `cargo xtask fuzz` |
| Graphics integration | `cargo xtask graphics integration` |
| Vulkan 1.0 rendering and presentation | `ZIGCRAFT_VULKAN_COMPAT=1 cargo xtask graphics integration` and `ZIGCRAFT_VULKAN_COMPAT=1 cargo xtask graphics presentation` |
| Dynamic actor and weather recordings | `cargo xtask graphics actors` / `cargo xtask graphics weather` |
| `run-robust` / `test-robustness` | `cargo xtask graphics robustness` |
| Streaming and save soak | `cargo xtask soak --world normal --rounds 24 --steps 64 --workers 7` |
| World generation report | `cargo xtask worldgen report` |
| Climate snapshot | `cargo xtask worldgen climate --seed 42` |
| Process textures | `cargo xtask assets process pbr-test 512` |
| Check asset budget | `cargo xtask assets check --all --include-untracked` |
| Shader validation, layout and size checks | `cargo xtask shaders check` |
| Accept reviewed size changes | `cargo xtask shaders update` |
| Lighting capture script | `cargo xtask capture --matrix lighting --output screenshots/lighting` |
| Individual cave capture | `cargo xtask capture --output screenshots/dug.png -- --scene dug-cave --screenshot-delay-seconds 5` |
| Run / compare / assemble benchmark files | `cargo xtask matrix`, `cargo xtask compare`, `cargo xtask baseline assemble` |
| Export traces | `cargo xtask profile` |
| Verify a timeline and summarize slow frames | [`cargo xtask trace <result.json> <trace.csv>`](profiling.md#check-a-trace) |
| Codebase report | `cargo xtask report --output target/codebase.md` |
| Native dependency checks | `cargo xtask doctor --rmlui` |
| Stage a local Linux installation | `cargo xtask package --output dist/craftination-linux` |

Every subcommand accepts `--help`. The alias is defined in
[.cargo/config.toml](../.cargo/config.toml). `cargo xtask check --release`
runs optimized local tests. `-j 4` limits nested builds on a smaller machine.
The native ImGui inspector is a default feature. The former `-Dimgui=false`
maps to `--no-default-features`. This retains an egui debug menu and spatial
readouts. Test that build with `cargo xtask graphics ui --no-default-features`.
For `-Drmlui=true`, compile with
`--features rmlui` and select `--ui rmlui` at runtime. Shadow previews
are available at runtime with the inspector. The
[AddressSanitizer job](ci-test-guardrails.md#coverage-and-sanitizers) uses a
separate nightly compiler. Ordinary builds use the pinned stable toolchain.

## Launch options

Pass arguments to the executable, or after the separator in `cargo run
--locked -- …`. The former build-time `-Dname=value` switches are generally
`--name value` for values and `--name` for enabled booleans. Omit a boolean
to leave it off.

| Options | Meaning |
| --- | --- |
| `--auto-world`, `--seed` | Open a generator directly with a number or text seed. See the [registry](../crates/worldgen/README.md) |
| `--save-dir` | Use a specific world directory. Its existing metadata supplies the world identity |
| `--data-dir`, `--defaults` | Isolate local state or ignore persistent preferences |
| `--auto-preset`, `--render-distance` | Load a named preset, then set the distance explicitly |
| `--world-budget-mb` | CPU terrain budget in MiB (default 1024, also `ZIGCRAFT_WORLD_BUDGET_MB`). View distances above 64 are supported. The J overlay shows active and requested radii. The separate GPU mesh budget can also limit the active radius. |
| `--width`, `--height`, `--fullscreen`, `--ui-scale` | Set output dimensions, window mode and UI scale |
| `--monitor-index`, `--monitor-name` | Select an SDL display by zero-based index or name. Omit for default placement |
| `--window-video-driver`, `--window-no-focus`, `--hidden` | Configure SDL startup |
| `--skip-present`, `--window` | Use offscreen Vulkan. Add `--window` to initialize SDL video as well |
| `--smoke-test`, `--frames`, `--startup-diagnostic-seconds` | Stop after smoke, frame or wall-clock limits |
| `--chunk-debug-mode`, `--chunk-debug-enable` | Disable water, caves and decorations. Restore a comma-separated subset of `water,watergen,waterrender,caves,decorations` |
| `--screenshot-path`, `--screenshot-frame`, `--screenshot-delay-seconds` | Write an sRGB PNG and exit |
| `--shadow-test-scene`, `--shadow-test-variant` or `--scene` | Select a [lighting fixture](lighting-phase0-baselines.md) |
| `--debug-shader`, `--legacy-lighting` | Select a diagnostic view or request historical offscreen projection |
| `--workers`, `--mesh-budget-mb` | Set worker count and device mesh budget |
| `--assets`, `--texture-pack`, `--environment-map`, `--check-assets` | Select resources and optionally verify decoding without opening a device. Cargo binaries under the checkout’s `target` can find the workspace assets from other directories. |
| `--dynamic-weather`, `--no-clouds` | Configure the [environment](../crates/environment/README.md) |
| `--replay`, `--ui-replay`, `--replay-output` | Play simulation or UI recordings and write captures |
| `--validation`, `--settle`, `--no-audio`, `--no-hud` | Enable Vulkan validation, complete initial streaming or disable presentation features |

Use the dedicated `benchmark` subcommand for measured work. Drop the old
`benchmark-` prefix from `preset`, `scenario`, `duration`, `output`,
`render-distance` and `world`. The [benchmark guide](benchmarks/README.md)
covers evidence, baseline and comparison options.

## Checking desktop audio

Master and Effects (both 0.8 by default) control footsteps, landings,
splashes, nearby block edits and menu clicks. Ambient controls wind, shore
and overcast sound under Master. The effects are original to Craftination
(MIT): [the synthesizer](../crates/platform/src/audio/effects.rs) builds
the samples from seeded noise, filters and short resonances when SDL opens.
No sound pack or recordings are needed.

**Short listening route:** With defaults, open Settings, back out and create
a normal Overworld with seed `424242`. From spawn, fly north towards the
forest, then double-tap Space to land in a clearing. Walk, hold Ctrl to
sprint and jump. Place and break stone and wood off to one side. Head west
back towards the water on the left of the initial flight path. Wind gives
way to surf near the bank; dip in and out, then pause and return to the
title. The world should go quiet and the softer menu clicks should remain.

Check the `SDL default audio output` startup line and the desktop's per-app
route and mute state. The system default may be a monitor rather than the
headphones used by another app. With `ZIGCRAFT_LOG_LEVEL=debug`, look for
`block impact` followed by `SDL playback` with queued and submitted frames.
On `audio disabled`, check the named driver/operation, restore the default
device and restart. `--no-audio` and windowless runs skip device creation.

To isolate SDL from gameplay, this opt-in test plays a wood placement and
break twice, clearing the queue between pairs. Queue drain alone cannot
establish audibility.

```sh
devenv shell -- cargo test --locked -p zc-platform --lib listen_on_default_output -- --ignored --nocapture
```

## Environment compatibility

The names below all have the `ZIGCRAFT_` prefix. Prefer explicit arguments
for reproducible runs.

| Suffixes | Purpose |
| --- | --- |
| `ASSETS`, `DATA_DIR`, `SAVE_DIR`, `UI` | Resource root, data root, world and menu selection |
| `LOG_FILE`, `LOG_LEVEL`, `LOG_CONSOLE`, `MINIDUMP_DIR` | Local diagnostics, console logging and crash metadata |
| `SMOKE_FRAMES`, `DEBUG_SHADER`, `DIAGNOSE_REGION` | Frame limit, shader channel and chunk rectangle `x0,z0,x1,z1` |
| `GEN_WORKERS`, `MESH_WORKERS` | Summed for the shared bounded pool. Explicit `--workers` takes priority |
| `VERTEX_CAPACITY_MB` | Mesh allocation budget |
| `WORLD_BUDGET_MB` | Resident CPU terrain budget in MiB |
| `VULKAN_COMPAT` | Set to `1` to limit API use to Vulkan 1.0 and force render passes |
| `GPU_DIAGNOSTICS` | Set to `1` for periodic GPU memory and frame wait statistics with INFO logging |
| `SAFE_MODE`, `SAFE_RENDER`, `SKIP_WORLD_UPDATE` | Conservative settings, rendering diagnostics and world freeze |
| `CSM_SPLIT_LAMBDA`, `CSM_OVERLAP`, `CSM_MAX_CASTER_REACH` | Cascaded shadow controls |
| `ENABLE_GPU_CULLING`, `ENABLE_SHADOW_MDI`, `FORCE_MDI_FALLBACK` | Visibility and direct/indirect submission controls |
| `DISABLE_WATER`, `DISABLE_SHADOWS`, `DISABLE_GPASS`, `DISABLE_SSAO`, `DISABLE_TAA`, `DISABLE_FXAA`, `DISABLE_BLOOM` | Isolate graphics passes |
| `BENCHMARK_RUNNER`, `BENCHMARK_GPU_ADAPTER`, `BENCHMARK_GPU_DRIVER`, `BENCHMARK_EVIDENCE`, `BENCHMARK_REPORT_ONLY_TIMING` | Benchmark provenance and evidence policy |

With INFO logging, `--startup-diagnostic-seconds N` records a `CPU_CULL`
summary on the first rendered frame and at most once per second after that.
Each target in the current streaming plan counts once. A missing chunk has
no resident data. A pending chunk has data but no uploaded generation.
An empty mesh has no vertices. Disabled draws include safe rendering and
water-only chunks with water turned off. The remaining chunks either pass
the camera test or are culled. Boundary counts track CPU mesh readiness on
the outer ring independently of visibility.

Set `ZIGCRAFT_DIAGNOSE_REGION=-1,-1,1,1` to enable the same summary during
play and log `DIAGNOSE_VISIBILITY` for each target in that inclusive chunk
rectangle. `DIAGNOSE_CHUNK` records its block histogram when a CPU mesh is
published. These probes never load chunks outside the plan.

`FORCE_CPU_MESHING` and `GPU_BLOCK_BUDGET_MB` concerned the retired device
block cache. Production meshing always uses CPU snapshots. The experimental
compute probe allocates only its test inputs. The old test display override
is unnecessary for offscreen checks. The shell supplies runtime libraries
and the Rust build records toolchain provenance automatically. The previous
dynamic loader and Zig toolchain overrides are no longer needed.
