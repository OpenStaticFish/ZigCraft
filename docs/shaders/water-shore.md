# Water depth and shore contacts

Left: `e867e312`. Right: `2d82a03e`, depth and shoreline changes alone.
These captures isolate the change before the [reflection work](water-reflection.md).
From the top:
river bend, bank, sand shelf, deep ocean, grazing view and looking up
through the surface. The sand shelf is one block deep; the ocean bed at
the last camera location is twelve blocks below the surface.

![Paired default captures of the river, bank, beach, ocean and waterline](water-shore.webp)

The same live descent and ascent, slowed from 60 to 24 frames per second.
Watch the bed as the surface passes through the near plane, and the trees
seen through the underside.

![Paired fly-through of the river surface](water-crossing.webp)

## Reproduce

Use the graphics devenv shell. Run from the repository root with a fresh
data directory for each capture. Use the same [recording](../../tests/replays/water-shore.json)
on both revisions. For Low, add `--auto-preset low` and change the output
directory. The recording starts at noon with coverage 0.12, wind (0, −2)
and explicit feet and angles. The two live segments retain history.

```sh
cargo build --locked --release
timeout 180s "${CARGO_TARGET_DIR:-target}/release/craftination" \
  --skip-present --defaults --validation --no-hud --no-audio --assets "$PWD/assets" \
  --data-dir "$(mktemp -d)" --auto-world normal --seed 42 --workers 4 \
  --width 1280 --height 720 --replay tests/replays/water-shore.json \
  --replay-output screenshots/shore/default
```

## How depth is used

The opaque prepass and water use the same render extent, jitter and Vulkan
Y inversion. Fetch the single-sample depth at the fragment pixel, independent
of reflection UVs. Reconstruct forward distance from reverse Z and convert
the interval to distance along the ray. A clear pixel means open water.
The reference path, disabled prepass and invalid hits use a moderate tint
without foam. Only a short hit on the water side of a bank gets broken foam.

Underwater, the path ends at the exit surface. On entry, the surface
fades out as it moves from twice the near distance to the clipping plane.
The bed takes over absorption with the same weight, so the opaque pass
already supplies the full submerged color when the surface clips.

Four water columns around the nearest grid corner cover top and side
entries at the normal 0.03-block near plane. The intervals include aquatic
plants under water. Reflections and the hand use dry uniforms.

When the camera is near water and water geometry is visible, `WaterExit`
draws outward crossings into a single-sample depth target before the sky
and terrain. The nearest exit ends the submerged path, even if it lies
outside those four columns. A wall behind an exit stays dry as the camera
moves along a narrow channel. A wall inside a stepped pool stays submerged
when the ray passes under the step. This tracks the first connected span,
not multiple disjoint pools. It works with clouds and the opaque prepass
disabled.

At the streaming limit, submerged rays can miss both the bed and the
underside. The fading bed and the background use the same deep-water
tint there. Upward rays that exit before the fade retain the sky behind
the visible surface. The Low sunset `below.png` in the
[reflection replay](../../tests/replays/water-reflection.json) shows
the boundary before (`3f11e645`, left) and after the fix (right).

![Underwater sunset at the streaming limit, before and after](water-horizon.webp)

The two bounds add 32 bytes to the scene uniform. Each mesh group publishes
its water masks only after all uploads succeed. Dry chunks require no mask
allocation. Wet chunks use one bit per voxel (8 KiB), including while edits
or light changes await a replacement. The scene does not retain old block
and light arrays.

## Cost

Radeon RX 5700 XT (RADV NAVI10), Vulkan 1.3, offscreen release, one
serialized run per configuration. Median GPU timestamps, milliseconds,
`e867e312` → `2d82a03e`. The last column is the highest reported
application-local allocation, unchanged in each pair.

| Settings | Whole frame | Water pass | Local MiB |
| --- | ---: | ---: | ---: |
| Default, distance 15, 4× MSAA | 9.941 → 10.094 | 0.776 → 0.789 | 368.04 |
| Low, distance 6, 1× | 3.290 → 3.348 | 0.654 → 0.659 | 117.42 |

With the reflection changes (`f817de4f`) and exit depth,
the same run measured 9.952 ms Default and 3.222 ms Low, including
0.813 and 0.673 ms for water. Peak local allocation was 368.04 and
110.40 MiB respectively. Low now skips the planar pass.

The above-water route never schedules `WaterExit`. To measure immersion,
use the same run with feet `[26, 61.2, -26]` and angles `[-174, 22]`.
Compared with `68f1d633` (local columns only), the single-sample depth
target added 8.63 MiB on both presets. It is allocated on first use and
retained with the scene targets. The frame times include the extra depth
lookup in sky and terrain. The benchmark groups exit and surface times
under `water`; the replay reports them separately.

| Underwater | Whole frame (ms) | Exit pass (ms) | Peak local MiB |
| --- | ---: | ---: | ---: |
| Default | 13.897 → 14.193 | 0.017 | 532.96 → 541.59 |
| Low | 2.248 → 2.328 | 0.009 | 110.40 → 119.03 |

For timing, keep just the first step, remove `capture`, set pitch to −48°
and append 304 copies of `{"live": true}`. Run as above at 1920×1080
without validation, setting `ZIGCRAFT_LOG_LEVEL=debug` and
`ZIGCRAFT_GPU_DIAGNOSTICS=1`. Use GPU frame IDs 61–300 from `replay GPU
timings` (240/240 water samples in each run) and `Vulkan retirement` for
memory. The measured differences include run-to-run noise.
