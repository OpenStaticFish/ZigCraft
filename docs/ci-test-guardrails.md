# Rust CI and test guardrails

[Build](../.github/workflows/build.yml) runs on pull requests to `dev`,
pushes to `dev`, nightly at 02:17 UTC and on manual dispatch. The two stable check names are
`build` and `unit-test`. Both require the change classifier to succeed.
Each selected job must pass. A skipped job counts only when the classifier
explicitly deselected it.

Compilation, formatting, both unit profiles, shaders and graphics start
independently after classification. The final gates still wait for every
selected dependency. This trades some runner time on failing builds for
shorter feedback on successful ones.

## Selecting work

[The shared classifier](../.github/workflows/ci-changes.yml) reads the
full diff, including both sides of a rename. For pull requests it compares
the head with the merge base, even after a follow-up push. Nightly and
manual Build runs select all Linux checks. Game changes pushed to `dev`
run the full Linux suite, including shader validation, and workspace coverage.

| Change | Checks selected by Build and Coverage |
| --- | --- |
| Eligible Rust PR (below) | One job for workspace formatting, affected-package Clippy and debug tests |
| Other Rust PR | Formatting, release build, unit matrix, graphics and coverage |
| Cargo manifests, lockfile, build scripts, toolchain or shared setup | The above plus dedicated shader validation |
| GLSL or shader crate | Game checks plus shader validation, with formatting for Rust source |
| SPIR-V size baseline alone | Shader validation |
| Replay input, validation settings or Lavapipe setup alone | Graphics |
| Coverage workflow commands alone | Coverage |
| Documentation or routine repository automation alone | No game checks |

Mixed changes combine these selections. New, unclassified paths select the
game checks. The [diff reader](../scripts/ci_changed_paths.rb) ignores
comments, formatting and literal runner-label changes in the three routed
workflows. The [routing rules](../scripts/ci_changes.py) keep repository
checks such as lint, security and workflow validation independent.

### Affected packages on pull requests

The fast path accepts Rust files under `src/` in `crates/game`,
`crates/worldgen` and `tools/benchmark`. It also accepts Rust integration
tests directly under `tests/` in those packages and in
`crates/{assets,environment,meshing,voxel,world,world-store}`.
Documentation can accompany these edits. A change to a shared fixture,
engine source, build input or replay, for example, restores broad checks.

The [affected job](../scripts/ci_affected.py) reads locked Cargo metadata
and follows workspace path dependencies backwards from each changed source
package. It includes indirect consumers and optional, target-specific,
build and dev dependencies. When that graph reaches `craftination`, the
job checks both the shipping defaults and the no-default-features build.
World generation source changes run the full
`cargo xtask fuzz --suite generation` corpus.

Standalone integration tests add only their own package. The job verifies
that Cargo lists each `tests/*.rs` file in the selected directory as an
enabled test target. Changes to nested files use broad checks because
they can be conditional modules or data fixtures. Neither route guarantees
that tests behind platform conditions run on Linux.

One runner reuses the debug compiler cache, checks formatting and runs
all-feature Clippy and debug tests for the selected packages. The `build`
gate requires that job to pass and `unit-test` requires `build`. Release,
graphics, workspace-wide tests and coverage run after merge. To reproduce
a gameplay change or a test-only edit locally:

```sh
AFFECTED_ROOTS='["crates/game/src"]' devenv shell --profile unit -- python3 scripts/ci_affected.py
AFFECTED_ROOTS='["crates/voxel/tests"]' devenv shell --profile unit -- python3 scripts/ci_affected.py
```

## Toolchain and build

Linux jobs use the [Rust setup action](../.github/actions/setup-rust/action.yml)
and the project's devenv profiles. The CLI comes from the nixpkgs revision
in [devenv.lock](../devenv.lock). The workspace pins the compiler in
[rust-toolchain.toml](../rust-toolchain.toml) and its dependencies in
[Cargo.lock](../Cargo.lock). The
[`cargo xtask` alias](../.cargo/config.toml) runs the locked workspace tool.
The Cargo cache contains registry indexes, archives and Git dependency
databases. Each job builds its own executables and shaders. Credentials
and the Cargo target directory stay out of this cache.

[Prebuild CI environment](../.github/workflows/warm-devenv.yml) realizes the
unit, graphics and coverage shells on `dev`. It runs on environment changes,
twice weekly and on demand. PRs editing the warm-up workflow exercise the
same profiles without publishing. Jobs restore the matching Nix store before
installing devenv; misses build normally. Only the `dev` warm-up publishes it.

Cargo parallelism respects CPU affinity, cgroup v2 quotas and available
memory (2 GiB reserved plus 2 GiB per worker, minimum one). Build uses
separate 512 MiB sccache directories for release, each unit profile and
graphics. Only successful push jobs on `dev` publish weekly snapshots.
PRs and manual runs restore compatible snapshots without uploading copies.
The cache reuses matching objects, not complete targets. Compare cache hits
in the compiler statistics with the `cargo-release-timings` HTML artifact.
The compile summary lists the slowest units and the actual linker; pinned
Linux x86-64 Rust already uses bundled LLD.

On the full route, `build` checks formatting and the Linux release binary, including
native dependencies and asset discovery. The uploaded binary is for build
inspection. It needs native libraries and game data. The placeholder texture
packs are restricted to local use. A manual dispatch can additionally build
experimental Windows and macOS binaries with the optional UI features off.

The `unit-test` gate covers two profiles. Both check crate boundaries,
Clippy, all-feature workspace tests and deterministic fuzz cases. The
optimized test profile keeps overflow checks enabled. The debug job also
checks the game without default features. To reproduce these checks locally
from the repository root, choose the relevant command below.

```sh
devenv shell --profile unit -- cargo fmt --all -- --check
devenv shell --profile unit -- cargo build --locked --release -p craftination
devenv shell --profile unit -- cargo xtask doctor --binary target/release/craftination
devenv shell --profile unit -- cargo check --locked -p craftination --no-default-features
devenv shell --profile unit -- cargo xtask check --all-features
CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true devenv shell --profile unit -- cargo xtask check --all-features --release
```

## Shaders and Vulkan

The shader job compiles GLSL, validates SPIR-V, checks the size budgets
and verifies shadow layouts. The graphics job selects the devenv Mesa
Lavapipe driver and Khronos validation layers. The Rust harness owns a
private Weston compositor for presentation. Other checks use offscreen
Vulkan, including world startup, robust buffer access, a two-process save
replay, menus with both UI frontends, actors and weather. A failing process
or a validation error in the log fails the job. Failed runs retain logs,
available screenshots and crash diagnostics.

```sh
devenv shell --profile unit -- cargo xtask shaders check
timeout 3600s devenv shell --profile graphics -- bash -c \
  'VK_DRIVER_FILES="$ZIGCRAFT_LAVAPIPE_ICD" cargo xtask graphics all --rmlui --compositor pixman'
```

Graphics, benchmarking and profiling share the
[Lavapipe setup](../.github/actions/setup-lavapipe/action.yml) and
[validation log check](../.github/actions/check-vulkan-log/action.yml).
The [command reference](commands.md) also lists narrower graphics suites.

## Coverage and sanitizers

[Coverage](../.github/workflows/coverage.yml) uses
[cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and the pinned
compiler's LLVM tools. It saves `coverage/lcov.info` in the `rust-coverage`
artifact. If collection fails, the job repeats the workspace tests without
instrumentation to expose test failures. Codecov and same-repository PR
comments are advisory. The comment job has no checkout and runs separately
from the job that executes code.

```sh
mkdir -p coverage
devenv shell --profile coverage -- rustup component add llvm-tools-preview
devenv shell --profile coverage -- cargo llvm-cov --locked --workspace --all-features --lcov --output-path coverage/lcov.info
```

[Sanitize](../.github/workflows/sanitize.yml) runs on Saturdays and on
manual dispatch. It installs a separately pinned nightly with `rust-src`
for [Rust AddressSanitizer](https://doc.rust-lang.org/unstable-book/compiler-flags/sanitizer.html).
It rebuilds the standard library with `-Zbuild-std` for the explicit Linux
target and checks debug and release tests. The normal project toolchain
stays pinned to stable. Look for the matching profile's log on failure.

## Assets, measurements and automation

- [Asset Budget](../.github/workflows/asset-budget.yml) compares all packs
  against the PR base, the previous push commit or the manual base
  `origin/dev` using `cargo xtask assets check`.
- [Benchmark](../.github/workflows/benchmark.yml) is manual. It uses the
  [Rust matrix](benchmarks/README.md) for three presets and four scenarios.
  Hosted timings are report-only. Baseline publication requires the matrix
  to succeed, complete GPU samples, a clean validation log and a validated
  baseline. Bencher uses a separate `ubuntu-24.04-lavapipe-rust-world-v1`
  testbed when configured.
- [Profiling](../.github/workflows/profiling.yml) records a fixed-world
  traversal. It verifies the [frame trace](profiling.md) and preserves
  CSV, Perfetto, Tracy and slow-frame output when available.
- [The test writer](../.github/workflows/opencode-test-writer.yml) accepts
  one new Cargo integration target under the selected crate's `tests/`
  directory. Validation uses a separate Git index, vendored dependencies
  and network-disabled containers for formatting, the focused target and
  workspace tests. Publication requires the same validated tree.
- [OpenCode review](../.github/workflows/opencode-pr.yml) runs from trusted
  `dev` after the first DCO run succeeds for a PR event (open, push,
  reopen or ready for review). Both automatic and manual publication require
  a successful DCO run for the head and independently verify sign-offs on
  every non-merge commit in the pinned range. After a DCO rerun, use manual
  recovery to avoid duplicate inference.
  It accepts same-repository, non-draft human PRs to `dev` from trusted
  actors. It reads the pinned diff as data and posts prose and a six-field
  JSON verdict. Only critical and high priority findings block a complete
  review. Medium and low findings, confidence and recommendation are advisory.
  Missing, incomplete, invalid, failed or stale reviews cannot pass.
  Rollout requires effective `dev` rules for `build`, `unit-test`,
  `signed-off-by` and `ai-merge-gate`. Both `signed-off-by` and
  `ai-merge-gate` must be restricted to GitHub Actions (app `15368`).
  This trusts the Actions app across workflows. The publisher refuses
  unrestricted sources and verifies this run's pending
  GitHub Actions statuses on both head and candidate before requesting merge
  and before posting success. If either check fails, publication stops.
  After successful inference, a separate job requests GitHub squash auto-merge
  for the reviewed head while `ai-merge-gate` is pending, then rechecks head
  and base before passing the gate **only on the test merge commit**. Its
  parents must match the reviewed base and head. GitHub enforces `build`,
  `unit-test`, thread resolution and all other branch rules.
- **Review reuse.** A dedicated verdict job records the PR number, head,
  merged tree and decision in GitHub's job and step metadata. The `ai-review`
  status locates the attempt. Reuse requires the trusted `dev` workflow on
  the exact base and a successful verdict job and step for these inputs.
  A status, comment or successful run alone cannot authorize a merge.
  Gate repair and optional squash requests leave this record intact.
- **Replacement test merges.** GitHub can regenerate the test merge with
  identical parents and files. The publisher checks for this during review
  and retries once if replacement races the final status write. If it moves
  again, publication stops and reports the need for recovery. A successful
  `Build` completion can restore missing or interrupted publication without
  invoking the model or rerunning tests.
  A changed head, base or tree needs fresh review. Blocking findings stay
  blocked on the same revision. Advisory findings can be handled separately.
- **Queued squash.** If GitHub leaves squash auto-merge enabled after
  `build`, `unit-test` and `signed-off-by` pass on the head and the review passes on the
  test merge, the publisher can make one normal merge request with the
  expected head SHA. It rechecks DCO, the active rules, PR and candidate.
  A refusal leaves GitHub's protections in place and does not restart CI.
- **Recovery.** Check for an active review or repair first. If the gate is
  still missing, dispatch `opencode-pr.yml` on `dev` with `pr_number` and
  the full current `head_sha`. This reuses an eligible completed verdict.
  For retries, rerun **all jobs** so both pending statuses belong to the
  same attempt. Rerunning only failed jobs cannot refresh the binding.
  If another auto-merge method is already selected, a maintainer must
  disable that request before recovery.
- [Workflow Validation](../.github/workflows/workflow-validation.yml)
  checks workflow syntax, routing, publication and proposal restrictions.
  It independently requires [GitHub cache access](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idcache-mode)
  to be disabled in the three OpenCode callers that process untrusted input.
  The actionlint exception is limited to the unsupported key in those files.
