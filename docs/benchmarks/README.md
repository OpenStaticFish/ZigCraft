# Benchmarking

The benchmark harness records ordinary renderer performance in schema-v4 JSON.
It runs headless with a deterministic world seed and a bounded camera scenario.

Run a single diagnostic benchmark:

```bash
devenv shell zig build benchmark -Doptimize=ReleaseFast \
  -Dbenchmark-preset=low -Dbenchmark-scenario=traversal \
  -Dbenchmark-duration=60 -Dbenchmark-output=zig-out/benchmark-low.json
```

For a bounded matrix, use the wrapper. It applies an external timeout and
validates every emitted artifact:

```bash
scripts/run_benchmark.sh --duration 5 --presets low,medium,high \
  --scenarios stationary,traversal,rapid-turn,teleport-eviction \
  --benchmark-world overworld --output-dir benchmark-results
```

Results are written as `<output-dir>/<preset>/<scenario>.json`. The supported
scenarios are `stationary`, `traversal`, `rapid-turn`, and
`teleport-eviction`.

To assemble a matching benchmark baseline from a complete low/medium/high
matrix:

```bash
python3 scripts/benchmark_baseline.py assemble --overwrite \
  --output docs/benchmarks/baseline.json benchmark-results/*/*.json
```

`scripts/compare_benchmarks.sh` compares a result with the selected baseline
preset and scenario. It warns at a 5% regression and fails at 10% for p1 FPS,
average total GPU time, and average draw calls.
The relative FPS check requires `frame_time_method: "uncapped-wall-clock"` in
both results. The GPU check independently requires `gpu_ms.total_method:
"measured-submission-timestamps"` and a timestamp for every measured frame in
both results. Readbacks are matched by submission ID; the final slots are read
after wall-clock sampling stops. Older `frame-timestamps` results included
warmup submissions and omitted the tail of the measured window. Draw
calls remain comparable with older unlabeled results. The hosted workflow
uploads the `benchmark-baseline` artifact only after the full matrix and Vulkan
validation pass and every scenario has matched GPU timestamps for all measured
frames (`assemble --require-complete-gpu`). Raw scenario results and logs are
uploaded even when timestamp coverage is incomplete.

`build.sampled_scene: "world"` identifies runs that keep drawing the scene
while chunks stream during measurement. Earlier runs could substitute the
loading screen, particularly during traversal and teleport. Comparisons require
the same scene policy before applying the individual metric checks.

On both hosted Lavapipe runners, p1 FPS and worst frame time are measurements,
not pass/fail criteria. The manual workflow sets
`ZIGCRAFT_BENCHMARK_REPORT_ONLY_TIMING=1` and publishes trends without failing
on Bencher alerts. Local runs still enforce the preset timing limits by default.
The JSON records the policy in `build.timing_limits_enforced`.
Draw calls, vertices, and GPU resource memory remain hard limits on every runner.
An SLO breach exits nonzero and writes `<scenario>.json.slo-failure.json` for
diagnosis. This artifact cannot be used as a successful result or baseline.
The hosted matrix uses `--keep-going` to collect all scenarios and fails the
job if any scenario fails.
The manual workflow defaults to the original 2-vCPU runner. The optional
16-vCPU runner runs the same workload, records its own runner class and
publishes to a separate Bencher testbed. The corrected series use
`<runner-label>-lavapipe-world-v2`: world rendering throughout sampling,
uncapped wall-clock FPS, and matched-submission GPU time. Benchmark names
include the sample duration (for example, `low/traversal/5s`). The previous
`github-actions-lavapipe` and `blacksmith-16vcpu-lavapipe` series are historical.
`cpu_phase_ms_avg` breaks down host wall time (the fence wait is included in
`begin_frame`). `gpu_ms.total` measures the enclosing GPU frame. Individual
pass intervals can overlap or include earlier queued work, so they should not
be added together or interpreted as exclusive shader costs.
