---
name: headless-crash-test
description: Validate Craftination startup, world loading, crashes, hangs and logs using bounded offscreen tests.
---

## Startup checks

Use the graphics devenv shell and an outer timeout for every game or graphics process. Use offscreen rendering unless the user asks for a visible window. Keep data, logs and crash reports isolated. Offscreen mode requires a Vulkan device and no compositor.

```sh
timeout 600s devenv shell --profile graphics -- cargo xtask graphics smoke
devenv shell --profile graphics -- cargo build --locked
data="$(mktemp -d)"
timeout 90s devenv shell --profile graphics -- target/debug/craftination --skip-present --defaults --auto-world normal --startup-diagnostic-seconds 30 --data-dir "$data" --validation
```

For a fixed frame count use `--frames 120`. For a generator isolation test use `--chunk-debug-mode` and optionally `--chunk-debug-enable water,caves,decorations`. Use `--safe-mode` for conservative rendering settings. Inspect the exit status, completed frame count, `$data/logs/craftination.log` and any reports in `$data/craftination-minidumps`. Check explicit environment overrides for those paths.

## Failures

A timeout is a possible hang. Save the last logs, generator, seed, driver and CLI. Reproduce the smallest affected case. Run `cargo test --locked -p zc-platform diagnostics` in devenv for the crash reporter itself. For presentation, use the private compositor in `cargo xtask graphics presentation` with a hard timeout. State which path was exercised and any unavailable device features.
