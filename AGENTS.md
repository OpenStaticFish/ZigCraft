# Craftination Agent Guide

## Toolchain and commands

Use the checked-in Rust toolchain and Cargo.lock through devenv. Run from
the workspace root. Keep builds and tests local when requested.

```sh
devenv shell -- cargo build --locked
devenv shell -- cargo build --locked --release
devenv shell -- cargo fmt --all
devenv shell -- cargo fmt --all -- --check
devenv shell --profile unit -- cargo xtask check --all-features
devenv shell --profile unit -- cargo test --locked -p zc-game movement
```

- `cargo xtask check` inspects dependencies, formatting, Clippy, tests and
  deterministic fuzz cases. Full workspace tests include shader compilation,
  SPIR-V validation, size budgets and shadow layout checks. Use
  `--cpu-only` for simulation and tools or `--release` for optimized tests.
- Use `cargo xtask doctor --rmlui` for toolchain and native library checks.
  To build both menu frontends use `cargo build --locked --features rmlui`.
  Choose the retained UI with the runtime switch `--ui rmlui`.
- Use the repository skills `headless-crash-test`, `headless-screenshot`,
  `headless-benchmark` and `headless-graphics-verification` as appropriate.
  Bound all game and graphics processes with a timeout. Offscreen Vulkan
  needs a driver. Actual presentation tests use an isolated Weston session.
- For startup diagnostics use `--skip-present --defaults --data-dir <tmp>
  --auto-world normal --startup-diagnostic-seconds 10`. Other worlds are
  `overworld-v2`, `flat` and `test`. `--chunk-debug-mode` disables water, caves
  and decorations. Use `--chunk-debug-enable watergen,waterrender,caves,decorations`
  to restore selected parts.

## Local verification

```sh
timeout 1200s devenv shell --profile graphics -- cargo xtask graphics all --rmlui
timeout 600s devenv shell --profile graphics -- cargo xtask graphics dpi --rmlui
timeout 600s devenv shell --profile graphics -- cargo xtask replay --validation
timeout 600s devenv shell --profile unit -- cargo xtask soak --rounds 12
```

- Match verification to the change. For rendering, shader, runtime and
  platform work, run formatting, the broad suite, a release build and the
  relevant graphics checks. Verify shader changes using the lighting scenes.
- Run `cargo xtask graphics integration` for the GPU tests and two-process
  save replay. The `robustness`, `smoke`, `ui`, `actors`, `weather` and `presentation`
  suites can also be run separately. Keep test data in temporary directories.
- Install the pre-push hook with `./scripts/setup-hooks.sh`. It runs
  `cargo xtask check --all-features`. It omits GPU and optimized tests.
- See [local commands](docs/commands.md) for launch options and migration
  details and [Rust CI](docs/ci-test-guardrails.md) for hosted checks.

## Benchmarks and generated artifacts

```sh
timeout 600s devenv shell --profile graphics -- cargo xtask benchmark \
  --preset low --scenario traversal --duration 60 --evidence \
  --output benchmark-results/low.json
devenv shell -- cargo xtask worldgen report
devenv shell -- cargo xtask worldgen climate --seed 42
```

- Keep benchmarking separate from normal play. The release harness uses
  stationary, traversal, rapid-turn and teleport-eviction. Run one at a
  time on a quiet machine with matched settings and full GPU coverage.
  Keep SLO failures and logs separate from accepted measurements.
- Compiled shaders live in Cargo's build output. Review any intentional
  size change, run `cargo xtask shaders update` and verify with
  `cargo xtask shaders check`. Keep GPU layouts and the four-cascade
  shadow block consistent across Rust and GLSL.
- Process texture sources with `cargo xtask assets process <pack> 512`,
  then `cargo xtask assets check --all --include-untracked`. Keep attribution.
  The placeholder packs and resulting development package are for local use.

## Architecture boundaries

- `apps/craftination` constructs the native host and owns startup and shutdown.
  Gameplay rules, player physics, actors and inventory live in `zc-game`.
  The client owns menu flow, preferences, world view extraction and input
  routing. Platform code owns SDL, audio and crash diagnostics.
- `zc-environment` separates time, weather, atmosphere and cloud geometry.
  Simulation advances on fixed ticks. Rendering consumes snapshots.
- `zc-voxel` owns IDs, light, chunks and spatial queries. Use
  `BlockPos::chunk`, `BlockPos::local` or `ChunkPos::from_world` for floor
  division at negative coordinates. Preserve generator IDs in saves.
- `zc-worldgen` owns generators and reports. `zc-world` manages residency,
  light propagation, edits and streaming. `zc-meshing` emits CPU geometry.
  `zc-world-store` owns catalog, metadata, region codecs and the writer.
  Flush before switching sessions. Validate changes on copies of saves.
- Workers hold immutable snapshots with revisions. Drop stale results on
  edits or eviction. Keep all device and SDL calls on the owning thread.
  Use `cargo xtask check --boundaries` to verify crate dependencies.

## Graphics hazards

- `zc-render-api` defines typed frame and resource contracts.
  `zc-renderer` owns visibility, camera history, pass planning and resource
  generations. `zc-vulkan` owns the backend and all native handles.
- Use explicit GPU layouts, assert sizes and offsets, and update GLSL,
  descriptors and host bindings together. Keep unsafe native operations
  isolated and explain their invariants.
- Keep uploads on the graphics queue family. A dedicated transfer family
  requires explicit release and acquire barriers for exclusive buffers.
- Never update a descriptor set to switch streams already recorded in a
  command buffer. Use immutable per-stream sets and retire resources after
  their final submission completes.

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

### Review and merge automation

- Only unresolved critical or high findings block a completed AI review.
  Leave medium and low findings for follow-up. Do not draft the PR, disable
  auto-merge, push, or rerun CI solely for advisory comments or a prose
  recommendation. Respect human change requests and all required checks.
- Use the existing review for the same PR, head, base and merged tree.
  A new temporary merge SHA alone does not require a new review. The Build
  completion workflow repairs a missing gate. If recovery is needed, check
  for an active run first, then follow [the recovery procedure](docs/ci-test-guardrails.md).
  Never repeatedly dispatch reviews to obtain a different verdict.
