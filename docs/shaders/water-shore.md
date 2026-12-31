# Water depth and shore contacts

Left: `e867e312`. Right: depth and shoreline changes alone. From the top:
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

Underwater, the path ends at the exit surface. When the near plane and
opaque hit are both submerged there is no surface fragment between them.
The opaque pass uses the same absorption curve for that segment. The
waterline comes from the resident column at the eye, including aquatic
plants; this is a local approximation, not tracing through multiple pools.

## Cost

Radeon RX 5700 XT (RADV NAVI10), Vulkan 1.3, offscreen release, one
serialized run per configuration. Median GPU timestamps, milliseconds,
before → after. The last column is the highest reported application-local
allocation, unchanged in each pair.

| Settings | Whole frame | Water pass | Local MiB |
| --- | ---: | ---: | ---: |
| Default, distance 15, 4× MSAA | 9.941 → 9.989 | 0.776 → 0.785 | 368.04 |
| Low, distance 6, 1× | 3.290 → 3.319 | 0.654 → 0.659 | 117.42 |

For timing, keep just the first step, remove `capture`, set pitch to −48°
and append 304 copies of `{"live": true}`. Run as above at 1920×1080
without validation, setting `ZIGCRAFT_LOG_LEVEL=debug` and
`ZIGCRAFT_GPU_DIAGNOSTICS=1`. Use GPU frame IDs 61–300 from `replay GPU
timings` (240/240 water samples in each run) and `Vulkan retirement` for
memory. The measured differences include run-to-run noise. No additional
depth attachment or render pass is required.
