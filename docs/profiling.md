# Profiling a frame

From the development shell, run an optimized workload on a quiet machine.
Choose a new output directory for each run.

```sh
cargo xtask profile --preset medium --scenario traversal --duration 60 \
  --output benchmark-results/profile/fixed-world-profile.json --evidence
```

The game streams and renders the world during measurement. Once the final
submissions retire, the benchmark runner writes four files.

| File | Contents |
| --- | --- |
| `fixed-world-profile.json` | Schema 4 benchmark metrics, workload, configuration and completion evidence |
| `trace.csv` | One row per sampled CPU frame, with the submission ID, host phases, workload, queues, memory and matched GPU duration |
| `perfetto-trace.json` | Trace-event JSON for Perfetto. Inspect a CPU frame's arguments for its GPU measurements |
| `tracy-frame.json` | Craftination's JSON interchange format `zigcraft-tracy-frame-v1`. A reader for this format is required |

Trace event timestamps and durations are in microseconds relative to the
sampled window. CPU and GPU clocks have independent origins. GPU durations
are attached to submissions, so no clock alignment is assumed. Fence wait is
included in `begin_ms`. Pass timings may overlap and should be inspected
individually. Look for increases in generation, meshing or upload queues near
expensive frames before attributing a stall to rendering.

The generation, mesh and upload queues count chunks. `light_queue` counts
individual cells. `uploaded_bytes` measures the data transferred for a
submission. `gpu_ms` belongs to that row's submission. `gpu_gap_ms`
measures the interval from the preceding submission's last GPU timestamp
to this submission's first. It is zero for overlapping timestamps and blank
for missing pairs. A gap can reflect CPU submission timing or scheduling
on the device. It is separate from the GPU duration and can overlap a
host wait. The JSON traces expose this value as `args.gpu.gap_ms`.

For a long fence wait, find the earlier row whose `submission` equals
`retired_submission` and inspect both GPU columns. The first few completions
can precede the sampling window.

## Check a trace

Use the offline tool on the result and its timeline from the same run.

```sh
cargo xtask trace benchmark-results/profile/fixed-world-profile.json \
  benchmark-results/profile/trace.csv
```

The command expects the Rust renderer's consecutive submissions, visible
terrain and a measured GPU duration for every row. It checks frame count,
elapsed time, p99 and maximum frame time, mean GPU time, draws, vertices and
visible chunks against the report. A mismatched or incomplete pair fails.

The resulting JSON counts CPU frames at or above p99. A phase dominates
when it occupies at least half of that CPU frame. Updates and recording
use the current row. `matched_pairs` counts frames whose retired submission
is also in the trace. Of those, `fence_dominated` counts the ones dominated
by fence waits. The remaining counters and medians refer to the **retired**
submissions in that subset.

- `with_upload` counts nonzero uploads.
- `gap_over_half_wait` and `work_over_half_wait` count GPU gaps and GPU
  durations respectively that reach at least half the wait. They can overlap.
- `missing_wait_gaps` counts absent gaps. These do not contribute to the
  median. A median of `null` means there were no matching measurements.

## Inspect memory and pacing

For additional memory and pacing details, run a separate diagnostic with
`ZIGCRAFT_GPU_DIAGNOSTICS=1`.
The Vulkan log pairs the longest wait in each
120-submission window with the correct retired GPU interval and reports
upload, allocator and heap usage. Keep this extra logging off for final
comparisons.

Use `--trace path.csv` to capture just the per-frame data with a normal
`cargo xtask benchmark` run, or `--profile-dir path` to move the JSON traces.
See the [measurement and comparison rules](benchmarks/README.md).
