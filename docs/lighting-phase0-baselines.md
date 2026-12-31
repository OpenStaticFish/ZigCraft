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

## Surface response (#1051)

Use the [surface matrix](../tests/replays/surface-light.json) for the actual
game settings. Unlike `--scene`, this keeps the requested preset's effects.
The first six frames share a camera. The others move under the tree, inside
the cave mouth and into sealed rooms with and without glowstone. The
[edit sequence](../tests/replays/surface-edits.json) uses ordinary placement,
movement and break inputs in the test corridor. It checks both mesh handles
on each edit. Compare `before.png` to `removed.png` and `closed.png` at the
same pose. Both recordings settle the world before drawing.

```sh
timeout 180s devenv shell --profile graphics -- cargo run --locked --release -p craftination -- \
  --skip-present --defaults --no-audio --validation --data-dir "$(mktemp -d)" \
  --auto-world test --seed 12345 --width 1280 --height 720 --render-distance 6 \
  --replay tests/replays/surface-light.json --replay-output screenshots/surface
```

Repeat with `--preset low` or a different `--debug-shader` in a fresh output
directory. Channels 7 (direct), 8 (sky), 14 (LPV) and 16 (block) isolate
the actual RGB terms before fog, without false colors or a clamp at 1.
They still pass through the normal display transform. Channel 9 shows the
packed block-light input; 15 shows screen-space visibility before combining
it with vertex AO. Expect black in 14 and full visibility in 15 with both
effects off. To isolate the optional passes, use a temporary assets copy
with a preset containing `{"name":"effects","lpv_enabled":true,"ssao_enabled":true}`
appended to `config/presets.json`, then pass `--assets <copy> --preset effects`.

### Matched captures

[Before and after](shaders/surface-light.jpg) compares `21aadc9d` (left)
with the revised surface response (right). Release, RX 5700 XT (RADV NAVI10),
seed 12345, 1280×720, radius 6, 70° FOV, default pack, stock exposure 1,
AgX, no HUD. The first two rows use `--auto-world normal`: settled spawn at
frame 60 and a noon replay at feet (78.5, 66, 7.5), yaw 90°, pitch −8°.
The other rows use the test replay above. Low has no shadow maps, LPV or
SSAO; the last row checks the cave entrance with just voxel lighting and sun.

These are mean display-linear Rec.709 luminances decoded from the original
PNGs. Rectangles are half-open `(left, top)–(right, bottom)` in pixels.

| Scene and patch | Before | After |
| --- | ---: | ---: |
| Noon grass (120,550)–(600,700) | 0.266 | 0.242 |
| Noon under leaves (910,520)–(1100,690) | 0.258 | 0.103 |
| Sunset, same grass | 0.190 | 0.058 |
| Overcast, same grass | 0.266 | 0.134 |
| Night, same grass | 0.112 | 0.018 |
| Cave floor (450,610)–(810,710) | 0.056 | 0.031 |
| Outside cave (555,365)–(727,416) | 0.280 | 0.259 |
| Floor near glowstone (525,550)–(670,685) | 0.167 | 0.123 |

The white default environment was contributing unit irradiance while the
sun went through two divisions by π. Full shadow removed only 20% of that
weak key. The issue was low contrast before tone mapping, not white clipping.
Inverting the stock AgX curve on the two noon patches gives approximate
scene-linear means of 0.229/0.219 before and 0.204/0.083 after (8-bit
quantization and FXAA limit precision). As coverage increases through
0.42, 0.60, 0.70 and 0.82, the grass now reads 0.242, 0.217, 0.165 and
0.134 instead of staying constant.

[Channel comparison](shaders/surface-channels.jpg): final with both effects,
direct and sky at defaults, block fill with both effects, absolute linear RGB
difference between LPV-only and default multiplied by 32, then SSAO visibility.
LPV alone in channel 14 falls below the display toe in the emitter scene;
its contribution to the lit image is measurable (mean absolute luminance
delta 0.000407). SSAO alone changes the cave entrance by 0.000248. The
sealed room is black in all four effect combinations.

In the [moving edit sequence](shaders/surface-edits.jpg), six ticks separate
successive positions across x=16. Both sides rebuilt by the next settled
checkpoint. Removal and roof closure each restored the original image exactly
at default settings and with LPV + SSAO. This checks settled frames, not
wall-clock streaming latency. A separate fixed-camera cost check repeated
the first noon step without readback for 121 frames, validation off. After
discarding the first 20 of 119 GPU timings, median/p95 were 1.608/1.624 ms
before and 1.579/1.597 ms after. Treat this as a local regression check.

### Live streaming regression

`cargo xtask graphics integration --release` runs the settled edits on Low
and the [live recording](../tests/replays/surface-live.json) on Medium with
LPV enabled alongside SSAO, at 960×540, radius 2. A `live` step advances
the simulation and streams with the interactive 16 MiB upload budget once
per rendered tick. With
`capture_ticks` the runner also saves frames 1–29 of each glowstone and
roof edit. The integration check tracks two 24×24 patches on opposite
sides of x=16. It rejects reversals or overshoot above 0.005 in linear
luminance and allows at most one tick between the two halfway crossings.
Intermediate readbacks retire with the normal Vulkan frame slots. The
runner collects the last outstanding receipts at the checkpoint and
encodes PNGs in tick order. Frame copies still cost time: this checks
publication order rather than gameplay latency.
Each edit has 30 frames to replace both meshes; the result must still
match the same view four ticks later. The movement samples `near`,
`stride1` through `stride5` and `east` are consecutive
frames. The outdoor sequence holds noon and advances cloud drift by one
block every ten ticks while increasing coverage.

The initial Lavapipe run showed glowstone removal at ticks 8 and 2 on
opposite sides. Changes to a shared block or light sample link the
visible meshes on either side, including when the source is inside a
chunk. The upload queue reserves room for the group when it fits in a
frame. Both old meshes stay visible until all replacements upload. If
one fails, the renderer discards staged handles and retries the group.
Larger groups retain the per-mesh fallback. Deterministic tests hold
back a worker for emitters at x=14 and x=15 and force repeated failures
on the second GPU upload.

With deferred readback, both patches crossed together for placement,
removal, roof opening and closure: ticks 2, 3, 2 and 2 on release RADV
and 3, 8, 6 and 3 on debug Lavapipe with one world worker. All four
images matched exactly at ticks 30 and 34 on each driver. On RADV,
linear luminance stayed within 0.1744–0.1752 during the crossing and
fell from 0.280 to 0.224 as clouds gathered.

In the [original Medium captures](shaders/surface-live.webp), both sides changed at
tick 2 in all four edits. The two floor patches rose from 0.008/0.010 to
0.156/0.185 on placement. Opening the roof raised the two ceiling samples
from 0.004/0.0001 to 0.621/0.025. All four views matched pixel for pixel
at frames 30 and 34. Full-frame linear luminance stayed between 0.1742
and 0.1752 through the crossing, including the drop from 13 to 8 resident
meshes and recovery to 13. The integration check allows a change of 0.01
per frame and requires the outdoor sequence to darken at each checkpoint
(0.282, 0.271, 0.243, 0.225 here). Repeating with the optional LPV + SSAO
preset above gave 0.1549–0.1560 across the seam and identical pixels at
frames 30 and 34 of each edit. During removal the two sides darkened on
ticks 2 and 3 in that run. These captures include the solar-body
integration from `67c79cd6` and predate the new foliage masks in `05e5c4bf`.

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
