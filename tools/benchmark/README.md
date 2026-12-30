# Craftination benchmark measurements

The game executable owns the render loop. This crate supplies the camera
paths, ordered frame sampling, resource limits and schema-4 interchange. The
comparison commands and tests only use CPU-side data and need no display.

## Running a workload

Use the benchmark subcommand on a supported display or headless compositor.
Bound the run with an external timeout that leaves room for startup and
warmup. The following example takes a short local measurement from an
already built executable.

```sh
timeout 120s target/release/craftination benchmark --preset low --scenario traversal \
  --duration 5 --world normal --output target/benchmarks/low/traversal.json
```

The world seed defaults to 12345 and the resolution defaults to 1920 × 1080.
The camera loops through one of four deterministic paths.

| Scenario | Period | Camera movement |
| --- | --- | --- |
| stationary | 60 s | Fixed at (8, 100, 8) |
| traversal | 60 s | Six smooth segments |
| rapid-turn | 4 s | Four turns in place |
| teleport-eviction | 20 s | Five positions, jumping every four seconds |

After a full second of uninterrupted frames with visible geometry and
empty generation, meshing and upload queues, the next frame starts the
sample window. A skipped frame resets warmup or invalidates active sampling.
Warmup expires after 90 seconds. Only measured intervals advance the camera.

FPS averages divide frame count by elapsed wall time. Percentiles interpolate
adjacent sorted samples. FPS p1 measures the slow tail. CPU phases report
wall-clock milliseconds, with fence time included in frame setup. GPU
completions are matched by absolute submission ID. The host drains outstanding
timestamp queries after sampling. Individual passes may overlap, so the
enclosing submission supplies total GPU time. The historical shadow average
is per cascade. The pass breakdown sums the four cascades. Queue peaks and
GPU memory usage cover the measured window only.

Use `--evidence` to require a driver, adapter, runner, compiler and matching
GPU timestamps for every sample. Set `ZIGCRAFT_BENCHMARK_RUNNER` to identify
the machine. The host detects adapter and driver labels when the environment
leaves them unspecified. For reproducible labels, use
`ZIGCRAFT_BENCHMARK_GPU_ADAPTER` and `ZIGCRAFT_BENCHMARK_GPU_DRIVER`.
The compiler label comes from the build's rustc. Environment flags
`ZIGCRAFT_BENCHMARK_EVIDENCE` and
`ZIGCRAFT_BENCHMARK_REPORT_ONLY_TIMING` also remain available.

The optional `--report-only-timing` flag leaves the CPU timing measurements
in the result and disables their absolute limits. Draw, vertex and memory
limits remain active. A breach exits unsuccessfully and writes a diagnostic
with the suffix `.slo-failure.json`. Those files are excluded from baselines.

## Comparing results

```sh
cargo run -p zc-benchmark --bin benchmark-compare -- validate-result \
  target/benchmarks/low/traversal.json --require-complete-gpu
cargo run -p zc-benchmark --bin benchmark-compare -- assemble \
  --output target/baseline.json --require-complete-gpu target/benchmarks/*/*.json
cargo run -p zc-benchmark --bin benchmark-compare -- validate target/baseline.json
cargo run -p zc-benchmark --bin benchmark-compare -- compare \
  target/baseline.json target/new.json --preset low --scenario traversal
cargo run -p zc-benchmark --bin benchmark-compare -- compare \
  target/zig.json target/rust.json --cross-language
```

Assembly requires all twelve low, medium and high combinations, with one
result per scenario. Existing output is protected unless `--overwrite` is
set. Single-result comparison accepts any of the five presets, including
ultra and extreme. The `compatibility` command performs the same checks as
`compare` without computing deltas.

Ordinary comparisons require the same compiler version and build profile.
The explicit `--cross-language` mode accepts one Zig and one Rust artifact
with equivalent settings. Zig ReleaseFast corresponds to Rust release at
opt-level 3, and Zig Debug corresponds to Rust debug at opt-level 0.
This mode also requires matched timestamps for all frames and the ordinary
world scene. Both modes check the preset, scenario, world, seed, render
distance, duration, headless mode, resolution, GPU, driver and runner.

The default warning and failure thresholds are 5% and 10%. The guarded
metrics are p1 FPS, average GPU time and average draw calls. A decrease in
p1 FPS is a regression. For the two averages, increases are regressions.
Use `--warn` and `--fail` to change the percentages. Comparisons of older
schema-4 artifacts skip FPS if either clock method is incompatible, and
skip GPU time if either run lacks complete submission timestamps. Use
`--require-complete-gpu` to reject these incomplete GPU results.

The [Zig fixture](tests/fixtures/zig-low.json) is a five-second measurement
captured locally with Zig 0.16.0 at commit `6346dc24`. The machine labels
were unknown, so it exercises file compatibility only. Compare performance
using fresh runs with matching hardware labels and stable repeated timings.
