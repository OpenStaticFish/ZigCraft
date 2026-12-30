---
name: headless-benchmark
description: Measure and compare Craftination release workloads offscreen. Covers FPS, GPU timing, world queues, resource limits and schema-4 results.
---

## Local measurements

Use the dedicated Cargo benchmark command in the graphics shell. It runs an uncapped offscreen Vulkan workload with isolated game data. Keep an outer shell timeout for every launch. Allow compilation, a 90-second warmup limit, the requested sample duration and shutdown. Never run competing builds, benchmarks or other GPU tests during measurement.

```sh
timeout 600s devenv shell --profile graphics -- cargo xtask benchmark --preset low --scenario traversal --duration 5 --output benchmark-results/smoke.json --evidence
timeout 4200s devenv shell --profile graphics -- cargo xtask matrix --duration 60 --output-dir benchmark-results/run-1 --keep-going
devenv shell --profile unit -- cargo xtask baseline validate-result benchmark-results/smoke.json --require-complete-gpu
devenv shell --profile unit -- cargo xtask compare benchmark-results/run-1/low/traversal.json benchmark-results/run-2/low/traversal.json --require-complete-gpu
```

The default matrix uses low, medium and high at 1920 × 1080, seed 12345, across stationary, traversal, rapid-turn and teleport-eviction. Use `--presets ultra,extreme --scenarios traversal` to extend coverage. The matrix protects existing files. Keep repetitions in separate directories.

## Check evidence

Read the JSON. Confirm a world scene, settled warmup, full sample duration, complete GPU submissions and matching machine, compiler, resolution, distance, seed, world, preset and scenario. Report p1 and average FPS, p99 milliseconds, GPU timings, draw calls, visible terrain vertices, queues and peak allocation. Keep timing limits active for acceptance. Treat a timeout, missing samples or a `.slo-failure.json` as a failed run.

Use `cargo xtask profile` with the same arguments for traces. See `docs/benchmarks/README.md` for repetition and compatibility rules.
