# Lighting reference scenes

The fixed light fixture uses world seed `12345`, a frozen sun, named camera
poses and the shadow-test generator. Each capture is made on frame 60 in a
fresh process.

| Scene | Feature to inspect |
| --- | --- |
| `noon` | Direct light and shadow placement |
| `low-sun` | Long, shallow shadows and transitions between cascades |
| `cave-entrance` | Skylight near the surface |
| `sealed-cave` | Leakage into an enclosed volume |
| `rgb-emitter` | Colored block light |
| `foliage-cutout` | Alpha-tested depth and shadow coverage |
| `water` | Water surface, projection and transparency |
| `cross-chunk-corridor` | Light propagation and mesh seams |

The seven channels are final output (0), raw shadow factor (1), cascade
index (2), caster coverage (3), RGB block light (9), raw skylight (12) and
raw vertex AO (13). Magenta coverage marks samples outside the cascade.

## Capture and compare

Run from the development shell. Use separate directories so a new capture
cannot replace its own reference.

```sh
cargo xtask capture --output screenshots/noon.png --validation -- \
  --scene noon --debug-shader 1 --screenshot-frame 60
cargo xtask capture --matrix lighting --output screenshots/reference --validation
cargo xtask capture --matrix lighting --output screenshots/candidate --validation \
  --reference screenshots/reference
cargo xtask diff screenshots/reference/noon-0.png screenshots/candidate/noon-0.png \
  --image screenshots/noon-difference.png
```

The comparator decodes both sRGB images to linear RGB. Per channel, the mean
absolute error must be at most 1/255 and the maximum absolute error at most
3/255. The JSON values use units of 1/255. A failed scene is recorded in
`comparison.json` with the other results before the matrix command fails.
Difference images amplify the error tenfold.

For the archived Zig comparison, use the direct shadow reference set.
The offscreen `--legacy-lighting` option selects the historical projection,
shading and direct shadow draws. Leave `ZIGCRAFT_ENABLE_SHADOW_MDI` unset.
Indirect draws compute the model-to-light transform on the GPU, which can
move individual shadow edge pixels in the low-sun fixture.

```sh
cargo xtask capture --release --matrix lighting --validation \
  --reference screenshots/reference-direct --output screenshots/legacy \
  -- --legacy-lighting
```

Keep a separate reference for normal gameplay with the corrected renderer.
The [original performance sample](benchmarks/lighting-phase0-high.json)
retains the draw and memory breaches observed at that time.
