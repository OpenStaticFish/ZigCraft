# Automated Rust test proposal

Work on `$MODULE`. Read the production code in the following paths.

$SCAN_PATHS

Read the owning crate's `Cargo.toml`, public exports, existing unit tests and
neighboring integration tests before choosing cases. Use only native read,
search and edit tools. The workflow runs commands and handles validation,
commit, sign-off and PR creation. Leave edits uncommitted on this checkout.
Do not invoke a shell, comment on GitHub, or change branches.

## Proposal shape

- Add exactly one new file directly under `$TEST_ROOT/` with a descriptive
  name such as `regression_negative_coordinates.rs`. Use a `regression_`
  prefix followed by lowercase ASCII letters, digits or underscores.
- Cargo discovers this integration target automatically. Leave existing files,
  production code, manifests, build scripts, module exports and fixtures alone.
- Write 3–8 deterministic top-level functions with unique lowercase snake_case
  names. Put `#[test]` alone on the line immediately before each `fn`.
  Keep the complete function signature and opening brace on one line.
  Use Rust 2024 rustfmt style. Omit ignored, conditional and panic-only tests.
- If fewer than three worthwhile cases are possible through stable public
  interfaces, leave no edits and describe the gap.

## Choosing tests

Exercise production behavior that could regress. Prefer a normal case, a
boundary and an error. Verify actual returned state, a typed error, a saved
representation or recorded renderer commands. Include negative coordinates,
repeated input, stale worker results or recovery only when relevant.

Keep tests independent of the network, device access, SDL windows, GPUs,
physical audio, scheduling order, real time and persistent user state. Use
fixed seeds and temporary files. Use the renderer's recording backend for
CPU checks. Never create fake Vulkan handles, depend on unsafe code, expose
private helpers, reproduce the implementation in a test, or test constants
against themselves.

The isolated validator checks formatting, runs this Cargo test target and
then executes the workspace suite in a separate container. Report the file
and behavior protected by each case and any meaningful untested gaps.
The validator supplies the execution results.
