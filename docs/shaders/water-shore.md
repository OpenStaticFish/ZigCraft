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

With [reflections](water-reflection.md) and [surface motion](water-surface.md)
integrated, Default is on the left and Low on the right. Rows show the
bank, beach, ocean, descent tick 14, underwater trees and submerged sunset.
The last row uses `below.png` from the reflection replay with seed 12345.

![Combined water views on Default and Low](water-shore-combined.webp)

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

Opaque geometry and water use the same render extent, jitter and Vulkan
Y inversion. At 1× and with MSAA, read the corresponding scene depth
sample after opaque geometry and entities, independent of reflection UVs.
Reconstruct forward distance from reverse Z and convert the interval to
distance along the ray. A clear sample means open water.
The reference path, disabled prepass and invalid hits use a moderate tint
without foam. Only a short hit on the water side of a bank gets broken foam.

Underwater, the path ends at the exit surface. On entry, the surface
fades out as it moves from twice the near distance to the clipping plane.
The bed takes over absorption with the same weight, so the opaque pass
already supplies the full submerged color when the surface clips.

Four water columns around the nearest grid corner cover top and side
entries at the normal 0.03-block near plane. Reflections and the hand use
dry uniforms. The mesh and camera mask both treat an unbroken stack of
aquatic plants below water as filled. The plants keep their cutouts, and
the filled volume has the same boundary as ordinary water. Breaking a
stack updates the affected sections below it on both sides of a chunk seam.
Dry flowers and torches retain their cutouts and leave the water face
intact, so rays through gaps in the decoration still exit the water.
Water and foliage use separate greedy masks. At a shared plane each
chunk emits its own face, regardless of which side contains the leaves.
Only the shared water face gets a small reverse-Z bias in the color
pass. Opaque leaf texels win the depth test, while holes still expose
the water. Exit depth and optical distances use the original plane.
Lava shares the fluid draw but has a material flag above the RGB light
bytes. It keeps its previous shading on both sides and writes no water exit.

Whenever fluid geometry is visible, `WaterExit` draws outward water
crossings before the sky and terrain. From above a raised
pool, a ray can enter the top and leave through the side before reaching a
wall. Absorption stops at the nearer of the wall and the exit. Only a wall
reached before the exit can produce foam. The exit face takes over shading
as the entry clips, so it does not count the same span twice. Waves use the
vertical component of the span; transmission uses its full length.

The nearest exit also ends the submerged path beyond the four local columns.
A wall behind an exit stays dry as the camera moves along a narrow channel.
A wall inside a stepped pool stays submerged when the ray passes under the
step. This tracks the first connected span, not multiple disjoint pools.
Exit depth works with clouds and the opaque prepass disabled.

At 1× the shaders read the exit depth directly. With MSAA the pass borrows
the scene depth attachment before its first clear for the main scene. A
fullscreen pass copies the reverse-Z depth of each sample to a separate
32-bit channel before the scene clears depth. Four samples fit in one
texel. At 8×, two consecutive rows hold each scene row. A missing hit
stays zero. A near exit on one side of a pixel cannot override a farther
exit behind a wall on the other side.

Terrain and entering water compare each covered exit against the receiver
at that sample. Reciprocal clip W and camera-relative position divided by
clip W vary linearly across a triangle. Their screen derivatives give both
the receiver depth and the ray through the near plane at Vulkan's standard
2×, 4×, 8× and 16× locations. A clipped side can cross a pixel even when
no water geometry remains in view. The scene sample grid stays available
independently of the exit image. Device-specific layouts and counts above
16× use a pixel-center ray and receiver depth.

With the prepass enabled, the renderer switches scene depth to read-only
after opaque geometry and entities. Water samples that attachment while
depth testing against it. This reuses the cloud pass break if present and
requires no extra image. A thin bank covering just the pixel center cannot
cause foam on samples looking past it. The read-only segment uses
`VK_ATTACHMENT_STORE_OP_NONE` to prevent a store racing the shader reads.
The hand returns depth to writable and clears it without loading. Lava
still uses the single-sample prepass.

Vulkan 1.3 provides the store operation directly. Older devices can enable
`VK_EXT_load_store_op_none`. Without either, or on failure to allocate
sampled scene depth, only 1× scenes without entities can safely use
prepass contacts. Other scenes use moderate absorption without foam.

Near water, terrain draws mixed pixels with complementary sample masks.
Only samples with the same entry and horizon weights share a result.
When the entire near-plane pixel lies inside all four columns' common
vertical range and within their footprint, every sample starts wet.
Before the stream fade, this case needs at most two groups: wet and dry.
During the fade, two dry samples can still see different amounts of the
submerged horizon. Grouping is independent of opaque draw order. A bank
can hide two samples of a four-sample wall. Neither hidden exit changes
the other two samples. Only the final scene resolve combines their color
with the bank.

The sky and entering surfaces use masked instances so hidden exits cannot
affect the visible samples' tint or foam. Fully immersed sky samples
with matching horizon weights can share one result. With opaque depth,
entering surfaces always evaluate each sample separately. The underside
also splits when the near plane can straddle the waterline. This
works without sample-rate shading. One 32-bit output mask
covers every game setting. The backend-only 64× mode retains scene MSAA
but falls back to local water shading.

When only water requests sampled scene depth, an unsupported or failed
allocation falls back to attachment-only depth at the same MSAA count.
With MSAA the renderer remembers that exits are unavailable for that
generation, even if the first frame had no water. The separate 1× exit
image remains usable. Disabling clouds retires their
accumulators even when the water pass still needs sampled depth.

The backend allocates the exit image on first use. On allocation failure due to
memory pressure it reclaims a retired generation if available and retries.
If the image still cannot be allocated or the device cannot sample the
chosen depth format at that sample count, the backend skips the pass, binds
a dummy texture and disables exit sampling until the scene targets change.
Local near-plane shading still works, but a visible exit can no longer
shorten the path to a distant wall. At 1× scene depth can still supply
bank contacts. MSAA uses moderate absorption without foam on fallback.

At the streaming limit, submerged rays can miss both the bed and the
underside. The fading bed and the background use the same deep-water
tint there. Upward rays that exit before the fade retain the sky behind
the visible surface. The Low sunset `below.png` in the
[reflection replay](../../tests/replays/water-reflection.json) shows
the boundary before (`3f11e645`, left) and after the fix (right).

![Underwater sunset at the streaming limit, before and after](water-horizon.webp)

The two bounds add 32 bytes to the scene uniform. Mesh workers build the
water mask from the same immutable block snapshot as the mesh. Lighting
and neighbor changes reuse it while the local content revision matches.
The resident memory budget counts one bit per voxel (8 KiB) in wet chunks;
dry chunks need no mask allocation. The scene shares the mask and replaces
it only after the whole upload group succeeds. While edits await upload,
the scene can retain an earlier mask without retaining old block or light
arrays.

## Cost

Radeon RX 5700 XT (RADV NAVI10), Vulkan 1.3, offscreen release, one
serialized run per configuration. Median GPU timestamps, milliseconds,
`e867e312` → `2d82a03e`. The last column is the highest reported
application-local allocation, unchanged in each pair.

| Settings | Whole frame | Water pass | Local MiB |
| --- | ---: | ---: | ---: |
| Default, distance 15, 4× MSAA | 9.941 → 10.094 | 0.776 → 0.789 | 368.04 |
| Low, distance 6, 1× | 3.290 → 3.348 | 0.654 → 0.659 | 117.42 |

The second comparison includes reflections and surface motion on both
sides. At `f5db3d79` only the immersed route ran `WaterExit`. The revised
shader also caps entry rays at exposed sides above water. Low skips the
planar reflection pass. Times are in milliseconds.

| View | Whole frame | Water | WaterExit | Peak local MiB |
| --- | ---: | ---: | ---: | ---: |
| Above, Default | 9.470 → 10.808 | 0.338 → 1.424 | off → 0.055 | 368.04 → 400.07 |
| Above, Low | 2.823 → 2.917 | 0.277 → 0.314 | off → 0.007 | 110.40 → 119.03 |
| Immersed, Default | 13.849 → 16.354 | 0.184 → 0.642 | 0.017 → 0.129 | 541.59 → 565.00 |
| Immersed, Low | 2.027 → 1.958 | 0.192 → 0.248 | 0.008 → 0.008 | 119.03 |

On the same immersed route the original `e867e312` release and assets
measured 12.943 ms / 532.96 MiB on Default and 2.591 ms / 117.42 MiB
on Low. The combined changes increased Default frame time by 26.4%
and reduced Low frame time by 24.4%.

The Default frame includes the cost of masked water instances. When
immersed with fog it also includes four terrain draws and masked sky
instances, charged to the opaque and sky passes. Low needs neither at 1×.

The exit target stays with the scene targets. At 1080p the Default
per-sample depth copy adds 32.03 MiB on first use, including 23.41 MiB
over the old single-sample depth image. Low retains the 8.63 MiB depth
image. The immersed baseline already included single-sample depth.
The benchmark groups exit and surface times under `water`; the replay
reports them separately. For the immersed route, override the timing
step's feet with `[26, 61.2, -26]` and angles with `[-174, 22]`.

For timing, keep just the first step, remove `capture`, set pitch to −48°
and append 304 copies of `{"live": true}`. Run as above at 1920×1080
without validation, setting `ZIGCRAFT_LOG_LEVEL=debug` and
`ZIGCRAFT_GPU_DIAGNOSTICS=1`. Use GPU frame IDs 61–300 from `replay GPU
timings` (240/240 water samples in each run) and `Vulkan retirement` for
memory. The measured differences include run-to-run noise.
