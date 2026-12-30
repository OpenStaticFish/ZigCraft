# Legacy world fixtures

- `level-v0.1.dat` comes from the v0.1 world-persistence fixture in Craftination revision `6346dc24`.
- `r.-1.1.mca` was emitted by that revision's Zig 0.16.0 `serializeChunk` and `RegionFile.writeChunk` code on Linux x86_64. It contains two v3 chunks at (-32, 32) and (-1, 63). The first includes an unknown block ID, colored light, a negative height, and a biome override. The second omits light and requires relighting.
- The v2 coverage in `compatibility.rs` uses synthetic payloads with all combinations of optional sections.
