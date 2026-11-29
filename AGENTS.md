# ZigCraft Agent Guide

## Toolchain and commands

- Use Zig 0.16.0 through devenv. Wrap every Zig build/test/format command in `devenv shell`; CI uses the narrower `--profile unit` and `--profile graphics` profiles.
- Build/run:
  ```bash
  devenv shell zig build
  devenv shell zig build run
  devenv shell zig build -Doptimize=ReleaseFast
  ```
- Format all Zig code, not only `src/` (the local hook is less strict than CI):
  ```bash
  devenv shell zig fmt src/ modules/
  devenv shell zig fmt --check src/ modules/
  ```
- `zig build test` is the broad suite: aggregate/module tests, fuzz roots, shader compilation/validation, SPIR-V size checks, and shadow ABI checks.
  ```bash
  devenv shell zig build test
  devenv shell zig build test -Dtest-filter="name"
  # Equivalent runtime-filter form:
  devenv shell zig build test -- --test-filter "name"
  ```
- Graphics/runtime verification is separate:
  ```bash
  devenv shell zig build test-integration -Dskip-present=true
  devenv shell zig build test-robustness
  ```
- `-Dskip-present=true` only suppresses presentation; SDL/Vulkan initialization still needs a display/compositor and driver. Use the repo skills `headless-crash-test`, `headless-screenshot`, `headless-benchmark`, or `headless-graphics-verification`, and always bound game/graphics commands with a timeout.
- For deterministic startup checks, combine `-Dskip-present`, `-Dauto-world=<normal|overworld|overworld-v2|flat|test>`, and `-Dstartup-diagnostic-seconds=N`. `-Dchunk-debug-mode` disables water, caves, and decorations; selectively restore `water,watergen,waterrender,caves,decorations` with `-Dchunk-debug-enable=`.

## Benchmarks and generated artifacts

- The benchmark harness is a separate build step; do not pass benchmark presets to ordinary `run` and assume benchmarking is active:
  ```bash
  devenv shell zig build benchmark -Doptimize=ReleaseFast \
    -Dbenchmark-preset=low -Dbenchmark-scenario=traversal \
    -Dbenchmark-duration=60 -Dbenchmark-output=zig-out/benchmark-low.json
  ```
  Scenarios are `stationary`, `traversal`, `rapid-turn`, and `teleport-eviction`. Prefer the `headless-benchmark` skill for bounded runs.
- Focused CPU-only tools: `devenv shell zig build worldgen-report` and `devenv shell zig build worldgen-climate-snapshot`. Pass climate snapshot arguments after `--`, e.g. `devenv shell zig build worldgen-climate-snapshot -- --seed 42 ...`.
- Building/tests compile GLSL and write tracked `*.spv` files beside sources in `assets/shaders/vulkan/`. After intentional shader-size changes, run `./scripts/update_spirv_baseline.sh`; `docs/shaders/spirv-sizes.json` and shadow runtime SPIR-V parity are test-enforced.
- New/changed textures go through `./scripts/process_textures.sh <pack> 512`; preserve licensing/attribution for placeholder assets.

## Architecture boundaries

- `src/main.zig` and `src/game/app.zig` wire the executable. Reusable session/player/settings/benchmark logic belongs in `modules/game-core`; screens belong in `modules/game-ui`.
- `engine-rhi` owns rendering contracts and opaque handles; `engine-graphics` owns the Vulkan backend, render passes, resources, and pipelines. Vulkan is currently the only backend, so interface changes usually require both the RHI vtable/contracts and Vulkan implementation.
- `world-core` owns shared block/chunk/coordinate types; world generation is split across `world-worldgen-*` packages; `world-meshing` owns chunk mesh/storage; `world-runtime` coordinates streaming, lighting, GPU meshing, mutation, and rendering; `world-persistence` owns saves/regions.
- Never call RHI/SDL from worker jobs. Pin chunks while background jobs hold them and synchronize shared mesh/chunk state with the project mutex abstraction.
- Convert global coordinates with `worldToChunk`/`worldToLocal` from `world-core`; chunk coordinates are floor-divided, so ad-hoc truncating division is wrong for negative positions.
- GPU-shared structs and shader blocks are ABI contracts. Use explicit layouts (`extern`/packed as appropriate), assert sizes/offsets, and update CPU, GLSL, descriptors, and backend bindings together.

## Graphics hazards

- Dedicated transfer queues cannot upload exclusive graphics buffers safely with semaphore synchronization alone; queue-family release/acquire ownership transfers are required. Until implemented, keep these uploads on the graphics family.
- A descriptor set update affects all previously recorded commands that bind that set when execution happens. Terrain/water or direct/indirect streams that need different buffers require immutable/per-layer descriptor sets, not sequential updates to one set.

## Verification and CI

- Match verification to the change, but graphics/RHI/shader/runtime work normally requires: format check, `zig build test`, ReleaseFast build, integration/robustness as relevant, and the appropriate headless graphics skill. CI additionally runs Debug and ReleaseSafe tests and Lavapipe/Weston integration smoke tests.
- Install the repo pre-push hook with `./scripts/setup-hooks.sh`, but do not treat it as CI parity: it formats only `src/` and omits ReleaseSafe and graphics jobs.

## Git workflow

- Branch from and target PRs to `dev`; do not push directly to `dev` unless explicitly requested. Branch prefixes are `feature/`, `bug/`, `hotfix/`, and `ci/`.
- PR titles and commits use conventional types: `feat`, `fix`, `refactor`, `test`, `docs`, `ci`, `chore`, `perf`, `build`, `style`, or `revert`.
- Every non-merge PR commit needs a DCO trailer; create commits with `git commit -s`.

## Default workflow for issue fixes

This repository delegates authority to agents to complete issue-fix requests such as “Fix issue #123” through a merged PR. This standing authorization applies only to the requested fix and is subject to higher-priority instructions and permissions. Honor any explicit instruction to stop earlier; otherwise, proceed without asking separately to commit, push, open the PR, or merge it.

1. Read the issue and its acceptance criteria. Create a topic branch from `dev` using the branch conventions above, and implement a focused fix. Run the relevant tests, lint, and type checks, following the verification guidance above and the CI workflows relevant to the change.
2. Commit only the scoped changes with `git commit -s` and a conventional commit message. Push the topic branch and open a PR against `dev`, the repository's default branch, with a conventional title. Reference the issue with `Fixes #123` if the PR fully resolves it; otherwise, link the issue without a closing keyword. Summarize the changes and report which checks ran and their results.
3. Follow CI and review feedback on the PR, including the OpenCode review gate when applicable. Address feedback, fix failures caused by the change, push updates, and recheck the latest revision. Once all required checks and approvals are satisfied and the standing authorization above still applies, squash and merge through the PR. Never bypass branch protection, required checks, or required reviews.
4. Confirm that GitHub reports the PR as merged, then report the PR link and verification results. If permissions, an external approval, or another blocker prevents completion, report exactly what's pending and who needs to act.
