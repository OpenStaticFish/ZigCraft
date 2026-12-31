# Normal Overworld: revision 4 → 5

Each pair shows **revision 4 above revision 5**, at eye level on the left
and from above on the right. Seed 42, noon, zero simulation ticks, stock
static weather (coverage 0.42, wind 0,−2), default graphics, distance 15,
960×540, no HUD, two workers, Radeon RX 5700 XT (RADV). All cameras use
feet coordinates; the eye is 1.62 blocks higher.

## Forest

Oak and birch now share a stand on the rise. Look for differences in
trunk height and crown width and the gap at the top of the slope.

![Forest, before and after](overworld-forest.webp)

## Clearing

The westward approach to the spruces has groups of wildflowers and
short stretches of bare grass between the taller patches.

![Clearing, before and after](overworld-clearing.webp)

## Riverbank

Shallow rock groups and grass follow the bend on dry ground. The channel
remains clear all the way across, including at the chunk boundary.

![Riverbank, before and after](overworld-shore.webp)

## Cost

One local release survey per configuration, seed 42. Water and caves on
throughout. Terrain only disables decoration, including ores. Generation
times cover 100 full chunks, X/Z −5 through 4, one thread. Counts and mesh
sizes use the inner 64 chunks (−4 through 3) so all four neighbors are
available. Counts exclude terrain, water, ice and underground ores. Mesh
bytes are `Mesh::bytes()` before lighting, with a distinct tile per block
ID, averaged over the inner chunks. These are observations, not budgets.

| Pass | ms/chunk | Tree roots | Tall grass | Flowers | Rocks | All decoration voxels | Mesh bytes/chunk |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Terrain only | 2.831 | 0 | 0 | 0 | 0 | 0 | 171,066 |
| Revision 4 | 2.807 | 37 | 3,873 | 0 | 0 | 4,816 | 202,719 |
| Revision 5 | 2.949 | 67 | 1,306 | 561 | 121 | 4,312 | 199,545 |

Low-preset traversal, same seed and GPU, Mesa 26.1.8, rustc 1.98.0,
1920×1080, distance 6, two workers, 96 MiB mesh budget. Both 10-second
offscreen runs settled and finished with timing limits enabled and a GPU
timestamp per frame. The decorated run cost 0.032 ms more per frame on
average and 0.299 ms more at p99. This comparison includes ore generation
and light from glowstone.

| Pass | Frames | FPS avg / p1 | Frame ms avg / p99 | GPU ms avg / p99 | Draws / vertices avg | Peak GPU MiB | Queue peaks (gen/mesh/light/upload) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Terrain only | 20,506 | 2,051 / 1,115 | 0.488 / 0.897 | 0.470 / 0.789 | 115 / 48,957 | 118.4 | 17 / 26 / 0 / 0 |
| Revision 5 | 19,240 | 1,924 / 836 | 0.520 / 1.196 | 0.492 / 0.805 | 157 / 60,861 | 119.4 | 17 / 28 / 1,304 / 1 |

## Repeat

In the graphics devenv shell, build `cargo build --release --locked -p craftination`.
For the old view, add `--save-dir` with a fresh directory containing
`level.dat` set to `{"craftination_v2":{"generator_index":0,"seed":42,"overworld_revision":4}}`.
Use separate output directories. The [replay](../tests/replays/overworld-detail.json)
records the camera positions and angles.

```sh
timeout 150s target/release/craftination --skip-present --defaults --no-hud --no-audio \
  --data-dir "$(mktemp -d)" --auto-world normal --seed 42 --workers 2 \
  --width 960 --height 540 --replay tests/replays/overworld-detail.json \
  --replay-output screenshots/detail
```

For the terrain baseline add `--chunk-debug-mode --chunk-debug-enable watergen,waterrender,caves`
before `benchmark` and change the output name.

```sh
ZIGCRAFT_BENCHMARK_RUNNER=local-linux-x86_64 timeout 180s target/release/craftination \
  --data-dir "$(mktemp -d)" --skip-present --workers 2 benchmark --seed 42 \
  --world normal --preset low --scenario traversal --duration 10 \
  --output benchmark-results/decorated.json --evidence
```
