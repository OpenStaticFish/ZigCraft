# Normal Overworld: revision 3 → 4

Five paired runs on a Radeon RX 5700 XT (RADV), 960×540, default graphics
(distance 15), two workers, no HUD, stock static weather (coverage 0.42,
wind 0,−2), starting at noon. Each pair shows **3 above 4**. Columns:
actual spawn looking north at −35°, then the same northbound flight from
(8,104,8) at −22° at 0, 3 and 6 seconds, then overhead at (8,158,8),
pitch −89.9°. All positions are feet; yaw −90°. Seeds in table order.

![Five pairs of spawn, flight and overhead views](overworld-survey.webp)

Before tuning, four of five surveys topped out at Y=83 or lower. The
first three flights had similar low horizons. Seed 987654321 had a straight
wall cutting across the approach to the hillside. Three starts fell back
to the recorded location, all dry, but short plants counted as unstable
ground. The old sea floor also ended about 12 blocks below the land at
the ocean threshold, and only some region roles carved rivers.

Revision 4 uses continuous relief instead of cuts between region centers
and a second biome-dependent height pass. Region weights control hill and
ridge strength and channel width. The river follows a signed noise contour
across roles; shoulders flatten before the bed cuts below sea level. Look
for the bend beside spawn on 42, rolling forest approach on 424242,
estuary on 8675309 and the slope replacing the wall on 987654321. Seed
1337 stays relatively open. Broad sand flats remain a candidate for later
beach and estuary biome work; local vegetation and rock detail are separate.

| Seed | Spawn feet 3 → 4 (* fallback) | Y range (mean) 3 → 4 | Y ≤ 64 % 3 → 4 | Ocean % both | ms/chunk 3 → 4 |
|---|---|---|---|---|---|
| 42 | 8,81,8* → 8,84,8 | 49–80 (66.20) → 60–87 (65.79) | 32.58 → 53.22 | 2.94 | 3.951 → 2.886 |
| 1337 | 4,82,4 → 8,83,8 | 46–74 (63.61) → 57–77 (67.18) | 40.58 → 26.55 | 12.01 | 3.866 → 2.819 |
| 424242 | 8,82,8* → 8,85,8 | 43–83 (64.20) → 53–85 (67.36) | 23.04 → 31.50 | 12.27 | 3.996 → 2.815 |
| 8675309 | 4,81,14 → 8,83,8 | 46–71 (64.33) → 58–81 (67.20) | 29.31 → 30.14 | 8.30 | 3.930 → 2.769 |
| 987654321 | 8,84,8* → 8,86,8 | 51–144 (73.21) → 59–160 (77.50) | 24.11 → 30.36 | 0.22 | 3.897 → 3.028 |

The report covers [−256,256)². Y=64 includes dry banks, not just water.
The ocean mask above coincides with submerged ocean terrain in both runs.
The following percentages count only full-detail columns with beds strictly
below sea level, split by ocean classification before caves and decorations.

| Seed | Ocean water % 3 → 4 | Inland water % 3 → 4 |
|---|---|---|
| 42 | 2.94 → 2.94 | 10.09 → 31.51 |
| 1337 | 12.01 → 12.01 | 7.30 → 1.43 |
| 424242 | 12.27 → 12.27 | 0.49 → 13.60 |
| 8675309 | 8.30 → 8.30 | 2.04 → 9.95 |
| 987654321 | 0.22 → 0.22 | 11.71 → 16.36 |

The largest tradeoff is on 42: the river makes a useful landmark but
also puts more water between opposite sides of the starting area.
Timing is a single local release run per
revision, 64 full chunks per seed (chunk X/Z −4 through 3), one thread,
excluding lighting and rendering. These are observations, not a performance gate.
Full-detail map tests compare generated heights and water before caves and
decoration. The coarsest preview is allowed mean absolute error ≤5 blocks
and ≤10% water disagreement across the test sample.

## Repeat

Run in the graphics devenv shell from the workspace root. For the old
route, supply a fresh temporary save directory containing only `level.dat`
with `{"generator_index":0,"seed":42}` (replace the seed for each run)
via `--save-dir`. Omit that argument for current terrain.

```sh
cargo run --locked --release -p zc-worldgen --bin worldgen-report -- --legacy --time-chunks --water-coverage
cargo run --locked --release -p zc-worldgen --bin worldgen-report -- --time-chunks --water-coverage
cargo build --locked --release -p craftination
timeout 120s target/release/craftination --skip-present --defaults --no-hud --no-audio \
  --data-dir "$(mktemp -d)" --auto-world normal --seed 42 --workers 2 \
  --width 960 --height 540 --replay tests/replays/overworld.json \
  --replay-output screenshots/overworld/4/42
```
