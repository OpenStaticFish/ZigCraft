# World sampling comparison

Left: `dev` at `b1e53b6b`. Right: the same build with #1044. Each pair
shows native-pixel crops, not a resized frame. The stills show a close wall,
oblique ground and a distant treeline, in that order. The two-second loops
show a slow pan. Images are compressed for review; measurements used the
original captures and separate frames without readback.

## 1280 × 720

![720p stills before and after](clarity-720.jpg)

![720p pan before and after](clarity-pan-720.webp)

## 1920 × 1080

![1080p stills before and after](clarity-1080.jpg)

![1080p pan before and after](clarity-pan-1080.webp)

## Reproduction

Use the release binary offscreen, default pack and fresh settings, two workers
and render distance 5. Both builds used 4× MSAA, FXAA, full scene scale,
64-pixel tiles and seven allocated mip levels. The old sampler selected only
level zero. The new sampler uses up to 16 taps for minification. All steps use
zero ticks, day fraction 0.5, zero wind and coverage 0.48.

| View | Generator, seed | Feet | Yaw, pitch (degrees) |
| --- | --- | --- | --- |
| Wall | test, 12345 | 6.9, 64, 10 | 0, 0 |
| Ground | test, 12345 | 10, 64, 14 | −75, −18 |
| Trees | normal, 9876 | 8, 84, 8 | 90, −12 |
| Pan | normal, 12345 | 8, 83, 8 | −90 + 0.12 × frame, −8 |

On a Radeon RX 5700 XT (RADV), capture pan frames 0–23, then replay frames
0–59 without captures. Median GPU time over the last 48 completed samples
rose from 1.368 to 1.798 ms at 720p and from 1.968 to 2.727 ms at 1080p.
Texture allocation increased by 5,636,096 bytes at both sizes. Non-opaque
packs need an alpha-weighted copy of the diffuse atlas so filtered cutouts
ignore hidden RGB while fluids and icons retain the straight source colors.
This cost scales with tile area. Low uses point sampling and 1× MSAA.
