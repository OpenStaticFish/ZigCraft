# Continents

Choose **Play → New world**, enter a name and seed, then **Choose terrain →
Continents → Review → Create and play**. The quick-create button uses the
default Overworld. For an unsaved session from the repository root:

```sh
devenv shell --profile graphics -- cargo run --release --locked -- --auto-world continents --seed 42
```

Add `--save-dir <new-directory>` to keep a direct-launch session. To reopen,
use `--save-dir <same-directory>`. No save conversion is necessary. The four
earlier generators retain their menu slots and bounds. See the
[geography survey](continents-atlas.md) for the 32-seed coverage, connectivity,
island sizes and crossing measurements.

## Seed 42 field guide

Start at (705.5, 87, −7.5), facing south. Turn north for the birches
at (689, −56), then head west to the wooded river at (449, −184).
The two ferry landings are just
down the channel at (423, −171). Turn inland for the pass at (273, −8)
and the beacon at (200, 194). Walk west into the hill from (353, 40) at
Y=90. A collapsed mine lies at (458, 297). These pairs are X/Z; the mine floor is at
Y=113. The lake north of home (705, −504) has water through Y=69, five
blocks above sea level. Beyond it, dive near (809, −941) for the hull.
The harbor at (1849, −37) and flooded court at (1571, −816) are longer trips.
Double-tap jump for creative flight. There are no controllable boats.

![River, ferry, lake; pass, beacon, cave opening; harbor, mine and submerged hull](continents-places.webp)

## Generation and storage

`zigcraft:continents` is slot 4. The CLI also accepts `continents`. Generator
revision 1 is independent of the `craftination_v3` metadata envelope and
chunk codec 4. The envelope records the vertical interval, generator, seed,
codec, first start, last player position and movement settings. A returning
player resumes walking or flying at the recorded position. Noclip resumes
only when the save explicitly records creative mode, flight and noclip
together. Saves with a position and no flight flag retain the previous
flying default. Camera orientation is not saved. Earlier generators keep
their existing persistence rules.

For a new start, the game checks the atlas candidates against generated
blocks. It searches up to 12 blocks for solid ground, dry feet and
headroom, then tries one alternate if available. Creation reports an
error if neither patch is safe. Both menus and direct launches
with `--save-dir` wait for a valid start and a running save writer before
publishing a new save. Walking through a hole below Y=−64 returns you to
checked ground nearby. If there is no dry landing, you hover above the local surface.
Double-tap jump over safe ground to end the rescue flight. It leaves
creative mode unchanged, including across saves. A save opened
mid-fall uses the same local check, even if you have built over the start.
Players already flying keep their positions.

Y is signed in game and local in storage. Add 64 to obtain the row in a
Continents column. The 24 consecutive 16³ sections span Y=−64…319, with
−65 denoting an empty height and 320 a valid mesh face. Runtime blocks and
packed light occupy 288 KiB per column; a populated wet mask takes 12 KiB.
Each resident Continents chunk also holds 2 KiB of temperature and humidity
samples. Workers collect them during generation or rebuild them when loading
a save. Dynamic weather keeps the last sample while a chunk loads and
retries on the next tick, so movement never needs to solve a watershed.

On disk each section is empty, one uniform block/light pair or 4,096 pairs.
The directory includes all 24 lengths. The checksum covers the layout,
coordinates and payload. The loader checks profile, total size, sections
and signed heights. A dense incompressible column fits a region slot.
Legacy region versions 2/3 retain their own decoding and write rules.

The CPU mesher emits a combined draw stream per pass and computes bounds
from actual vertices. The experimental fixed-size GPU probe remains a
legacy-layout diagnostic. The camera, shadows and light volumes use world
coordinates. The default cloud layer at 192 can intersect high summits.
The sea mirror stays at Y=65; local water uses its own elevation.

The atlas owns the geography, spill levels, runoff, interpolated upwind
exposure and ranked starts. A worker evaluates only its chunk and the
bounded planning halo. When reopening near the start search area, the game
ranks starts before dispatching collision chunks. Distant sites and trees
skip that search. A cell can reserve one site; the first viable
proposal wins. The inset covers paths, supports and tree crowns. Tree
anchors include a three-block halo. Full samples return the solid top
before cover or structures. At one block per pixel or closer, the live map
uses the exact resident column, including a cut or a completely empty
column. At broad scales it uses the highest resident surface in the
sample area and expands reaches by part of a pixel. Planning
tiles are 4,096 blocks wide and independent of the 128-block site grid.

## Habitat and material guide

Rows group variations sharing a ground or canopy rule. Names refer to
existing biome IDs. The remaining registry entries belong to other generators.

| Habitats and neighbors | Ground and cover | Exclusions |
| --- | --- | --- |
| Deep Ocean, Ocean, Cold Ocean, Frozen Ocean, Warm Ocean | Deep gravel and scoured rock grade through clay to shelf sand; cold shallows carry ice and kelp, warm light reaches coral heads and fans | No reef in the deep basins; aquatic plants need water above |
| Beach, Snowy Beach, Stony Shore | Sand, snow or exposed rock beside the shelf, grading to terraces and wooded banks | No continuous sand strip around bluffs |
| Mangrove Swamp | Wet warm beaches with mud, spreading roots and a low canopy | No cold or dry margins |
| River, Frozen River | Sand, gravel and clay below channels and lake shelves; moist banks feed adjacent woods | No ordinary tree trunks in open water |
| Plains, Dry Plains, Meadow | Grass over dirt, flowering patches, clear building ground, occasional isolated tree | No decorative stone slabs or cobbles |
| Forest, Birch Forest | Moist meadow margins with mixed deciduous crowns, canopy gaps, fallen trunks and flowers | Fallen logs require level support |
| Taiga, Snowy Taiga, Snow Tundra | Cool uplands and cold plains with grass or snow over dirt, conifers thinning to treeless tundra | No tropical plants |
| Jungle, Savanna | Hot wet forest with taller trunks or dry grass with sparse acacias | No dense canopy on the dry side |
| Desert, Badlands | Sand with clustered cacti, or red sand over terracotta terraces | No woodland cover |
| Foothills, Mountains, Jagged Peaks, Snowy Mountains | Grass gives way to exposed rock and climate-dependent summit snow; openings expose stone | No trees on bare stone |

Noise and uplift vary the depth of soil, folded terracotta, clay and stone.
Coal, iron and gold form lenses in suitable hosts. The deepest galleries
have occasional lava. Wet provinces have rock banks and local water
tables at Y=7 or 18. Large chambers,
fractures and smaller passages intersect. A tube reaching open sky changes
the queried natural top as well as the voxel surface. Caves use local rock,
depth and moisture without replacing the surface biome. All materials use
the existing block and texture registry. No new asset IDs or third-party
art are required. The default pack reports 81 loaded textures and six
fallbacks. Sites are environmental structures with no inhabitants or quests.

## Reproduction and captures

Run inside the graphics development shell after `cargo build --release --locked`.
Use a separate temporary directory for each replay. Omit `--preset low` for
Default. For the other seeds use `continents-<seed>.json`.

```sh
cargo xtask worldgen report --route
cargo run --locked --release -p zc-worldgen --bin worldgen-report -- --compare
cargo xtask worldgen climate --generator continents --format ppm --field game-map \
  --seed 42 --origin-x=-831 --origin-z=-1544 --width 512 --depth 512 --step 6 \
  --output target/home-map.ppm
data=$(mktemp -d)
timeout 120s target/release/craftination --skip-present --validation --defaults \
  --data-dir "$data" --auto-world continents --seed 42 --workers 8 \
  --width 960 --height 540 --preset low --replay tests/replays/continents.json \
  --replay-output "$data/views"
```

The five maps and both camera sheets use seeds 42, 1337, 424242, 8675309
and 987654321 in that order. Each map spans 3,072 blocks centered on the
start. Each camera row shows ground travel, flight, the waterline and an
underground gallery. The gallery search requires a naturally lit ceiling
and six blocks of clear sight below zero. The camera sheets are downsampled.

![Playable full-pass maps, one per seed](continents-maps.webp)

Default, 15 chunks (709 resident):

![Default: five starts, aerial views, waterlines and galleries](continents-default.webp)

Low, 6 chunks (113 resident):

![Low: five starts, aerial views, waterlines and galleries](continents-low.webp)

Seed 42, six frames from the continuous 90-tick flight. The recording
writes each intermediate frame with normal streaming budgets.

![Flight north toward the birches](continents-journey.webp)

Low and Default above the snowfield at (785.5, 289, 1962.5). The highest
16-block grid sample on this route was Y=273 at (689, 2024). The other
four routes peaked at 206, 177, 228 and 265. The Default clouds cross
the mountainside below this camera; Low disables clouds.

![Seed 42 summit, Low and Default](continents-summit.webp)

## Generation measurements

Release, Rust 1.98.0, single generation caller, 256 chunks around each
generator's own start, Overworld revision 5. Cold includes constructing
the generator, choosing the start and generating the first chunk. Warm
measurements exclude lighting and meshing. The map is a full 512² pass at
two blocks per pixel, up to eight raster workers. Times in milliseconds;
each pair is Overworld / Continents.

| Seed | Cold | Warm median | Warm p95 | Map | Retained Continents plans (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 42 | 4.00 / 10.40 | 3.63 / 0.36 | 4.15 / 0.39 | 24.58 / 32.86 | 249056 |
| 1337 | 3.17 / 10.91 | 3.18 / 0.49 | 3.89 / 0.63 | 28.09 / 39.01 | 189338 |
| 424242 | 3.59 / 12.65 | 3.19 / 0.38 | 3.67 / 0.50 | 23.58 / 30.18 | 225352 |
| 8675309 | 3.13 / 30.24 | 3.14 / 0.40 | 3.93 / 0.54 | 23.93 / 32.44 | 659048 |
| 987654321 | 3.25 / 11.74 | 3.08 / 0.45 | 5.58 / 0.57 | 24.46 / 40.21 | 205440 |

The first island solve and map pass cost more. Warm chunk generation met
both timing targets in this sample. The last column comes from a separate
start survey after adding per-plan byte counts. The highest retained
capacity across 32 seeds was 692,646 bytes. This excludes temporary
solve buffers and in-flight snapshots. Under pressure the streamer drops
distant plans first. Chunk jobs share one watershed snapshot until the
batch drains or the streaming target changes.

## Streaming measurements

Run the two commands sequentially in the graphics shell with fresh output
directories. The two worker settings give the shared pool eight workers.

```sh
export ZIGCRAFT_GEN_WORKERS=4 ZIGCRAFT_MESH_WORKERS=4
for world in normal continents; do
  timeout 600s cargo xtask matrix --world "$world" --seed 42 --presets low \
    --scenarios traversal,teleport-eviction --duration 15 --trace \
    --output-dir "benchmark-results/$world"
done
```

Release, RX 5700 XT, RADV Mesa 26.1.4, 1920×1080 offscreen, uncapped,
validation off, timing limits on. Both worlds kept all six chunks of
requested radius. All four runs settled before sampling, completed 15 s
and returned a GPU timestamp for every measured frame. Each row represents
one run over the first part of the stock path, including the same camera
positions in both worlds. Those positions can be underground in one world
and above ground in the other.

| Path | Generator | Frames | FPS avg / p1 | Frame ms p99 / max | GPU ms avg / p99 | Mean draws | Mean visible terrain vertices |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Traversal | Overworld | 29,193 | 1946 / 1004 | 1.00 / 1.88 | 0.50 / 0.97 | 126 | 93,262 |
| Traversal | Continents | 20,165 | 1344 / 1056 | 0.95 / 1.76 | 0.73 / 0.92 | 70 | 300,324 |
| Teleport and eviction | Overworld | 34,916 | 2328 / 1253 | 0.80 / 22.11 | 0.42 / 0.74 | 84 | 58,979 |
| Teleport and eviction | Continents | 30,851 | 2057 / 923 | 1.08 / 16.01 | 0.47 / 1.05 | 51 | 82,680 |

Peak MiB from the benchmark completion log and GPU report. World is the
streamer's CPU budget estimate, including mesh capacity and retained plans.
Mesh is the vertex payload for target chunks (32 bytes per vertex).
Peaks can occur on different frames, including warmup. Queues are the
highest generation, mesh, light and upload counts during sampling.

| Path | Generator | World | Mesh | GPU | Queue peaks |
| --- | --- | ---: | ---: | ---: | --- |
| Traversal | Overworld | 46.36 | 23.75 | 125.03 | 17 / 35 / 782 / 11 |
| Traversal | Continents | 54.98 | 21.77 | 89.88 | 17 / 38 / 0 / 5 |
| Teleport and eviction | Overworld | 43.55 | 21.17 | 123.53 | 91 / 38 / 0 / 2 |
| Teleport and eviction | Continents | 56.86 | 23.74 | 121.28 | 91 / 38 / 0 / 1 |

Continents retained up to 248,896 bytes of plans on both paths. Every
frame submitted terrain and all queues finished empty. The taller world
used more CPU memory, exposed more vertices and had lower average FPS on
both paths. Its p99 frame time was slightly lower during traversal and
higher during teleport and eviction. These short samples do not measure
long-session cache turnover or performance at Default distance.

## Verification scope

The five home basins have regression checks for wet, non-increasing
rounded river centerlines. The seed 42 recordings cover an elevated lake
and both sides of the sea surface. Water levels come from generated
voxels; there is no dynamic flow simulation. The route report verifies
twelve blocks of passage at each recommended cave entrance. The six seed
42 sites have a support check across chunk boundaries. These are sample
checks; the planner does not pathfind the entire itinerary on every seed.
Integer generation extends beyond the range where a floating-point camera
can distinguish neighboring blocks. The sea survey and spawn areas are
estimates at their respective grid spacings.
