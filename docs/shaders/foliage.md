# Leaf cutouts

Left: `21aadc9d`. Right: #1053. Both columns use the same camera and
native-pixel crops. The stills and loops are compressed for review.

![A spruce trunk in the default Overworld](foliage-forest.jpg)

## Spruce trunk, corner and top

![Spruce in front of the trunk, across a corner and from above](foliage-spruce.jpg)

The old spruce tile contained a single large chevron pattern. The mesher
restarted the same UV phase at block boundaries, so a second face behind
the first could repeat the gaps. The side streaks were most obvious at
grazing angles where a screen pixel crossed many level-zero alpha texels.

The new tiles use small, overlapping sprays with open spaces between
them. A continuous projection folds the pattern over adjacent faces.
Each block advances the pattern, even on a merged quad. This keeps the
voxel outline, the existing face shading and biome tint, and the bark
behind the holes. Identical leaf blocks already shared a shell; mixed
species now skip their internal sheet too. No extra geometry is needed.

## Other species

Default, birch, acacia, jungle and mangrove, from top to bottom.

![Five other foliage materials against sky, bark and earth](foliage-species.jpg)

Custom packs can override each species. If a leaf image fails to decode,
the loader tries the remaining names in the pack before using the default
leaves. For OpenGL normal maps, red follows increasing U at constant V;
green points up the image. The terrain and camera-depth passes use the
same axes, including where the projection mirrors on an opposite face.

## Shadows and grazing angles

![Shadow diagnostic and a grazing view of the canopy](foliage-shadows.jpg)

The same cutout test runs in terrain, camera depth and shadows, using
each projection's footprint. It keeps the close point mask, transitions
between nearest mip texels under minification, and stops at 8×8 to keep
gaps open. Sparse packs keep point coverage. At distance, color comes
from the alpha-weighted tile mip or the visible sample if the mip loses
coverage. Low still uses point color and the same binary silhouette.
The source tiles cover 65–73% of each face. For spruce, box averaging
the mask and applying the 0.55 cutoff at 32, 16 and 8 pixels gives
61%, 66% and 67% coverage respectively, versus 65% at native size.

## Motion

![Traversing the canopy](foliage-through.webp)

![Distant pan](foliage-pan.webp)

## Capture setup

Offscreen release, 1280×720, fresh defaults, default pack, two workers,
render distance 5, day fraction 0.5 (0.39 for shadow diagnostics),
wind (0, 0), coverage 0.48 and zero ticks per replay step.

The trunk fixture was temporary in both builds. In the test generator
(seed 12345), place a wood column at `(42 + 6i, 20)` from Y=64 through
70. Surround it with a 3×3 ring of leaves at Y=66, 68 and 69 for species
`i = 0…5` in the order above, starting with spruce. Behind the columns,
put dirt at Z=25 from Y=64 through 68 where `40 ≤ X < 76` and `X % 6 < 3`.
The following positions are feet, with X relative to the first column
for the other species. Angles are yaw and pitch in degrees.

| View | Feet | Angles |
| --- | --- | --- |
| Front | 42.5, 66.1, 15.3 | 90, 0 |
| Side | 45.5, 66.2, 17.1 | 135, −6 |
| Top | 43.33, 69, 17.6 | 105, −39 |
| Edge | 44.1, 65.35, 17.6 | 94, 5 |
| Shadow (channel 1) | 42.5, 67, 14 | 90, −33 |
| Through, frames 0–23 | 43.57, 66.5, 15.8 + 0.27 × frame | 93, −7 |

## Forest frame cost

The Overworld shots use the normal generator, seed 9876. Pan from yaw
90° by 0.15° per frame. Capture 24 frames, then repeat for 72 frames
without readback. These are the last 60 completed GPU timestamps on a
Radeon RX 5700 XT (RADV), 4× MSAA, FXAA, 64-pixel tiles, 16-tap limit.
The dense route starts directly beside a spruce. The higher route sees
several rows of trees through the fog.

| Feet and pitch | Median GPU ms, before → after | p95 GPU ms, before → after |
| --- | --- | --- |
| −440, 75, 968; −6° | 2.835 → 2.865 | 2.947 → 2.952 |
| −440, 80, 963; −13° | 3.467 → 3.461 | 3.522 → 3.493 |

These local timings include the whole frame. The extra mask samples
use existing mip levels; they do not require a second draw or a new
texture. The filtered silhouette trades subpixel gaps for larger openings.
