# Rust migration measurements

## Method

Each comparison pairs a Zig 0.16.0 ReleaseFast executable from `6346dc24`
with the Cargo release executable. The machine is a Ryzen 7 7700 with a
Radeon RX 5700 XT running RADV Mesa 26.1.8 on Linux x86-64. Both programs
use the normal Overworld, seed 12345, the named preset's view distance,
1920×1080 and a 60-second uncapped sample after warmup. The original SDL
window runs on private Weston with presentation disabled. Rust renders to
an offscreen image. Neither program loads the user's settings or saves.

Measurements run sequentially with alternating launch order. The reference
uses four generation and three meshing workers. The Rust world shares a pool
of seven workers across the two kinds of jobs. The [comparator](README.md)
checks matching workload and device information and requires timestamps for
every measured frame. The comparison limits apply to p1 FPS, average GPU
duration and average draw calls. A 5% regression warns and 10% fails.

## Establishing a reference

The initial run with `cd7ee53d` completed the 12 standard comparisons. The
Ultra traversal warned and Extreme failed. The reference process returned
success even after logging thousands of failed mesh reservations in several
presets. Its Extreme traversal alone logged 59,120 failures. Frames with
missing geometry do less work, so these results cannot establish a baseline.

To measure the same requested workload on both sides, set
`ZIGCRAFT_VERTEX_CAPACITY_MB` to the same value in both processes for each
preset. These are ceilings in MiB. The Rust allocator grows on demand.

| Low | Medium | High | Ultra | Extreme |
| --- | --- | --- | --- | --- |
| 96 | 768 | 1152 | 1536 | 1792 |

Repeating Ultra and Extreme with these limits and `1ec4524c` cleared the
reservation errors and passed both comparisons. Default limits remain
unchanged. Allocation totals below include the engine's tracked images and
buffers. They do not measure the entire process or all driver allocations.

## Interpreting the draw counts

At the same requested view distance, the two renderers can submit different
numbers of chunks and vertices. The original CPU camera test kept the 3 × 3
neighborhood around the camera and enclosed other 16 × 256 × 16 columns
in spheres of radius 144. The Rust renderer tests a box enclosing the actual
vertices in each mesh layer. This avoids drawing surfaces outside the view.
The [camera test](../../crates/renderer/tests/frame.rs) checks rejections
independently by projecting all eight box corners for ordinary and mirrored
cameras. The [lighting comparisons](../lighting-phase0-baselines.md) and
the per-submission visibility check complement that test.

## Issues found during measurement

- The first Rust telemetry version counted vertices from every render pass
  and recorded the fence separately from the frame-opening interval.
  Later builds report the main camera's terrain vertices, keep a separate
  total over all passes, and include fence wait in the opening interval.
- The game originally loaded nine chunks around the new location on a
  teleport. A high camera could see past all nine chunks. A check of visible
  geometry on **every** measured Rust submission stopped all three
  teleport workloads on `43ca2ef6`. The new arrival plan loads an additional
  strip ahead of the camera within the requested distance. Loading is timed
  in the actual arrival frame. The next tick continues streaming the disk.
- On the same build, p1 FPS fell by 26.23% in Low rapid-turn and 17.15%
  in High traversal relative to the reference. Both had lower
  average GPU times. Several later runs overlapped unrelated GPU activity.
  Keep frame-time evidence separate from raw GPU duration. A CPU frame can
  wait for an older submission. The [profile trace](../profiling.md)
  records that relationship.

## Frame timing investigation

Two separate 60-second Rust profiles on `46623771` enabled
[`ZIGCRAFT_GPU_DIAGNOSTICS`](../../crates/renderer/README.md#gpu-memory-and-frame-pacing).
Each full group of 120 completed submissions reports the frame with the
longest host fence wait. Compare that wait with two intervals on the GPU
clock. One measures the gap since the preceding submission ended, the other
measures the work from the first to last timestamp in this submission.
These intervals can overlap time the CPU spent waiting.

- **Low rapid-turn** produced 1,272 full groups. In all 156 groups with a
  wait of at least 3 ms, the gap exceeded half the wait. None of those
  submissions uploaded data. The longest wait was 8.49 ms, the gap was
  7.87 ms and GPU work took 0.70 ms. Frame time at p99 was 1.08 ms.
- **High traversal** produced 137 full groups. In four of the six groups
  with a wait of at least 9 ms the gap exceeded half the wait. Five of the
  six had uploads. The longest wait was 13.22 ms with a 10.75 ms gap,
  3.25 ms of GPU work and 1.44 MiB uploaded. Frame time at p99 was 8.22 ms.

Both traces include gaps large enough to affect the slowest frames. The
timestamps alone cannot tell whether a gap came from CPU submission timing,
device scheduling or another process. The paired measurements leave this
extra logging off and alternate execution order. The comparison still
counts every slow frame, including work required at a teleport.

### Worst frame at a cold arrival

The original benchmark applies the camera pose before a regular world
update. The Rust [camera path](../../apps/craftination/src/benchmark.rs)
waits for the first strip of terrain at a missing destination before
submitting a frame. This is specific to a cold arrival. It does not run
on every chunk crossing during play. This choice trades a longer worst
frame for a visible arrival and is included in the measured interval.

For example, in the fourth Low teleport run, p99 was 0.715 ms for Rust and
1.157 ms for Zig. The **slowest** Rust frame took 32.697 ms, including
31.77 ms in the update. The slowest Zig frame took 11.191 ms. The separate
maximum frame budget is 260 ms. Use both p99 and the maximum when
assessing travel through new areas.

## First complete arrival run

The first complete rerun with `46623771` cleared the reservation failures
and submitted visible terrain on every measured Rust frame. All comparisons
passed except Low teleport-eviction. Its p1 FPS fell 13.26%. Frame time at
p99 rose from 0.930 to 1.072 ms while average GPU duration fell from 0.368
to 0.314 ms. Keep this result in the record when evaluating subsequent runs.

On Extreme traversal, the reference's average GPU duration was 20.98 ms.
With the same allocation ceiling, two prior runs measured 20.95 and
20.70 ms. The reference reported 1,871 MiB of tracked GPU allocations at
peak. Rust reported 558 MiB. Device memory was already in use before
launch and the allocation counters have different implementations.
Treat this workload as a test under memory pressure on this machine.

## Recorded comparisons

The [per-run counters](port-results.csv) cover round 3 at `46623771` and
round 4 at `3296b3b9`. Round 4 reverses the order of the two programs
for each workload and writes a Rust trace after timing ends. Each
`before_*` column describes the period immediately before that process
started. The time is the first reading in UTC on 2026-12-29. GPU activity,
VRAM use and temperature are means of 12 readings about 100 ms apart.
Empty counters were unavailable in the original schema. The results
include the failed comparisons.

The full third round passed 13 of 14 comparisons. In the fourth round
seven of eight completed comparisons passed. Low teleport went from
−13.26% to +61.77% p1 FPS. Medium teleport went from +14.33% to −77.52%.
GPU duration and draw calls improved in every completed pair across these
two rounds. Timing varied too much to claim a consistent p1 improvement.

The [slow-frame summary](port-tails.csv) was produced from the fourth
round with [the Rust trace checker](../profiling.md#check-a-trace).
It matched 675,037 consecutive samples within nine runs, including 6,754
frames at or above p99. All had visible geometry and measured GPU times.
On Medium teleport, 14 of the 235 slow frames were dominated by updates.
The other 221 spent at least half the frame waiting on a fence. For all
221 the preceding GPU gap was at least half the wait. The median gap
was 17.55 ms and the median GPU duration was 1.95 ms. Only 12 of those
submissions had uploads.

After Medium teleport exited, device activity averaged 81.7% before Rust
started High stationary. All 101 slow High stationary frames had long
gaps, without uploads. That Rust run is retained for diagnosis only.
The reference counterpart was stopped to limit load on the shared PC.
There are no paired results for High through Extreme in round 4. The first
complete round covers those workloads. No comparison threshold was changed.
