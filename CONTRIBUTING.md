# Contributing to Craftination

Thank you for your interest in contributing to Craftination! This is primarily a solo, AI-assisted project, but well-scoped contributions are welcome. This document covers the development workflow, coding conventions, and how to get started.

---

## Table of Contents
- [Quick Start](#quick-start)
- [Development Environment](#development-environment)
- [Branching Strategy](#branching-strategy)
- [Workflow](#workflow)
- [PR Templates](#pr-templates)
- [Code Style](#code-style)
- [Testing](#testing)
- [Common Tasks](#common-tasks)

---

## Quick Start

Clone the repository, install [devenv](https://devenv.sh/) and use the
checked-in Rust toolchain. The game needs an SDL3-compatible display and
a [compatible Vulkan driver](crates/renderer/README.md). CPU tests run
without a display or a device.

```sh
devenv shell
cargo xtask doctor --rmlui
cargo build --locked
cargo xtask check --all-features
```

To enable the local pre-push checks, run `./scripts/setup-hooks.sh` once
from the checkout. It configures Git to use the repository's hook directory.

## Development Environment

From the development shell, `cargo run --locked` launches the default game.
Use `--release` for profiling and interactive performance checks. The optional
RmlUi frontend uses `cargo run --locked --features rmlui -- --ui rmlui`.
Use `cargo check --locked --workspace --all-targets` for a fast compilation
check. The workspace lockfile is checked in. Keep dependency updates focused.

`cargo xtask check --cpu-only` exercises the Rust simulation and tools.
`cargo xtask check --all-features` includes native integrations. Both
check formatting, dependency boundaries, tests, Clippy and deterministic
mutations. The [command reference](docs/commands.md) explains the other
local workflows and runtime flags. See [Rust CI and test guardrails](docs/ci-test-guardrails.md)
for the hosted jobs and how to reproduce them.

---

## Branching Strategy

```
main        <- Production-ready code
 |
dev         <- Staging branch for integrated features
 |
 +- feature/*  <- New features
 +- bug/*      <- Non-critical bug fixes
 +- hotfix/*   <- Critical bug fixes (crashes, data loss)
 +- ci/*       <- CI/workflow changes
```

### Branch Types

| Branch Type | Purpose | Merge Flow | Examples |
|-------------|---------|-------------|----------|
| `feature/*` | New features, enhancements | `feature -> dev -> main` | `feature/terrain-improvements` |
| `bug/*` | Non-critical bugs | `bug -> dev -> main` | `bug/rendering-artifact` |
| `hotfix/*` | Critical bugs (crashes, data loss) | `hotfix -> dev -> main` | `hotfix/crash-on-load` |
| `ci/*` | CI/workflow changes | `ci -> dev -> main` | `ci/update-runner` |
| `dev` | Staging/integration | All PRs target dev | - |
| `main` | Production | `dev -> main` promotions | - |

### Branch Naming Guidelines
- Use **kebab-case** for branch names
- Be descriptive: `feature/terrain-improvements`, `bug/chunk-leak`, `hotfix/save-corruption`
- No strict format required (issue numbers optional)
- CI branches: `ci/` prefix for `.github/` changes

---

## Workflow

### 1. Start a New Feature or Bug Fix

```bash
# Always branch from dev
git checkout dev
git pull origin dev

# Create your branch
git checkout -b feature/your-feature-name
# or
git checkout -b bug/your-bug-fix
# or
git checkout -b hotfix/critical-fix
# or
git checkout -b ci/workflow-change
```

### 2. Make Changes

Follow the coding conventions in [Code Style](#code-style) below. The [AGENTS.md](AGENTS.md) file contains detailed internal guidelines used by AI coding agents and may also be a useful reference.

```bash
# Format your code before committing
devenv shell -- cargo fmt --all

# Run tests
devenv shell -- cargo xtask check --all-features
```

### 3. Commit Changes

Use conventional commits for clear commit messages and PR titles. Allowed types are `feat`, `fix`, `refactor`, `test`, `docs`, `ci`, `chore`, `perf`, `build`, `style`, and `revert`.

```
feat: add terrain generation improvements
fix: resolve chunk mesh memory leak
ci: update runner configuration for faster builds
refactor: extract lighting calculation to separate module
test: add unit tests for Vec3 operations
docs: update CONTRIBUTING.md with workflow changes
```

### Developer Certificate of Origin (DCO)

Every PR commit must include a `Signed-off-by` trailer certifying the Developer Certificate of Origin. Create signed-off commits with `git commit -s`:

```bash
git commit -s -m "fix: resolve chunk mesh memory leak"
```

If a commit is already created, amend it with `git commit --amend -s` before pushing. The DCO check validates the trailer on every PR commit.

### 4. Push & Create PR

```bash
# Push your branch
git push origin feature/your-feature-name
```

- Open a PR on GitHub
- Select the appropriate template (feature, bug, hotfix, ci)
- **Base branch: `dev`** (all PRs should target `dev`)
- Mark as **[Draft]** if work-in-progress

### 5. Review & Merge

- Wait for the `build` and `unit-test` gates and required OpenCode review.
  The `unit-test` gate includes `integration-test` when graphics checks apply.
- Address review feedback
- Once approved, merge using **Squash and merge**
- Delete your branch after merging

### 6. Promote to Main (for maintainers)

When `dev` has stable features ready for production:

```bash
# Create PR from dev -> main
git checkout main
git pull origin main
git checkout -b promote/dev-to-main-$(date +%Y%m%d)
git push origin promote/dev-to-main-$(date +%Y%m%d)
```

- Create a PR with base `main`, compare `dev`
- Verify all CI checks pass
- Merge after final review

---

## PR Templates

We have 4 PR templates to help standardize contributions:

- **feature.md** - New features and enhancements
- **bug.md** - Non-critical bug fixes
- **hotfix.md** - Critical issues requiring immediate attention
- **ci.md** - Workflow and CI changes

Each template includes:
- Type classification
- Related issue links
- Checklist of requirements
- Testing steps

---

## Code Style

- Use Rust 2024, rustfmt, descriptive module names and focused public APIs.
  Public types use `PascalCase`, modules, files and functions use `snake_case`,
  and constants use `SCREAMING_SNAKE_CASE`.
- Keep platform, UI and graphics dependencies out of the simulation.
  Run `cargo xtask check --boundaries` after changing a dependency.
- Represent ownership with Rust types. Pass immutable snapshots to workers,
  cancel obsolete work, and validate revisions before publishing results.
  Keep SDL and Vulkan on the owning thread.
- Handle recoverable errors explicitly. Add context at application and file
  boundaries. Keep unsafe code confined to necessary native interfaces and
  document the safety invariant at each operation.
- Use `//!` for module documentation and `///` for public APIs. Include
  units and coordinate spaces where they affect correctness.

## Testing

Unit tests live next to the implementation. Integration tests under
`crates/<name>/tests` use public interfaces. Recordings for UI interactions,
weather and editing are in [tests/replays](tests/replays/). Include the
smallest regression test that exercises the observed failure.

```sh
cargo fmt --all
cargo test --locked -p zc-game movement
cargo xtask check --all-features
cargo xtask graphics all --rmlui
cargo xtask graphics dpi --rmlui
```

The graphics runs require a Vulkan driver and validation layers. They use
temporary data and bounded runs. For rendering changes review the
[lighting captures](docs/lighting-phase0-baselines.md) and relevant quality
presets. For performance changes use a quiet machine and the
[benchmark protocol](docs/benchmarks/README.md).

## Common Tasks

### Adding a block

1. Append a stable ID and definition in [block.rs](crates/voxel/src/block.rs).
   Keep the [capacity policy](docs/roadmap/block-id-capacity.md) in mind.
2. Define collision, opacity, emission, render pass, face textures and shape.
   Extend the [mesher](crates/meshing/src/) if a shape needs custom geometry.
3. Add attributed textures. Preview with `cargo xtask assets process <pack>
   512 --dry-run`, then write the maps and check budgets and notices.
4. Test saved IDs, light, collision, mesh seams and inventory presentation.

### Working on shaders

Edit [GLSL](assets/shaders/README.md) and update the corresponding Rust
layouts, descriptors and pipeline state together. Check size and reflection
with `cargo xtask shaders check`. Review any budget change explicitly.
Use a recording test for pass order and a device test for the pixel result.

### Adding a simulation system

Follow the [environment example](crates/environment/README.md). Advance
game rules on fixed ticks, identify their inputs, then expose a snapshot to
the client. Test the rules on the CPU before adding a renderer or a menu
control. Use the [workspace map](README.md#engine-layout) to find the owner
of a particular dependency.

---

## Getting Help

- 📖 [Issues](https://github.com/OpenStaticFish/Craftination/issues) - Report bugs or request features
- 💬 [Discussions](https://github.com/OpenStaticFish/Craftination/discussions) - Ask questions
- 📚 [AGENTS.md](AGENTS.md) - Agent coding guidelines

---

## License

By contributing, you agree that your contributions will be licensed under the project's license.
