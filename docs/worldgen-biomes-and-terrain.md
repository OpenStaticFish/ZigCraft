# Overworld biomes and terrain

Begin with the [generator registry and compatibility notes](../crates/worldgen/README.md).
The original Overworld and Overworld V2 have distinct identities and terrain
algorithms. This guide covers the original Overworld. Keep the numeric IDs,
declaration order and terrain revisions stable for existing worlds.

## From seed to block

1. [Fields](../crates/worldgen/src/overworld/noise.rs) supplies seeded
   coordinate warps, continentalness, erosion, climate and detail. The
   [region layer](../crates/worldgen/src/overworld/region.rs) blends
   neighboring controls before the column is sampled.
2. [Terrain](../crates/worldgen/src/overworld/terrain.rs) establishes the
   ocean floor or the land base, then applies paths, ridge contributions,
   erosion and local detail. The biome modifier acts before peak compression
   and river carving. The order affects which columns meet biome thresholds.
3. [Overworld](../crates/worldgen/src/overworld/mod.rs) chooses terrain
   modifiers from the unmodified samples. At high detail it blends
   neighboring contributions. Coarser map sampling uses the central one.
   Full chunk generation uses neighboring heights to calculate slopes.
4. [Biome selection](../crates/worldgen/src/overworld/biome.rs) considers
   height and slope, then scores temperature, humidity, elevation,
   continentalness, ruggedness and ridge mask against
   [the definitions](../crates/worldgen/src/overworld/biomes.rs).
   Ruggedness is one minus erosion. A strong river signal above 0.5 at
   heights below 120 wins first. Temperatures at or below 0.20 give a
   frozen river. Ocean biomes also require continentalness below 0.37 and
   normalized elevation at or below 0.30. The first winning definition
   keeps a tie. Priority affects the score within eligible ranges.
5. [Surfaces](../crates/worldgen/src/overworld/surface.rs) assign material
   layers. [Caves](../crates/worldgen/src/overworld/caves.rs) and
   [decorations](../crates/worldgen/src/overworld/decorate.rs) use the same
   seeded inputs. The world runtime initializes light after loading or
   generating the chunk.

## Regions

Transit regions are flatter and sparsely decorated. Destination regions can
emphasize lakes, forests or mountains. Boundary regions separate these areas
with little vegetation. The blended controls influence amplitude, movement
corridors, river strength, vegetation density and local variation. Inspect
neighboring cells when tuning an individual role.

## Changing a biome

Add the stable `Biome` ID in [zc-voxel](../crates/voxel/src/block.rs).
Update colors in [the palette](../crates/voxel/src/palette.rs) and add a
`BiomeDefinition`. Start with the structural and climatic bounds. Apply
height modifiers for shaping only when changing surface or vegetation rules
alone cannot produce the intended terrain. Consider wetland adjustments,
shorelines, slopes, river overrides and ties near range boundaries.

```sh
cargo fmt --all
cargo test --locked -p zc-worldgen -p zc-voxel -p zc-world
cargo xtask worldgen report
cargo xtask worldgen climate --seed 42
```

Check [generation fixtures](../crates/worldgen/tests/generation.rs),
distributions across representative seeds, height ranges, ocean coverage,
mountains and the climate grid. Add focused tests at negative coordinates
and chunk edges. Describe any intentional terrain change and how old saves
select their generator.
