# Continents: geography preview

These maps sample the regional planner independently of the camera and
loaded chunks. See [Continents in game](continents.md) for the full voxel
surface, river beds, vegetation, sites, save contract and release measurements.

![Seed 42, 32,768 blocks across, centred at zero](continents-atlas.webp)

## Reproduction

From the workspace root in `devenv shell --profile unit`:

```sh
cargo xtask worldgen report --generator continents
cargo xtask worldgen report --generator continents --starts
cargo xtask worldgen climate --generator continents --format ppm --seed 42 \
  --origin-x=-16384 --origin-z=-16384 --width 1024 --depth 1024 --step 32 \
  --field terrain --output target/atlas.ppm
cargo xtask worldgen climate --generator continents --format ppm --seed 42 \
  --origin-x=-3072 --origin-z=-2560 --width 896 --depth 768 --step 8 \
  --field spawn --output target/home.ppm
```

Change `--field` to `ownership`, `depth`, `ridges`, `temperature`, `climate`
or `drainage` for individual layers. Use `game-map` for the playable map
pass with its normal shading and channel widths. The climate map shows the background
moisture and temperature. Drainage additionally considers upwind relief
and ocean fetch. River lines are widened by half a pixel for legibility.

## Topology

The survey uses seeds 42, 1337, 424242, 8675309, 987654321, 4294967338
and 26 independent values from the seed mixer. Repeat `--seed` to select a
subset. Each window samples every 128 blocks. A sample counts as marine
when it lies on the ocean side of the coastline, before drainage.

| Origin X, Z | Side | Mean marine share | Min–max |
| --- | ---: | ---: | ---: |
| −19456, −11520 | 32,768 | 59.82% | 50.74–67.58% |
| 11264, −90112 | 65,536 | 59.86% | 55.68–66.12% |

Across 10,485,760 samples the area-weighted share was 59.85%. In each
window at least 97.65% of sampled sea belonged to one four-connected
component. The first window's extremes were 8675309 and 15839785061582574730.
Seed 1337 had a complete land component spanning 19,584 blocks in the
larger window. These are estimates: narrow channels and causeways can
disappear at this spacing.

`censored` counts land components touching an edge. The other land statistics
exclude these. Axis is the longer side of the bounding box. `small`, `major`
and `continents` count spans of 400–2,000, 3,000–9,000 and ≥12,000 blocks.
Area is in square blocks. `short_runs` and `wide_runs` count horizontal and
vertical crossings of 100–800 and ≥2,000 blocks between distinct components;
several lines can cross the same strait. `max_shore_l1` uses Manhattan
distance to the nearest sampled land in the window.

## Home island

![Seed 42 starter island, rivers and raised lakes](continents-spawn.webp)

Red marks the start at (705, −8), on a sampled 16.44 million square
block island. The separate start survey found candidates on all 32 seeds.
Estimated connected areas ranged from 5.66 to 40.85 million square blocks.
The shore estimate counts eight-neighbor 64-block steps. The planner checks
the final surface around each candidate. The client checks the resident
ground and headroom before placing a new player.

Each island group owns a finite priority flood on jittered 64-block nodes.
Every intersecting 4,096-block cache tile uses that same solution. A marine
neighbor fixes the outlet; priority order breaks ties on flats. Reverse
traversal accumulates runoff. Ponded nodes supply a spill height, clipped
against actual relief. The cache holds up to 128 geometry tiles and 24 MiB
of drainage plans. `cache_bytes` estimates retained plan data and vector
capacity after start selection, excluding allocator overhead, in-flight
plans and temporary solve buffers.
