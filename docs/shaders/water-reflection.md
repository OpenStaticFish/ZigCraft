# Water reflections

The sea includes voxel Y=64, so the mirror is at Y=65. The renderer sends
the eye's height over this plane in `water_projection.w` only when the
current frame schedules a mirrored pass with opaque candidates. Zero
selects the sky fallback. Projection mode remains in `.z`; an archived
unmirrored view isn't a valid planar source. The reflected terrain draw
negates the height so its shader can clip the bed and submerged banks.

Binding 14 can outlive the pass. The water shader skips it when unavailable
or off-plane. With a valid pass, transparent black means no hit, opaque
black means a dark surface. Premultiplied coverage lets filtered boundaries,
the scissor clear and distant terrain fade into the same reflected sky.
Low and explicit water quality 0 use that sky alone. This approximation
includes the weather-dependent gradient, sun and moon, not individual
cloud meshes or stars.

## Matched replay

[Comparison sheet](water-reflection.webp): default before/after, then Low
before/after. Rows: noon looking down, sunset, right screen edge, overcast
sunset, night, moon, shoreline, sunset bank, just above water, submerged.
The baseline is `e867e312`, where Low still inherited full reflections.
At sunset the reflected disc is broken up by the surface; the old vertical
streak remains visible even under full overcast in the baseline.

Use the [same recording](../../tests/replays/water-reflection.json) on both
builds. In the graphics shell, run from the repository root with a release
build, then repeat with `--preset low` and a separate output directory:

```sh
timeout 200s "${CARGO_TARGET_DIR:-target}/release/craftination" \
  --assets "$PWD/assets" --skip-present --defaults --no-audio --no-hud \
  --validation --data-dir "$(mktemp -d)" --auto-world normal --seed 12345 \
  --width 1280 --height 720 --replay tests/replays/water-reflection.json \
  --replay-output screenshots/water-reflection
```

The final live steps fly diagonally over open water for 48 ticks and
descend through the surface facing the bank for 36 ticks. The last frame
of each sequence is the unsuffixed PNG.

## Cost on the sunset view

RX 5700 XT (RADV NAVI10), 1920×1080, scale 1.0. Same launch, without
validation, using 200 settled frames with no readback. Use
`RUST_LOG=info,craftination::replay=debug` and this replay:

```sh
python - <<'PY' > sunset-cost.json
import json
view = dict(feet=[288, 66, -160], angles=[178, -8], time=0.73, ticks=0,
            weather=dict(wind=[0, 0], coverage=0.42))
print(json.dumps(dict(steps=[view] + [dict(ticks=0)] * 199)))
PY
```

Medians of the last 160 retired GPU timestamps and peak `texture_bytes`
(Vulkan image allocations, not total process memory). This measures one
water-heavy view, not a general frame-rate benchmark.

| Settings | GPU ms | Planar ms | Water ms | Image bytes |
|---|---:|---:|---:|---:|
| Default before | 9.576 | 1.265 | 0.340 | 424,635,480 |
| Default after | 8.636 | 0.243 | 0.336 | 424,635,480 |
| Low before | 1.537 | 0.102 | 0.536 | 89,574,424 |
| Low after | 1.470 | off | 0.555 | 82,210,064 |
| Low before, forced off | 1.440 | off | 0.536 | 82,210,064 |

For the last row only, use a copy of the baseline assets with
`"water_quality": 0` added to the Low preset. Replays ignore saved
preferences. The analytical fallback costs about 0.02 ms more in the
water pass here; skipping the planar pass saves about 7 MiB. Default's
planar saving depends on how much submerged geometry is rejected.
