# Craftination world generation

`zc-worldgen` generates a 16 × 256 × 16 chunk from a seed, generator ID,
generation options and chunk coordinates. A generator is immutable and safe to
share between workers. The world runtime loads saved chunks first and calls
`Generator::generate` for missing chunks. It computes lighting separately.
This crate has no save I/O, window, GPU or scheduling dependencies.

## Generator identities

`zc_voxel::GeneratorId` owns the catalog shared with the save loader.
The following indices, keys, display names and terrain revisions are stable.

| Index | Key | Name | Revision | Aliases |
| --- | --- | --- | --- | --- |
| 0 | `zigcraft:overworld` | Overworld | 5 (3 and 4 for existing saves) | normal, overworld |
| 1 | `zigcraft:flat` | Flat World | 1 | flat |
| 2 | `zigcraft:shadow-test` | Shadow Test Scene | 1 | test, shadow-test, lighting-test |
| 3 | `zigcraft:overworld-v2` | Overworld V2 | 3 | overworld-v2, v2, v7 |

When adding a generator, append its identity in `zc-voxel`, implement the
terrain and query paths in a dedicated module, and add fixtures. Keep old
implementations available for saves that reference them. Changing the height
equations or random sequence requires a distinct persisted revision. New
normal worlds put all `level.dat` fields, including `overworld_revision: 5`,
inside `craftination_v2`. Older readers require a top-level `seed` and
reject this envelope before opening a writer. A top-level seed always
selects original metadata (revision 3 for normal worlds), preserving all
extensions, even keys named `overworld_revision` or `craftination_v2`.
Only the seedless envelope defines a revision; missing, null and unsupported
revisions inside it fail to open.

Revision 5 retains revision 4 terrain, caves and ores. Its trees use
world-coordinate priority peaks with three blocks of exclusion. Each chunk
also evaluates roots up to two blocks outside it and writes only the part of
each crown it owns. Independent, smaller patches select ground cover and
rocks; banks use the waterline on both sides of a chunk boundary. Existing
revision 4 envelopes continue to write `4` and extend with the original
row-major decoration stream. Revision 4 readers reject `5` as unsupported.

Revision 4 shapes relief from continuous climate and region fields, then
selects biomes and applies surfaces, caves, ores and decoration. Full-detail
map and column samples use the same heights and waterline as generation.
Reduced queries drop noise octaves; individual banks can shift. Revision 3
retains a second height pass blending nearby biome modifiers and uses one
central modifier on the map. Loaded map areas can supply an
overlay with live heights and blocks. The renderer checks cancellation
between rows, including during terrain shading.

## Seed entry and diagnostic modes

`parse_seed` trims spaces and horizontal tabs. An unsigned decimal string
that fits in 64 bits selects that seed. Other nonempty strings, including
negative numbers and decimal overflows, use the original FNV-1a hash of their
UTF-8 bytes. The creation menu resolves an empty field to a new number and
stores it with the world. Overworld V2 uses the low 32 bits of the seed for
its Luanti v7 noise and vegetation equations.

The `water`, `caves` and `decorations` fields of `GeneratorOptions` can
be switched independently for Overworld and Overworld V2. In the original
Overworld debug mode, the surface builder still filled valleys to Y=64 when
water was disabled. Rust leaves these cells empty and places decorations on
the exposed terrain. For seed 42 at chunk (−5, 1), disabling all three systems
changes the block CRC32 from `e8e0fa08` to `9206078e`. The result is exactly
the original payload with water cells removed. The old V2 generator ignored
these debug switches. Saved chunks always take priority over generation.

Shadow Test uses `ShadowVariant::Bend` for the shared lighting scene and
`DugCave` for the straight tunnel. The latter is tested across all 30 chunks
from (−4, −2) through (1, 2). `MapView::map_point` and `world_point` convert
between world X/Z and native image coordinates with positive Z pointing down.
Projected markers outside the image remain unclipped for the UI.

## Reproducing original Overworld traces

The Zig generator started a cache centre at block coordinates (0, 0).
For each request, it measured Euclidean distance to the chunk's minimum
X and Z in blocks. A distance **greater than 512** moved the centre to
the new origin. It applied 4 × 4 biome transition cells only **below 256**
blocks from the resulting centre. Order therefore changed biomes and their
surface, vegetation and derived lighting. The height field, terrain noise and
cave shapes were independent of the centre.

The original save format recorded neither the cache centre nor the order
in which workers acquired its lock. Even a cancelled job could move the
centre before its first cancellation check. A seed and coordinate therefore
cannot recover a unique historical result for every unsaved chunk.

The runtime reads saved chunks first. For missing chunks,
revision 3 `Generator::generate` reproduces the original generator's **first request**
at each coordinate. It starts at (0, 0) on every call, so a retry, another
worker or a different exploration route gives the same result. At a distance
of 256 through 512 blocks inclusive, it skips transitions. Above 512 the
centre moves before sampling and transitions apply again. This preserves
Overworld revision 3 without storing any new state in a save.

For diagnostics, call `ordered_replay` once per original generator instance.
Submit generation requests in the recorded lock acquisition order, including
cancelled requests that reached the lock. Skip cache hits and chunks loaded
from storage. A replay has its own centre and leaves normal generation alone.

```rust
use zc_voxel::ChunkPos;
use zc_worldgen::{Generator, GeneratorId};

let generator = Generator::with_revision(GeneratorId::Overworld, 12345,
    Default::default(), zc_worldgen::OverworldRevision::V3);
let pos = ChunkPos::new(6, 2);
let cold = generator.generate(pos);
let mut replay = generator.ordered_replay();
replay.generate(ChunkPos::new(33, 0));
let ordered = replay.generate(pos);
assert_eq!(ordered.heightmap, cold.heightmap);
assert_ne!(ordered.biomes, cold.biomes);
```

The tests run all 168 original Overworld requests both ways, grouped by seed
in the order in [chunks.txt](tests/chunks.txt). Only these three payloads
differed in that trace. Each prior chunk below suffices to reproduce the
alternate result from a fresh replay. CRC32 values cover block and biome
bytes in storage order.

| Seed | Prior chunk | Target | Cold blocks | Ordered blocks | Cold biomes | Ordered biomes |
| --- | --- | --- | --- | --- | --- | --- |
| 1337 | (60, 128) | (7, −27) | 474ee22b | 474ee22b | b87a82fa | f0d594f3 |
| 12345 | (33, 0) | (6, 2) | bccd13ac | 02b21f0d | f6d0a5ad | 4b016227 |
| 0 | (60, 128) | (7, −27) | 29f856f0 | 94a7bb5d | 1d067397 | 80a273ff |

All 168 height fields matched. For seed 0 at (7, −27), the original packed
light CRC32 changed from `55c59d99` to `7b54fbb0` when the blocks changed.
Tests also check the two distance thresholds and all 90 transition rules in
both directions across the 45 saved biome IDs.

For Overworld map reductions 3 and 4, the original persistence field sampled
zero octaves and normalized by zero. On the reference machine this produced
height −2147483648 over land. Rust keeps at least one octave. This affects
coarse map and diagnostic queries only. The reduced sampling test covers 1,000
records. It checks the 905 valid originals bit for bit and bounds the 95
repaired records.

## Local checks and tools

```sh
cargo test -p zc-voxel -p zc-worldgen
cargo test --release -p zc-worldgen
cargo run --release -p zc-worldgen --bin worldgen-report
cargo run --release -p zc-worldgen --bin worldgen-report -- --seed 12345 --width 64 --depth 64
cargo run --release -p zc-worldgen --bin worldgen-climate-snapshot -- --output target/climate.json
cargo run --release -p zc-worldgen --bin worldgen-climate-snapshot -- --format ppm --field humidity --output target/humidity.ppm
```

The fixtures come from Craftination commit `6346dc24` using Zig 0.16.0.
[Chunk checksums](tests/chunks.txt) list generator index, unsigned seed,
chunk X and Z, followed by CRC32s of blocks, biomes, little-endian heights
and packed light. The generator checks the first three payloads. The last
one is available to the lighting runtime. The release tests include the full
five-seed terrain report, with 1,310,720 surveyed columns. Both build modes
verify the default 128 × 128 climate JSON, all ten PPM fields, and raw map
pixels with a live overlay. Climate reduction levels range from 0 through 4.
Use `--output -` for stdout. The default destination is now
`target/worldgen-climate-snapshot.json`.
