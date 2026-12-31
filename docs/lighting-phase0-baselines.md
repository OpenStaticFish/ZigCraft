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
In the separate seam diagnostic (4), blue marks **nominal overlap** from the
split distances. It remains visible with blending disabled or when the next
filter footprint does not fit. Use channel 1 for the applied shadow factor.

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

## Grazing-light regression (#1043)

The [comparison](shaders/shadow-comparison.jpg) shows `7b8e499a` on the left
and receiver-plane comparisons on the right. Rows are default Overworld spawn
(`--auto-world normal --seed 12345 --settle --no-hud`, default clock and weather),
low-sun beauty, low-sun shadow factor and foliage shadow factor. All use
1920×1080, frame 60, RX 5700 XT (RADV NAVI10). The low-sun fixture looks from
feet (0, 68, 18), yaw 90°, pitch −8°, phase 0.3. Its **single** depth sample
and disabled blending isolate stripes from cascade blending. The open ground
beyond the long shadow should be black in channel 1.

The [split sequence](shaders/shadow-splits.png) uses the Vulkan test
`grazing_receiver_stays_clear_and_caster_survives_split_crossings`. Each pair
of rows is before/after for one successive split. Read left to right in
pairs (clear, caster added), at −0.75, −0.25, 0 and +0.25 overlap widths
from the split. These are center crops of 320×180 indirect draws with four
filtered samples, blending on and fixed light (3, 0, 1) normalized. The clear
receiver must stay black as the camera backs away along +Z. The test also
runs direct draws and checks shadows off. Run `cargo xtask graphics integration`
to include the stepped contact, cutout, offscreen caster and save/reload checks.

The [Overworld flight](shaders/shadow-flight.jpg) shows checkpoints 0, 2 and 5.
Rows: original shadow factor, corrected factor, cascade index and corrected
beauty. At default settings on seed 12345 the camera starts at feet (0, 85, 0),
yaw 0°, pitch −30°, then flies forward for 60 simulation ticks. The replay
advances from noon and freezes at day fraction 0.7 before movement. Watch the
tree crowns pass from blue to green: the broad false shading on open ground
is gone while the narrow shadows still extend from their bases. Fine cutout
edges still vary with distance. Repeat with channels 0, 1 and 2 in separate
output directories:

```sh
timeout 240s devenv shell --profile graphics -- cargo run --locked -p craftination -- \
  --skip-present --defaults --data-dir "$(mktemp -d)" --validation --no-audio \
  --auto-world normal --seed 12345 --replay tests/replays/shadow-flight.json \
  --replay-output screenshots/flight-factor --debug-shader 1
```
