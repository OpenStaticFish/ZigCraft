# Local benchmarks

Run these commands from the repository root in `devenv shell`. Leave other GPU
work and large builds idle. The harness builds the release game once, starts
each workload in a separate process with temporary game data, enforces an
external timeout and validates the JSON it reads back. A Vulkan adapter with
timestamp support is required. Offscreen rendering works without a display.

The [manual CI matrix](../ci-test-guardrails.md#assets-measurements-and-automation)
uses Lavapipe. Keep those measurements separate from local hardware results.

## Record results

```sh
cargo xtask benchmark --preset low --scenario traversal --duration 60 \
  --output benchmark-results/low-traversal.json --evidence
cargo xtask matrix --duration 60 --output-dir benchmark-results/run-a --keep-going
```

The default matrix covers low, medium and high with stationary, traversal,
rapid-turn and teleport-eviction paths. Select a subset or the two larger
presets with `--presets ultra,extreme --scenarios traversal`. The default
world is `normal`, seed 12345, 1920×1080. The preset supplies render distance.
A short run exercises the harness. Use at least a minute and repeat runs in
alternating order for performance decisions.

The matrix writes `<output-dir>/<preset>/<scenario>.json`. Use a new directory
or ask explicitly for `--overwrite`. The default timeout adds 150 seconds to
the sample duration for startup, warmup and drain. `--timeout` sets the
per-workload deadline. With `--keep-going`, any failure still fails the
command after the last workload.

## Build and compare a baseline

```sh
cargo xtask baseline validate-result benchmark-results/low-traversal.json --require-complete-gpu
cargo xtask baseline assemble --require-complete-gpu \
  --output benchmark-results/run-a.json benchmark-results/run-a/*/*.json
cargo xtask baseline validate benchmark-results/run-a.json
cargo xtask compare benchmark-results/run-a.json benchmark-results/low-traversal.json \
  --require-complete-gpu
```

The first argument to `compare` can also be a single result. Use
`cargo xtask baseline compatibility BEFORE AFTER` to check a pair without
reporting changes. Use `--cross-language` only with a historical Zig
ReleaseFast result and a matching Rust release workload. Keep the same GPU,
driver, machine identifier, scene policy, world, resolution, preset, seed,
distance, scenario and duration. Set `ZIGCRAFT_BENCHMARK_RUNNER` to a stable
machine name when recording results for more than one computer. The
standalone `benchmark-compare` binary in `zc-benchmark` exposes the same
subcommands as `cargo xtask baseline`.

New Rust results include `build.runtime` with the effective preferences,
generation options, worker count, validation mode and mesh budget. Direct
Rust comparisons require matching runtime settings. Older Zig artifacts lack
these fields. For historical comparisons retain both launch logs, verify
that both runs loaded the requested scene and check for allocation failures
even if a process reported success. Set `ZIGCRAFT_VERTEX_CAPACITY_MB` to
override the default 96 MiB limit for low and medium or 512 MiB for other
presets when investigating allocator pressure. Always use the same limit
on both sides of a comparison.

A 5% regression warns and a 10% regression fails for p1 FPS, average total
GPU time or average draw calls. Average FPS and p99 frame time give context.
FPS comparisons require uncapped wall-clock measurements. GPU comparisons
require measured submission timestamps for **every** sampled frame on both
sides. Warmup submissions are excluded. The final slots are drained after
wall-clock sampling stops. The comparator reports any skipped metric.

## Interpret schema 4

- `build.sampled_scene` records the scene policy. Sampling keeps drawing the
  world as chunks stream. A loading screen would change the work being timed.
- `cpu_phase_ms_avg.begin_frame` includes the fence wait. `gpu_ms.total`
  measures the enclosing GPU interval. Pass intervals can overlap.
- `vertices_avg` counts terrain work. `submitted_vertices_avg` includes other
  passes, such as the cascaded shadow maps. Draws, visible chunks and tracked
  GPU allocations help explain changes.
- A failed preset budget produces a nonzero exit and a diagnostic
  `*.json.slo-failure.json`. Keep this evidence separate from successful
  results. `--report-only-timing` records the timing policy in the build
  metadata and leaves resource limits active.
- The [phase-zero capture](lighting-phase0-high.json) is a historical data
  point from the lighting rewrite. Create a fresh matched matrix for new
  measurements.

See [profiling](../profiling.md) to inspect the individual frames. The
[Rust migration measurements](port-results.md) document the archived
comparison, allocation limits and regressions found during the port.
