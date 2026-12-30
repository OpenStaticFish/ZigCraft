# ZigCraft Rust migration plan

**Status** — The game and local tools now use Rust and Cargo. The [cutover](#rust-only-checkout) removed the previous Zig implementation. Both release packages ran on Linux. Two [frame pacing results](benchmarks/port-results.md#recorded-comparisons) remain inconclusive. The design and sequence below preserve the original migration plan.

**Working branch** — `t3/modular-rust-game-conversion` at starting revision `6346dc24`. The initial port kept every checkpoint local and excluded CI changes. The subsequent [CI conversion](ci-test-guardrails.md) updated workflow definitions on the same branch without running them or pushing.

The [post-conversion parity report](rust-parity.md) covers the follow-up
audit of the player controls, diagnostics, streaming limits and Vulkan
support. It records the restored behavior, local checks and remaining
hardware and performance limits.

## Recommendation

Keep ZigCraft's custom engine. Build a Rust 2024 Cargo workspace alongside the existing Zig tree, with two independently runnable executables during the transition. Use the Zig executable to record behavior and the Rust executable to reproduce it. Exchange fixtures, recordings and benchmark files between them. This avoids a temporary mixed-language runtime with shared allocator, thread and GPU ownership.

**The first playable milestone is a saved edit.** Start a small textured flat world, walk across a chunk boundary, break and place a block, see both sides of the seam update, exit, then reopen the same world and see the edit. Prove this with an automated input recording and a rendered capture. It exercises the highest-risk interfaces early enough to change them cheaply.

**The finish line is a clean Rust build of the full game and its developer tools.** It must work without Zig installed, without a prebuilt Zig library, and without generated files from an earlier build. Preserve the ZigCraft name, custom Vulkan renderer, asset packs, supported worlds and local workflows. Keep GLSL, native libraries, data files and declarative environment configuration in their appropriate formats.

[Target design](#target-design) · [Weather, sky and clouds](#weather-sky-and-clouds) · [Compatibility and safety](#compatibility-and-safety) · [Delivery sequence](#delivery-sequence) · [Local tooling and verification](#local-tooling-and-verification) · [Progress](#execution-and-progress-tracking)

## Reference checkout at 6346dc24

Paths in the reference column below refer to that revision. It has 28 module roots, 413 tracked Zig files and 92,521 lines including tests, libraries and build code. There are 37 Vulkan shader sources and 19 tracked SPIR-V files. These counts describe the scope. Progress is measured by working behavior and test evidence.

| Reference                                                                                                                                                                    | Consequence for the port                                                                                                                                                                             |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Build graph (`build.zig`) and graphics implementations (`modules/engine-graphics/src/`)                                                                                  | Several engine packages re-export code living inside graphics. Give each system its own state, tests and dependencies in Rust.                                                                       |
| Session (`modules/game-core/src/session.zig`) and world screen (`modules/game-ui/src/screens/world.zig`)                                                                 | Gameplay owns GPU objects and the screen advances parts of the simulation. Move both responsibilities to explicit owners.                                                                            |
| Cloud implementation (`modules/engine-graphics/src/cloud_system.zig`) and sky clock (`modules/engine-graphics/src/atmosphere/time.zig`)                                  | Seeded cloud geometry, drift and sky time exist. An independent weather simulation is new. Preserve the existing look and make weather an input to these systems.                                    |
| World library writer (`modules/game-ui/src/screens/world_save.zig`) and persistence metadata (`modules/world-persistence/src/level_data.zig`)                            | Two JSON formats share the name `level.dat`. The menu creates a directory, while the session attaches region saving through `ZIGCRAFT_SAVE_DIR`. Carry the selected directory all the way into play. |
| World renderer (`modules/world-runtime/src/world_renderer.zig`) and [lighting design](lighting-architecture.md)                                                            | CPU meshing is the production path. GPU meshing and temporal occlusion are disabled. Keep experimental work separate from production acceptance tests.                                               |
| Render system (`modules/engine-graphics/src/render_system.zig`), RHI layouts (`modules/engine-rhi/src/rhi_types.zig`) and shadow check (`scripts/check_shadow_abi.sh`) | The active contract has four cascades, even though the README describes three. Resolve discrepancies using code, captures and tests.                                                                 |

## Target design

### Technology decisions

- Pin one stable Rust toolchain in the existing devenv environment, with Cargo, rustfmt, Clippy and rust-analyzer. Commit the workspace lockfile. Keep Zig 0.16.0 available for reference runs until the final switch.
- Use SDL3 through Rust bindings for windowing, events, text input, controllers and audio. Use `ash` for Vulkan. The engine already relies on explicit render passes, descriptor layouts, GPU timestamps, compute and synchronization. Keeping those controls makes the existing shaders and diagnostics useful throughout the rewrite.
- Use `glam` behind tested coordinate and projection conventions, `hecs` for dynamic actors, typed Rust structs for session state, and dense arrays for voxels. Keep the game loop, rendering, world streaming and job budgets under project control.
- Use explicit binary codecs for persistent world data, `serde` for JSON, `tracing` for diagnostics and typed errors at subsystem boundaries. Validate dependencies, platform support and native linking in the first build. Pin versions once that build works.
- Put all game rules, screen behavior, rendering policy and tool orchestration in Rust. Preserve the optional RmlUi and developer ImGui integrations through small native bindings. Restrict remaining C/C++ glue to library interoperability. Replace bundled image and font helpers with Rust decoders where format and layout tests match.

### Ownership and dependencies

The implementation now has 18 packages. The [dependency check](../tools/xtask/src/check.rs) enforces the allowed directions. The game only needs the voxel and environment crates. A client adapter supplies a streaming implementation of the game’s `Terrain` trait.

Create crates when their first behavior lands. Use ordinary Rust modules inside each crate. Promote a module to its own crate when it needs a distinct dependency set, test target, reuse boundary or safety policy. Avoid empty packages and a universal engine context.

| Owner                | Responsibility                                                                                                  | Dependency boundary                                                                           |
| -------------------- | --------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| `crates/voxel`       | Block and biome IDs, properties, shapes, chunk storage, coordinates, light encoding, ray and collision queries  | Pure CPU data and math                                                                        |
| `crates/worldgen`    | Generator registry, noise, biomes, terrain, features, column and map sampling                                   | Depends on voxel types, independent of runtime and graphics                                   |
| `crates/world-store` | World catalog, metadata, chunk and region codecs, migration, recovery and save worker                           | Depends on voxel data. Receives owned snapshots                                               |
| `crates/meshing`     | Section rebuilds, greedy cubes, custom block shapes, face shading and CPU vertex encoding | Depends on voxel types |
| `crates/world`       | Streaming, edits, dirty propagation, voxel lighting, mesh scheduling, live map overlays                             | Uses generators, storage and bounded jobs. Publishes mesh changes in CPU memory               |
| `crates/environment` | Separate clock, weather, atmosphere and cloud modules with typed inputs and outputs                             | Pure CPU. Receives sampled climate values, owns no chunk or GPU handles                       |
| `crates/game`        | Session, player, movement, actor systems, inventory, input actions, interactions and game rules                 | Uses voxel queries and environment. Can run a replay with no display                                  |
| `crates/assets`      | Pack discovery, texture and font loading, material definitions and atlas layout                                 | CPU resources and stable material IDs. Uploads belong to the renderer                         |
| `crates/render-api`  | Typed resources, frame commands, pass requirements, capabilities and timing results                             | Small safe interface shared by the renderer, recording tests and Vulkan                       |
| `crates/renderer`    | Camera transforms, resource cache, render graph, pipelines described as data, scene and UI passes               | Consumes extracted frame data and render API. Cannot mutate a session                         |
| `crates/shaders`     | GLSL compiler driver, reflection, ABI checks and compiled bytecode | Runs the shader tools at build time |
| `crates/vulkan`      | Device, queues, memory, descriptors, synchronization, swapchain, readback and resource retirement               | Implements the render API. Owns Vulkan handles and unsafe device calls                        |
| `crates/platform`    | SDL3 window, event translation, display placement, audio output and device state                          | Keeps native pointers and callbacks outside simulation. Mixer logic is independently testable |
| `crates/rmlui`       | Optional retained UI, C ABI bindings, input, documents and geometry translation | Isolates native UI lifetimes and callbacks |
| `crates/client`      | Screen stack, UI models and drawing, settings, camera and HUD extraction, audio commands, app state transitions | Translates game state to presentation and user intent to commands                             |
| `apps/zigcraft`      | Startup, CLI, dependency construction, main loop, logging, crash reporting and shutdown                         | Selects concrete implementations. No gameplay rules                                           |
| `tools/`             | Cargo task runner, shader builder, generator reports, replay, capture and dedicated benchmark harness           | Uses the same public game and engine interfaces as the executable                             |

Keep simulation crates free of SDL, Vulkan, UI and native build scripts. Enforce this through Cargo dependency inspection and a CPU-only test run. Deny unsafe code by default. Document every necessary unsafe boundary, including thread affinity, pointer lifetime, error handling and destruction order.

Keep dependencies pointing inward. In the following sketch each arrow means “imports”. The production executable connects the renderer to the Vulkan implementation. A test executable can supply a recording implementation instead.

```text
zigcraft ──► client ──► game ───────► voxel, environment
    │           ├─────► world ──────► worldgen, world-store, meshing ──► voxel
    │           ├─────► assets ─────► voxel
    │           ├─────► platform
    │           ├─────► rmlui ──────► platform, renderer
    │           └─────► renderer ───► render-api
    ├──────► benchmark ─────────────► render-api
    └──────► vulkan ────────────────► render-api, shaders
```

### One frame and one world edit

1. The main thread polls SDL. Active text fields, modals and menus consume events first. Remaining inputs become timestamped actions. Presses and mouse deltas are consumed once, even when a frame runs multiple ticks.
2. The session advances at **60 Hz** with bounded catch-up and interpolated presentation. Preserve the separate 20-tick-per-second, 24,000-tick sky day. Exercise different frame lengths, catch-up and zero-tick frames with the same input sequence.
3. A block placement checks reach, collision and inventory, then sends an edit to the world owner. The owner updates block, height and map data, marks affected neighbors, queues lighting and records dirty save revisions.
4. CPU jobs receive immutable snapshots or owned buffers. The world integrates completed work within a budget, then publishes only changed meshes, map tiles and actor state. Large chunk arrays stay out of per-frame copies.
5. The client extracts an immutable frame with an interpolated camera, environment, visibility inputs, mesh changes, UI draws and audio events. The renderer records and submits the frame. Screen changes and resource destruction occur at safe boundaries.

Use an explicit tick order and typed commands for interactions. A new mechanic can subscribe to relevant game events or receive a narrow query interface. A new generator registers an ID and implements generation and sampling. A new graphics effect declares its inputs, outputs, settings and fallback in the graph. Add the corresponding backend recorder and pipeline as described in [extending the engine](../crates/renderer/README.md#extending-the-engine).

### Weather, sky and clouds

| System                       | Input                                                               | Output and test                                                                                                              |
| ---------------------------- | ------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| Clock                        | Simulation time, day rate, time controls                            | Day phase and celestial time. Test wraparound, freeze, pause and explicit time changes                                       |
| Weather                      | Seed, elapsed simulation ticks, optional local climate and settings | Wind, coverage and visibility. Start with a constant profile matching existing settings. Test with a second scripted profile |
| Atmosphere                   | Clock and weather sample                                            | Sun, moon, sky colors, fog and lighting inputs. Test sunrise, noon, sunset and night numerically                             |
| Clouds                       | Weather sample, cloud seed, camera cell, height and shape settings  | Drift, occupancy and reusable flat or 3D mesh. Test negative coordinates, rebuilds, density limits and motion                |
| Sky, cloud and shadow passes | Read-only outputs from the same frame                               | GPU buffers and draws. Visible clouds and their shadows use the same geometry and transform                                  |

Freezing the sun currently leaves cloud drift independent. Preserve that distinction. Pin both clocks for repeatable captures. Disabling cloud drawing must leave weather and game time unchanged. Demonstrate a scripted wind change headlessly and verify its rendered effect. Rain, storms and new survival mechanics can use these interfaces later.

## Compatibility and safety

### Worlds and settings

- Preserve the chunk layout (`modules/world-core/src/chunk.zig`) of 16 × 256 × 16 blocks, indexed by `x + 16*z + 256*y`. Use distinct block, local, chunk and region coordinate types with Euclidean division and remainder. Test both sides of zero and chunk and region boundaries.
- Keep byte-sized block IDs, including unknown values, validated biome IDs, packed skylight and RGB nibbles, heightmaps and separate live map surfaces. Use explicit conversions between disk, simulation and GPU representations.
- Import both metadata formats and the [v0.1 fixture](../crates/world-store/tests/fixtures/level-v0.1.dat). Resolve namespaced IDs, aliases, historical display names and legacy indices through one registry. Validate seed and generator before scheduling jobs. Report conflicts and unsupported generators without silently choosing a different world.
- Use the selected world's directory as its identity, independent of seed or display name. Preserve names, timestamps, spawn, lighting version and unknown metadata. Retain the save-directory override. Keep previews, tests and benchmarks on isolated ephemeral storage.
- Read chunk versions 2 and 3 (`modules/world-persistence/src/chunk_serializer.zig`), write version 3 and verify the 18-byte little-endian header, optional sections, payload CRC32 and requested coordinates. Preserve region files (`modules/world-persistence/src/region_file.zig`) with 32 × 32 slots, big-endian location and length fields, 4 KiB sectors and zlib payloads. Bound decoding. Distinguish absent chunks from damaged or unsupported data.
- Start read-only. Exercise writes only in disposable roots or copies. Use atomic metadata replacement and recoverable region updates. Preserve the previous save until the new data is durable. Test interrupted writes, disk failures, retries, flush on exit and edits during a pending save. Never mark a newer revision clean on an older acknowledgement.
- Keep graphics settings in `~/.config/zigcraft/settings.json` separate from input bindings under the XDG data directory. Read previous binding arrays, account for the removed LOD slot and write version 3 named actions. Round-trip existing presets, pack selections, safe modes and custom keys.

### Generation, lighting and background work

- Match decimal and FNV-1a text seeds. Preserve the registry (`modules/world-worldgen/src/registry.zig`) order and IDs for overworld, flat, shadow-test and overworld-v2, including `normal` as an alias. Pin the random sequence, bounded sampling, wrapping integer operations, float precision and iteration order for each legacy generator.
- Record the five terrain report seeds (`modules/worldgen-overworld/src/terrain_report.zig`) plus seed 12345, numeric extremes and text inputs. Compare blocks, biomes, heights, light, reduced map samples and climate outputs independently. Exercise coastlines, rivers, caves, vegetation, chunk edges and distant coordinates.
- Probe the original overworld's 512-block cache recentering (`modules/worldgen-overworld/src/overworld_generator.zig`) and 256-block biome transition range (`modules/worldgen-overworld/src/terrain_shape_generator.zig`) with reordered requests. If results depend on history, retain controlled legacy traces, document the affected fields and use a separately versioned generator for changed terrain. Preserve already saved chunks.
- Have one owner mutate resident chunks. Use bounded priority queues for generation, lighting and meshing, a separate save worker, cancellation and byte budgets. Share immutable data with `Arc` where useful and reuse buffers. Avoid copying the entire neighborhood on every edit.
- Stamp results with world identity, chunk residency generation, job token and relevant content and light revisions, including missing neighbors. Check them at integration and upload. A late result can neither overwrite an edit nor attach to a reused slot.
- Seed lighting locally, reconcile newly adjacent borders, propagate removals and additions, and relight old or stale chunks before meshing. Keep pending edit obligations distinct from initialized lighting. Test cross-chunk tunnels, colored emitters, unloading during work and rapid teleports.
- On session exit, stop new work, cancel and join map and generation jobs, resolve outstanding dirty saves, retire GPU resources after completion, stop audio callbacks and then drop their buffers. Exercise failure during partial startup and repeated return-to-title cycles.

### Graphics contracts

Keep GPU work on the render owner thread. Use typed, generation-checked handles, frame-local allocations and deferred destruction tied to completed submissions. Start with graphics-family uploads. Dedicated transfer queues require explicit queue-family release and acquire barriers. Use independent descriptor sets for in-flight frames, terrain, water and direct or indirect streams when bindings differ.

Define shader-facing data with explicit layouts and assert size, alignment, offsets, bindings and vertex formats. Preserve the 32-byte terrain vertex at offsets 0/12/16/20/24/28, cloud marker, four shadow cascades and 352-byte shadow block at binding 2. Compile the GLSL once per input change into the build output. Validate and reflect the same bytes the executable loads. Keep the [shader size budget](shaders/spirv-sizes.json) and check tracked runtime bytecode while Zig still uses it.

Build a small pass graph with declared reads, writes, ordering and capability checks. Provide a recording backend for tests. Preserve camera-relative coordinates, reverse-Z, resize and abort handling, temporal history invalidation, memory budgets and validation diagnostics. Make resource fallbacks explicit when effects are disabled.

## Delivery sequence

The checkboxes below are implementation milestones. Mark one complete only when its exit test has evidence. Each stage should leave a runnable target, even while later systems still use the Zig executable for comparison.

### 0. Record a trustworthy reference

- [x] Inventory executable modes, feature switches, environment variables, tests, assets, tools and formats. Classify production, optional, experimental and obsolete paths. Give each an owner and a Rust acceptance test or a documented replacement.
- [x] Run the reference unit, release, shader, integration and robustness checks locally through devenv. Capture generator reports, v3 chunks, multi-slot regions, both metadata formats, settings, action traces, screenshots and benchmark JSON. Label any constructed v2 fixture as synthetic.
- [x] Record revision, tools, driver, resolution, settings, seed and commands. Repeat deterministic captures. Keep small goldens in the repository and large artifacts in ignored local storage. Isolate user data and tracked shader outputs.

**Exit test** — A second reference run reproduces the chosen fixtures. Existing failures and unstable measurements are identified before they can be mistaken for Rust regressions.

### 1. Set up Cargo and prove native integration

- [x] Add the workspace, pinned environment, shared lints, lockfile, release and profiling profiles, Cargo task alias, dependency checks and separate output directories. Build CPU crates without native graphics dependencies.
- [x] Prove SDL3 initialization, Vulkan discovery, shader compilation, a clear frame, PNG readback and clean teardown. Check optional native UI linkage early, including the C++ runtime. Keep the Zig build independently usable.

**Exit test** — A fresh local shell runs CPU tests and produces a validated offscreen Rust frame without writing generated files into source directories.

### 2. Build the first playable loop

- [x] Implement voxel types, block properties, math, flat and test generators, minimal lighting, CPU face meshing, atlas lookup and direct terrain draws. Use real input, a player camera, collision, targeting and a small resident area spanning a seam.
- [x] Implement the compatible chunk codec, region reader and writer, a selected save directory, dirty tracking and clean exit. Add scripted actions and a lightweight in-game HUD. Support a direct launch into the world.

**Exit test** — Run the saved-edit scenario from the recommendation. Check the changed pixels, both neighboring meshes and the reloaded block IDs in a new process. Read a Rust-written region with the Zig decoder and a Zig-written region with Rust.

### 3. Complete world generation and storage

- [x] Port both overworld implementations, biome and feature registries, noise, terrain, caves, water, decorations, lighting seeds, reduced samplers, world maps and all deterministic test scenes. Preserve the existing Luanti attribution in Overworld V2.
- [x] Complete the catalog, metadata import, legacy lighting, failure recovery, save warnings and settings migrations. Port terrain reports and climate JSON and PPM exports.

**Exit test** — The generator corpus and old saves pass the compatibility checks. Two same-seed worlds remain independent through rename, save, exit and reload. Malformed inputs leave prior saves intact.

### 4. Stream a full world under load

- [x] Add prioritized streaming, pause and resume, cancellation, eviction, immutable chunk snapshots, incremental lighting, dirty subchunks, greedy and custom geometry, foliage, wall attachments, water, biome color and ambient occlusion.
- [x] Add mesh upload budgets, map work, queue diagnostics and backpressure. Exercise single-worker, reordered and multi-worker completion, failed uploads, save pressure and shutdown.

**Exit test** — Traversal and teleport replays return to edited chunks with correct lighting and no stale geometry. Work queues and resident memory stay bounded and drain on shutdown.

### 5. Complete environment and rendering

- [x] Implement time, weather, celestial lighting, sky, fog and cloud modules. Share the frame's cloud mesh between visible and shadow passes. Test a scripted weather change with rendering disabled and enabled.
- [x] Restore production passes in dependency order. Cover shadow cascades, depth and geometry buffers, SSAO, water reflection, sky, clouds, opaque terrain, water, entities, TAA, bloom, composition, FXAA and UI. Include PBR, environment lighting, optional LPV, volumetrics, resolution scaling and MSAA.
- [x] Add CPU culling, supported indirect draws, optional GPU frustum culling, safe modes, debug channels, shader reload or rebuild workflows and timing. Keep compute meshing and temporal occlusion disabled by default. Port their experimental contracts and require independent correctness evidence before enabling them.

**Exit test** — Matched-driver image comparisons, reflection and TAA pixel tests, graph variants, resource lifetime tests, swapchain recreation and the separate robustness demo pass on supported devices.

### 6. Complete gameplay and player-facing workflows

- [x] Finish movement, creative flight, block reach and placement rules, actor transforms and physics, inventory and hotbar, hand and selection rendering, map pan and zoom, time controls, debug overlays, audio mixing, listener and dummy fallback.
- [x] Rebuild home preview, world library, create wizard, load, rename, delete confirmation, pause, settings, graphics, environment and resource packs around one screen model. Keep the immediate UI, optional RmlUi documents and developer ImGui roles distinct. Verify input focus, resizing, text entry and high DPI.
- [x] Preserve monitor selection, background launch, runtime controls, logging, crash reports and deadlines. Capture actual key behavior in tests and update outdated control documentation.

**Exit test** — A scripted user journey goes from home through world creation, play, inventory, map, settings, pause, title and reload. Verify both menu implementations and test repeated transitions with simulated audio and GPU failures.

### 7. Finish tools, performance and cutover

- [x] Complete the local tool replacements and comparison matrix below. Profile release builds and run a sustained traversal, eviction and save/reload soak.
- [ ] Resolve all performance regressions. The [results](benchmarks/port-results.md#recorded-comparisons) retain both p1 failures and the incomplete repeat. Neither miss repeated in the other round. Further GPU runs were stopped at the user's request to limit load.
- [x] Update the README, contributor guide, agent instructions, local skills, hooks, commands, profiling instructions and packaging. Preserve attribution and avoid distributing placeholder packs. Prove the packaged game can locate its assets and native libraries outside the source directory.
- [x] Record a local rollback checkpoint. Remove superseded Zig sources, build files, Zig-only libraries, temporary fixture exporters, toolchain inputs and redundant generated assets after their replacements pass. Retain compatibility fixtures and evidence.

**Exit test** — From an empty build output with Zig absent, format, lint, test, build, package, launch, play, save, reopen, capture and benchmark using only the new local workflow. Verify no active local command still calls Zig. The original exit test excluded hosted jobs.

## Local tooling and verification

Use a Rust `xtask` binary for workflows that span tools. Keep standard Cargo commands for ordinary development. The [command reference](commands.md) maps earlier build options and environment variables to the Rust tools. Run them inside devenv. Put a hard timeout around every graphics process, including each child in a matrix. A typical smoke run would use `timeout 90s devenv shell --profile graphics -- cargo xtask graphics smoke`.

| Workflow                             | Local entry point                                                                                                                                   |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| Environment and native prerequisites | `cargo xtask doctor` checks Rust, SDL3, Vulkan, shader tools, runtime libraries and optional UI support                                             |
| Build, run and install               | `cargo build --locked --release`, `cargo run -p zigcraft -- --auto-world flat --skip-present --startup-diagnostic-seconds 5`, `cargo xtask package` |
| Formatting, lint and tests           | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` and release tests |
| Local hook and broad verification    | `cargo xtask check` runs formatting, lint, dependency boundaries, CPU tests, fixture comparisons and shader checks                                  |
| Fuzz and regression tests            | `cargo xtask fuzz` targets rays, lighting, save decoding and generation. Keep minimized failures as ordinary tests                                  |
| GLSL compilation and ABI             | `cargo xtask shaders check` shares a builder with Cargo, uses glslang and SPIR-V validation, and provides an explicit baseline update command       |
| Texture processing and budgets       | `cargo xtask assets process <pack> 512` and `cargo xtask assets check` preserve map suffixes, sizes and notices                                     |
| Generator diagnostics                | `cargo xtask worldgen report` and `cargo xtask worldgen climate` retain seeds, region options, JSON and PPM                                         |
| Integration, robustness and startup  | `cargo xtask graphics smoke`, `cargo xtask graphics integration` and `cargo xtask graphics robustness`                                              |
| Screenshot and visual regression     | `cargo xtask capture` and `cargo xtask capture --matrix lighting` produce PNGs, difference images and numeric summaries                             |
| Benchmark, compare and profile       | `cargo xtask benchmark`, `cargo xtask compare` and `cargo xtask profile` run the dedicated harness, validate JSON and export local traces           |

Move runtime choices out of compilation flags. Support world and seed selection, presets, monitor and video driver preferences, no-focus startup, skip-present, diagnostics, screenshot timing, lighting variants, debug restoration flags and benchmark options. Keep feature flags for optional dependencies and instrumentation. Maintain a mapping for existing `-D` options and `ZIGCRAFT_*` variables. Update local wrappers and their tests together.

### Evidence required before cutover

1. **CPU and compatibility.** Run debug and release tests, property tests, malformed data cases, recorded input and fixtures. Cover both sides of each public boundary. Check the migrated behavior against the original aggregate, per-module, fuzz and integration tests. Track intentional differences individually.
2. **Graphics.** Use a private compositor with a local Vulkan driver, including Weston and Lavapipe for repeatability. Skip presentation by default. Exercise presentation in an isolated compositor. Check validation messages, failed initialization and transfer, resize, aborted frames, scale changes, reflections, TAA history and teardown. Report unavailable device features explicitly.
3. **Images.** Follow the [lighting baseline](lighting-phase0-baselines.md) for eight scenes and seven channels at seed 12345. On matched settings and driver, decode sRGB and require per-channel mean error at most 1/255 and maximum error at most 3/255 for stable reference captures. Inspect menu, terrain, cloud and water captures at 720p, 1080p and high DPI. Record repeatability before accepting differences.
4. **Performance.** Follow the [benchmark protocol](benchmarks/README.md). Run a short smoke, then stationary, traversal, rapid-turn and teleport-eviction at low, medium and high with matched seed, duration, resolution, driver and view distance. Exercise ultra and extreme where feasible. Compare repeated release runs with the world visible throughout. Record p1 FPS, p99 frame time, CPU phases, matched GPU timings, draw calls, vertices, chunks, queue depths and memory peaks. Investigate 5% regressions and treat repeatable 10% regressions in the existing comparison metrics as failures. Preserve resource limits and distinguish pre-existing breaches.
5. **Benchmark interchange.** Keep reading schema v4. Its comparator (`scripts/benchmark_baseline.py`) requires matching Zig toolchains and build modes. Add explicit Rust toolchain provenance and a cross-language comparison mode that checks equivalent optimization settings and all other matching criteria. Keep ordinary same-toolchain comparisons strict. Never treat missing timestamps, loading screens or failed runs as successful evidence.
6. **Packaging.** Start with the existing Linux/devenv workflow. Check the native loader, library paths and asset discovery from a different working directory. Record which OS, driver and UI combinations were actually tested. Preserve existing platform abstractions without claiming untested support.

## Execution and progress tracking

One integrator owns the workspace, shared contracts and end-to-end tests. After the fixtures and initial interfaces exist, independent work can proceed on world and save compatibility, Vulkan and shaders, and game and interface systems. Keep ownership of files disjoint. Integrate each working feature into the running game promptly. Run performance comparisons without competing builds or benchmark processes.

At each checkpoint, record the local revision, completed behavior, exact commands, results, artifact locations, remaining differences and next task here. Keep small, signed-off conventional commits local during implementation. If a check is blocked by the environment, continue unrelated work and mark the missing evidence. Keep the Zig reference available until the last compatibility check passes.

If a replacement fails, reproduce the smallest failing fixture against the last good checkpoint. Leave the affected path on the reference executable while fixing it. Keep user changes intact and original worlds separate from migrated copies. At cutover, the rollback procedure is to restore the last working executable with its own original data root. Test that procedure on disposable worlds.

| Checkpoint                | State    | Evidence or next action                                                                                                     |
| ------------------------- | -------- | --------------------------------------------------------------------------------------------------------------------------- |
| Source review             | Complete | Reviewed module boundaries, live rendering, gameplay, world generation, storage, tooling and local checks at `6346dc24`     |
| Architecture and sequence | Approved | User authorized the migration on this branch, with all verification local |
| Reference | Recorded | Zig 0.16.0 full tests, release build, integration, robustness, generated fixtures, terrain and climate reports and a short benchmark passed |
| First playable Rust world | Passed | Both adjacent chunk meshes were replaced twice and the placed block rendered identically in a fresh process |
| World generation and storage | Passed | Cold and ordered generator fixtures, region exchange, all map passes, block definitions and 45 biome records checked |
| Image comparisons | Compatibility passed | All 56 direct-draw reference captures passed. Inspect the standard view separately for intentional projection and water changes |
| Interface | Passed | Both menu front ends create and reopen worlds via recorded input. The ImGui inspector renders during play |
| Developer tools | Passed | Workspace checks, fuzzing, GPU integration, two asset probes, benchmark interchange and two relocated release packages |
| Performance | Measured with caveats | [Paired 60-second measurements](benchmarks/port-results.md), one full matrix, eight reverse pairs, two p1 misses and a stopped repeat |
| Local cutover | Complete | [Rust-only checkout](#rust-only-checkout) built from an empty Cargo target directory and verified the tools, native libraries, shaders and assets |

### Local verification log

The original build ran in an ignored export of revision `6346dc24` with a private home. On Linux x86-64, the reference used SDL3 3.4.10, headless Weston at 1920 × 1080 and an AMD Radeon RX 5700 XT. The graphics tests also run on Mesa Lavapipe. All graphics processes have an outer timeout. No user world is involved.

- Through devenv, Zig format check, `zig build test`, ReleaseFast build, `test-integration -Dskip-present=true` and `test-robustness` all returned success. The ignored reference logs are under `target/reference`. `screenshots/reference` contains eight scenes times seven channels, seed 12345, frame 60, clouds disabled, 64-pixel textures and one sample. Repeated final-color frames were byte-identical in all eight scenes.
- The five-seed terrain report and 128 × 128 climate JSON matched byte for byte. The chunk corpus covers 378 independent generation cases and 672 lighting checks. [World generation notes](../crates/worldgen/README.md) describe history-dependent original Overworld biomes and the reduced-sampling fix. [Legacy interchange fixtures](../crates/world-store/tests/fixtures/README.md) include a two-slot Zig region. The original decoder also read two Rust outputs and reconstructed the expected uncompressed bytes.
- Rust 1.98.0, `cargo test --locked --workspace` passed 93 tests at the first checkpoint. Seven device tests are separate opt-in tests. The Vulkan offscreen, experimental compute, robustness and presentation checks have also run separately. The saved-edit test is `timeout 300s devenv shell --profile graphics -- cargo xtask replay --validation`, with Khronos validation layers available. The four output files are in `screenshots/saved-edit`. Both recordings freeze the day clock, since simulation time differs on reload.
- `cargo xtask shaders check` verifies the executable's validated bytecode. `timeout 900s devenv shell --profile graphics -- cargo xtask capture --matrix lighting --output screenshots/rust --reference screenshots/reference --validation` writes per-channel differences and a machine-readable summary. The initial results in `screenshots/rust/comparison.json` show the largest failures in the corridor and water views.


### Interface and rendering checkpoint

- The menu replay uses pointer and key events in the executable. It changes the field of view, creates Cedar Hills with seed 4242, swaps hotbar stacks, requests a map twice at different zooms, returns to the title and reopens the same world by directory. It passed locally with both alternate UI libraries compiled in. The RmlUi journey has its own recording.
- `cargo xtask fuzz` passed 1,328 generation cases and the save, ray and lighting suites. Ten climate fields matched the original PPM exports. Reduced sampling, cache-order differences and the dry debug world are covered in [world generation](../crates/worldgen/README.md).
- The first image run passed 33 of 56 cases. Repeating on the same Radeon device with the original indirect shadow draws disabled isolated descriptor reuse in the original and a different cascade projection in Rust. The Rust compatibility setting reproduces the previous camera math and caster bounds. It preserves separate descriptor sets for each stream. With validation enabled, all 56 direct comparisons passed. Of 116,121,600 pixels, 92 differed. The largest per-channel difference was 1.571 in linear 8-bit units. The regular mode intentionally uses fitted shadow volumes, corrected water projection and view-space SSAO normals.
- Reference images and measuring scripts remain local in ignored directories. Initial captures live under `screenshots/reference`, direct shadow draws under `screenshots/reference-direct`, and menu captures under `screenshots/rust-menu` and `screenshots/rust-rml`. Use a temporary library for all scripted input.
- `cargo xtask check --all-features -j4` passed formatting, dependency checks, Clippy with warnings denied, 164 tests, 49 save cases, 47 ray cases, 65,568 light cases and the generator corpus. The Radeon `cargo xtask graphics all --rmlui` run also passed four startup captures, 20 Vulkan tests, the saved edit replay, both menu recordings, the developer inspector, a private Weston swapchain test and a presented game launch. The inspector recording includes F2 through F5, shadow preview, frustum and LPV diagnostics.
- `cargo xtask doctor --rmlui --binary target/debug/zigcraft` and a moved development package passed asset discovery from a clean directory. The package requires the recorded host libraries and the graphics driver. Its local-only notice preserves the source texture warning.

### World and platform checkpoint

- The generator checks now include 168 ordered requests alongside the 378 independent cases. For an unsaved Overworld chunk the default reproduces a fresh first request, independent of worker order. Three observed history-dependent cases are documented in [the generator notes](../crates/worldgen/README.md#reproducing-original-overworld-traces). Existing region data always takes precedence.
- An isolated save and eviction run traversed 1,536 chunks in 24 rounds and verified 96 seam meshes after teleport and reopen. It used seven workers and reached 14 outstanding jobs. See [the world runtime](../crates/world/README.md) for the immutable snapshot model, bounded work, backups and recovery.
- The keyboard, mouse, weather and inspector replays run with the graphics checks. Both UI implementations ran at 1.5× and 2× scale. Desktop placement has tests for negative monitor origins, rotation and fractional scale. Physical multi-monitor placement, controllers and speaker output remain device-specific checks. The local presentation test runs on a private Weston display with dummy audio.

### Release and tooling checkpoint

- `1ec4524c` isolated each tool’s game binary after a concurrent capture replaced the optional menu build. Running the software Vulkan suite with RmlUi and a regular hardware capture at the same time passed after the fix. The 56 regular frames reproduced earlier Rust images byte for byte. Compatibility mode again passed all 56 reference images with 92 pixels differing across the entire set.
- Both `cargo xtask package` and `cargo xtask package --rmlui` ran. Each installation moved to a directory with spaces in its name. From an empty directory, a cleared environment containing only a private home, runtime directory and Radeon ICD supported `--check-assets`, a direct Overworld capture and its respective menu capture. The two installs resolved 50 and 56 host libraries. Asset checks reported incomplete pack licensing for both development packs.
- `cargo xtask matrix --duration 1` produced 12 smoke files. `baseline assemble --require-complete-gpu`, `baseline validate` and comparing a selected file to the assembled result all passed. A separate five-second profile contained 3,025 consecutive submission IDs, matching GPU timings and visible terrain in every sample. These short runs test the tools only.
- `43ca2ef6` added validated [actor checkpoints](../crates/game/README.md#dynamic-entities) and the falling, tint and visibility recording. The four image checks and the seven weather image checks passed. The broad local suite passed 211 tests and the build without the inspector passed. Overworld V2 completed another 768 chunks of traversal and 48 seam rebuild checks.

### Recovery and arrival checks

- `d9c3eba0` covers failed window-close saves, key migration, lighting presets, the F6 shadow probe and sound device recovery. The storage test kept a damaged destination unchanged, verified that the writer lock and edit remained live, then checked the block after repair, retry and reopen. The sound test opened dummy output twice between missing-driver attempts.
- `1a784abd` enforces the workspace boundaries for the Vulkan backend, user interface, benchmark tools and game. Through `46623771`, `cargo xtask check --all-features -j4` passed 225 tests and four fuzz suites. The executable also checked without its default features. `cargo doc --locked --all-features --workspace --no-deps` passed with warnings denied. ShellCheck passed the local hook and installer.
- The Radeon `cargo xtask graphics all --rmlui --output screenshots/graphics-next` run passed 25 device tests, one presentation test, saved edits, both menu journeys, the developer overlays and the actor and weather comparisons. The F6 capture shows a target in the first shadow cascade. With an unavailable SDL audio driver the executable logged the fallback and finished its keyboard journey under private Weston.
- A cold teleport previously produced a blank frame in all three standard presets. The Rust recording backend now tests each of the five destinations. `cargo xtask matrix --duration 22 --scenarios teleport-eviction --trace --keep-going --output-dir benchmark-results/arrival` then ran the complete loop once per preset under the normal budgets. All 81,345 samples had consecutive submission IDs within their run, visible world geometry and matching GPU timestamps. The smallest visible chunk counts were 4, 16 and 22 for Low, Medium and High.

### Simulation and diagnostics

- `13686b4` distinguishes a missing column from empty cells in game rules and recorded block checks. A corner-crossing test verifies that an edit waits for the intervening chunk. The weather test checks that one frame containing eight simulation ticks samples the same three columns and produces the same drift as eight individual frames.
- `b43991c0` joins the streaming plan to camera draws in the client. The two-second Flat startup test used `ZIGCRAFT_DIAGNOSE_REGION=-1,-1,1,1`, validation and dynamic weather. The first report showed 9 resident and 20 missing targets. The next showed all 29 uploaded, 18 passing camera culling and 11 outside the view.
- `eae992a0` exposes the elapsed GPU time between consecutive submissions to the inspector and the [profiling tools](profiling.md). It keeps frame intervals and the sampling clock in double precision. Tests check device timer wrap, overlapping submissions, duplicate measurements, slot drains, resizing and offscreen captures.
- At `3296b3b9` the local debug suite passed 232 tests, all four fuzz groups, the optional-feature checks and documentation with warnings denied. Radeon passed 25 device tests and the private Weston presentation test. Both [menu recordings](ui-architecture.md#changing-a-menu) renamed a save, reopened it with its original seed, cancelled deletion and then explicitly removed it at all three tested resolutions. A keyboard journey presented 37 frames with the sound device unavailable.
- The optimized tests at that checkpoint passed 233 cases including the wider terrain survey. The normal Overworld and Overworld V2 soaks traveled 1,536 and 1,024 chunks respectively with seven workers. The 160 seam checks passed across 40 save and reopen cycles. Shader validation passed all 40 compiled modules. The asset check passed the byte limits and reported both placeholder notices.
- At `62c2ebbc`, formatting, Clippy and 36 tests for `xtask` and `zc-benchmark` passed. `cargo xtask trace` checked nine archived traces. The machine was also in use during the repetitions. Further timed and graphical runs stopped to limit device load. No performance threshold was relaxed.
- `cargo xtask graphics all --rmlui` also passed on Lavapipe with private Weston. The release lighting matrix on Radeon passed 56 direct comparisons with the original using `--legacy-lighting`. Only 92 pixels differed and the maximum channel error was 1.571 linear 8-bit units. The regular renderer reproduced its earlier 56 Rust captures exactly. Local comparison reports are under `screenshots/precut-compat` and `screenshots/precut-normal`.

### Rollback exercise

The original Flat executable created a temporary library entry at seed 12345 under a private Weston compositor. The test kept the original world, including its four regions, and opened an independent copy in Rust. It verified a byte-identical metadata backup, broke and replaced a block across a seam and checked that a new Rust process rendered the same image. A separate restored copy was identical to the original directory before opening it again in Zig.

Zig also opened a disposable copy of the modified world and preserved the edited region bytes. It rewrote `level.dat` on exit. Rust detected the competing older backup and refused to overwrite either metadata file. Following the [recovery procedure](../crates/world/README.md#import-and-recovery) on another working copy kept both original metadata versions, reproduced the stone edit and rendered the same PNG. The two exercises are recorded locally in `target/reference/restore-1.log` and `target/reference/roundtrip.log`.

### Rust-only checkout

The local checkpoint `87d2566c` retains both source trees, the comparison
data and the Rust tools. Use the original revision `6346dc24` for the Zig
toolchain configuration. Keep a separate, complete copy of the original
world library for that executable.

At `508d3c2e` the branch removed the Zig sources, build graph, bundled
Zig and stb libraries, 19 generated shader binaries and superseded local
scripts. GLSL sources and the optional C++ bridge for RmlUi remain. The
Rust shader crate compiles the bytecode in Cargo's output directory.
The local commands use no Zig toolchain. Hosted workflows and their
automation still assumed the old layout at that checkpoint.

The release builds, relocated packages, saved edit, menu journeys,
captures and timed workloads above ran before the source removal. To
limit load on the shared PC the post-removal check uses CPU-only work.
It does not repeat those graphical workloads.

The final check ran offline in the unit shell with no Zig on the path,
no display, Vulkan device discovery disabled and a new Cargo target
directory. It used two low-priority jobs on one physical core. To reduce
compilation cost the check disabled debug info, incremental compilation
and the development profile's broad dependency optimization override.
The checked-in release and development profiles are unchanged.

```sh
cargo fmt --all -- --check
cargo build --locked --offline --workspace --all-features --config 'profile.dev.package."*".opt-level=0'
cargo test --locked --offline -p xtask -p zc-benchmark --all-features --config 'profile.dev.package."*".opt-level=0'
```

The build produced all 40 shader modules in the new target and none
under `assets`. The new `xtask doctor --rmlui --binary` check resolved
56 host libraries. The executable's `--check-assets` read five presets,
81 texture tiles, six fallback tiles and the font. Asset budgets passed
with the two existing development pack license warnings. The 36 tooling
tests passed and the newly built trace reader checked a 10,091-frame
recording. The local log is `target/reference/light-fresh.log`.
