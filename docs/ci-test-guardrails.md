# Rust CI and test guardrails

[Build](../.github/workflows/build.yml) runs on pull requests to `dev`,
pushes to `dev` and manual dispatches. The two stable check names are
`build` and `unit-test`. Both require the change classifier to succeed.
Each selected job must pass. A skipped job counts only when the classifier
explicitly deselected it.

Compilation, formatting, both unit profiles, shaders and graphics start
independently after classification. The final gates still wait for every
selected dependency. This trades some runner time on failing builds for
shorter feedback on successful ones.

OpenCode listens for a requested Build run on a same-repository PR. It
resolves the open, non-draft PR by branch and exact head SHA via GitHub,
checks out only trusted `dev`, and reviews the pinned diff. It does not
download Build artifacts. Marking a draft ready requests a new Build.
For a manual retry, dispatch `opencode-pr.yml` on `dev` with `pr_number`
and `head_sha` after confirming the PR is synchronized.

The required review status is posted on the PR's GitHub test merge
commit, never on its reusable head. The listener pins `refs/pull/N/merge`
and checks both parents against the reviewed base and head before publishing.
If two eligible PRs to `dev` share a head commit, the gate blocks both. Give each a distinct
head or close the duplicate, then dispatch a fresh review. If `dev`
advances during review, synchronize and request a new review.

**Rollout prerequisite:** GitHub commit statuses alone cannot enforce a
PR-specific verdict. Before deploying this listener, wire the read-only
`scripts/opencode_review.sh verify` preflight into a trusted merge controller
that checks the live PR number, base, head and test merge immediately before
merging. Restrict merges to that controller. Publish a fresh required context
on test merges, re-review open PRs, require that context alongside the legacy
gate, and confirm a legacy head-only success cannot satisfy it before retiring
the old requirement. Neither enforcement nor migration is active in this branch.

## Selecting work

[The shared classifier](../.github/workflows/ci-changes.yml) reads the
full diff, including both sides of a rename. For pull requests it compares
the head with the merge base. A manual dispatch selects all checks.

| Change | Checks selected by Build and Coverage |
| --- | --- |
| Rust source | Formatting, release build, unit matrix, graphics and coverage |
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
twice weekly and on demand. Jobs restore the matching Nix store before
installing devenv; misses build normally. Only the warm-up job publishes it.

Cargo parallelism respects CPU affinity, cgroup v2 quotas and available
memory (2 GiB reserved plus 2 GiB per worker, minimum one). Build uses
separate 512 MiB sccache directories for release, each unit profile and
graphics. Only successful push jobs on `dev` publish weekly snapshots.
PRs and manual runs restore compatible snapshots without uploading copies.
The cache reuses matching objects, not complete targets. Compare cache hits
in the compiler statistics with the `cargo-release-timings` HTML artifact.
The compile summary lists the slowest units and the actual linker; pinned
Linux x86-64 Rust already uses bundled LLD.

The `build` gate checks formatting and the Linux release binary, including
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
- [Workflow Validation](../.github/workflows/workflow-validation.yml)
  checks workflow syntax, routing, publication and proposal restrictions.
  It independently requires [GitHub cache access](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idcache-mode)
  to be disabled in the three OpenCode callers that process untrusted input.
  The actionlint exception is limited to the unsupported key in those files.
