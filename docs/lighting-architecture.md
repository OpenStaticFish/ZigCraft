# Lighting architecture

Craftination stores skylight and RGB block light in `zc_voxel::PackedLight`.
The gameplay clock, atmospheric scattering and weather live in
[zc-environment](../crates/environment/README.md). Moving the sun changes
the appearance of skylight in the shader without relighting voxel storage.

## From a block edit to a frame

1. A world worker initializes direct light and emissions on load. It rebuilds
   lighting even for a saved chunk, since a source across the boundary may
   have moved since the last save.
2. The owner in [zc-world](../crates/world/README.md) updates the edited sun
   column. Changed cells and mismatched edges enter a deduplicated queue.
   Each step considers six neighbors and intrinsic light, so removal and
   eviction can darken previously lit blocks. The queue has a per-tick budget.
3. The mesher samples immutable chunks and their neighbors. Packed terrain
   vertices carry sky, RGB, face orientation and ambient occlusion. Results
   from obsolete snapshots are discarded. The render thread uploads the
   replacement before retiring its predecessor. Compute meshing is an
   independent experimental probe.
4. The client extracts direct sunlight, atmospheric color, fog and the
   cloud transform from one environment snapshot. For LPV it also obtains
   occupancy and emitters from resident blocks. Clouds have a dedicated
   layer and the packed light alpha marker expected by the terrain shader.
5. The [renderer](../crates/renderer/README.md) fits four shadow cascades
   and schedules the enabled passes. Terrain combines direct light and
   shadows with sky fill, material maps, block light and optional effects.
   The [shader module](../assets/shaders/README.md) checks the shared
   shadow layout at build time.

For a regression in propagation, test the light value in a small CPU world
first. For a rendering issue, capture the raw channel and final output from
the same [reference scene](lighting-phase0-baselines.md). Check the
[benchmark matrix](benchmarks/README.md) after changing cascade selection,
filtering, resolution, mesh density or material sampling.

## Shadow diagnostics

Enable the developer inspector and aim at a block within reach. F6 toggles
the [receiver probe](../crates/renderer/src/camera/probe.rs). It projects
the hit point from the current camera, shows the preferred cascade and
any fallback, and reports the UV, depth, texel and light-space shift. The
kernel margin excludes samples at the edge of a depth image. Compare
these coordinates with the cascade shown by U and K. The probe computes
coordinates on the CPU. Use the shadow-factor channel to inspect the
actual filtered visibility from the GPU.

## Light propagation volume

The light propagation volume (LPV) adds indirect light around the camera.
One [settings definition](../crates/client/src/settings.rs) drives both
menus, the inspector and imports of saved preferences.

| Quality | Grid | Propagation passes | Frames between updates |
| --- | --- | --- | --- |
| Fast | 16³ | 2 | 8 |
| Balanced | 32³ | 3 | 6 |
| Quality | 64³ | 5 | 3 |

Changing an individual parameter can produce a custom profile. The Rust
settings file retains these values on reload. When importing an original
settings file, the saved quality index takes precedence because the old
game derived all three parameters while rendering. F11 shows the CPU
occupancy and emitter inputs for a horizontal slice.
