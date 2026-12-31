# Water surface and motion (#1076)

The [flight](water-flight.webp) shows `e867e312` on the left and the surface
change with #1078 on the right, clear above overcast. The seven-second route starts on
the sand, crosses five chunk boundaries at 30 blocks/s, then holds over deep
water for three seconds. The animation samples every third captured frame.

![Matched shore-to-ocean flights](water-flight.webp)

The stills below are native-resolution crops from frame 155. From top to
bottom: clear and overcast on default settings, then clear and overcast on
Low. Low disables cloud geometry but retains the weather-dependent sky.

![Open water before and after](water-surface.webp)

## What moves

Both Vulkan draw paths subtract the camera from the model translation.
`vFragPosWorld` therefore still supplies the view ray. For the surface only,
add back the camera modulo 1024 blocks. Use integer cycles over that distance
and over 512 seconds of simulation time. The old day fraction advanced just
1/1200 per second and jumped at midnight. Freezing or moving the sun now
leaves the waves alone.

Three long waves steer the shorter ripples. Screen-space phase derivatives
fade out frequencies too high to resolve. The vertical component of the
depth gap attenuates the slopes in shallow water. This estimates shelter
from the visible bottom, not a biome or wind simulation. The surface stays
geometrically flat. Two skewed footprints of the pack's straight RGB water
tile replace the per-quad pattern and grid. With mipmaps off, unresolved
detail fades to an estimate from four fixed base-level points inside the
tile. The water surface needs no new texture, descriptor or attachment.

## Reproduce

From a graphics devenv shell, build the release binary. Run on each revision
with fresh output paths, first as written, then with `--auto-preset low`.
Generate each recording once; replay files are ordinary JSON.

```sh
cargo build --release --locked
python3 - <<'PY'
import json
for name, coverage in [('clear', 0), ('overcast', 1), ('timing', 0)]:
    timing = name == 'timing'
    steps = [dict(feet=[124 if timing else 34, 68, -168], angles=[0, -24],
                  time=.39, ticks=0, weather=dict(wind=[0, -2], coverage=coverage, dynamic=False))]
    for i in range(483 if timing else 210):
        step = dict(live=True, ticks=1 if timing else 2)
        if not timing:
            step['capture'] = f'{i:03d}.png'
            if 30 <= i < 120:
                step['input'] = dict(controls=dict(movement=[0, .6], sprint=True))
        steps.append(step)
    with open(f'{name}.json', 'w') as out:
        json.dump(dict(steps=steps), out)
PY
for sky in clear overcast; do
    ZIGCRAFT_GPU_DIAGNOSTICS=1 timeout 180s "${CARGO_TARGET_DIR:-target}/release/craftination" \
        --skip-present --defaults --no-audio --no-hud --validation --workers 4 \
        --data-dir "$(mktemp -d)" --auto-world normal --seed 12345 --width 960 --height 540 \
        --replay "$sky.json" --replay-output "screenshots/$sky"
done
```

For timings, use `timing.json`, 1920×1080, `RUST_LOG=info,craftination::replay=debug`,
no validation or diagnostics and no captures. Take GPU timestamps for frames
121–480 inclusive after warmup. Read allocation samples separately from
`Vulkan retirement` during the validated flights.

## Local results before reflection integration

Radeon RX 5700 XT, RADV, Vulkan 1.3, release, same machine and route. Times
are milliseconds, before → after. All 360 selected frames reported water
and total GPU timestamps for each run. These are water-heavy views, not
general gameplay frame rates.

| Settings | Water median | Frame median | Frame p99 |
| --- | ---: | ---: | ---: |
| Default (radius 15, 4× MSAA) | 1.167 → 0.376 | 5.154 → 4.340 | 5.195 → 4.397 |
| Low (radius 6, 1×) | 0.700 → 0.249 | 1.397 → 0.943 | 1.405 → 0.953 |

The highest sampled application-local allocations on the flight were
unchanged: default 248.31 MiB clear / 290.29 MiB overcast, Low 64.88 MiB
in either weather. Image allocations were 120.31 / 162.29 / 32.88 MiB,
respectively. The shader replaces six four-octave noise evaluations with
analytic slopes and caps each of the two filtered atlas footprints at two
taps. This initial comparison isolates the surface work at `f7283835`;
that revision still used a final-mip lookup for distant Low water.

At the stationary end of the flight, mean absolute RGB change over two
seconds (frames 125 and 185, x=200..759, y=290..519, 8-bit sRGB) rose from
0.14 to 4.58 in clear weather and 0.16 to 5.41 under overcast on default.
This includes the moving sun. The Vulkan `water_waves_follow` test isolates
the surface with a fixed sky, compares the same world patch across x=−512
and checks that a one-block shelf has less than half the deep-water change.
For an inland check, use normal seed 42, feet (24,67,−30), angles (5,−18),
time 0.39, coverage 0.1. The river bend lost the rows of repeating flecks
while the banks and shallow steps stayed visible.

## With #1078 and base-level Low sampling

The images above show the rerun after merging `f817de4f`, including the new
sky reflection and Low's switch to the sky-only path. Using the same frames
and settings, median water / total GPU times were 0.414 / 4.241 ms on
default and 0.300 / 0.977 ms on Low. Peak sampled local allocations matched
the original default runs and dropped to 62.91 MiB on Low. The fixed ocean
patch changed by 1.59 clear and 1.95 overcast on default, with the strongest
movement visible farther out in the reflected sky.
