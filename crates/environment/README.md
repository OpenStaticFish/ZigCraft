# Time, weather and clouds

`zc-environment` is a CPU library. It depends on math and serialization.
The game can advance it without a renderer or a loaded world. A new effect
can consume a snapshot without acquiring a world lock or a GPU handle.

| Module | State and responsibility |
| --- | --- |
| [clock](src/clock.rs) | Day fraction, cycle speed and sun freeze |
| [weather](src/weather.rs) | Climate and profile inputs, deterministic wind, cloud coverage, visibility and sunlight |
| [atmosphere](src/atmosphere.rs) | Sun direction and radiance, sky colors and fog at a given time and weather |
| [clouds](src/clouds.rs) | Spatial noise, occupancy, exposed faces and a moving mesh origin |
| [Environment](src/lib.rs) | Fixed-step clock and weather integration, elapsed time and accumulated drift |

## Integration

The session calls `Environment::advance` at 60 Hz. A paused session stops
simulation. Freezing the sun leaves weather and wind running. Hiding clouds
is a drawing choice and leaves their position consistent when enabled again.
The default profile keeps coverage at 0.42 and wind at (0, −2) blocks per
second in X and Z. Select **Dynamic weather** in the settings or start with
`--dynamic-weather` for variation with world seed, time and local climate.

The [game](../game/src/lib.rs) requests temperature and humidity after
movement on each new column. The [client](../client/src/play.rs) supplies
generator values even if the terrain is still streaming. The dynamic
profile blends seeded samples across 90-second intervals, then uses the
climate to adjust weather.
The integrator accumulates wind in double precision. Setting a new speed
changes future displacement without teleporting the field.

The client samples the environment once for a frame. `CloudField::update`
translates a cell-relative model between grid crossings. The field caches
the density grid and the coverage interval that leaves occupancy unchanged.
Rebuild quads and upload them only when the visible geometry changes.
The renderer fades each cell over 14/255 of coverage. A shared wall belongs
to the denser cell until the neighboring cell is opaque. Cloud vertices
use the RGB block-light bytes for the two thresholds and a metadata flag;
the high byte still marks clouds. Draw tint carries current coverage and
inverse field distance, so fractional weather changes need no new vertices.
The fade ends inside the nearest possible field edge even just before a
cell crossing. Atmospheric effects and the renderer can read the snapshot
concurrently without advancing it.

Cloud fragments sample the retained terrain and entity depth before blending.
For a cloud behind a surface, reverse-Z depth locates the occluder on
the cloud ray. Its horizontal stream fade scales cloud opacity before
conversion to optical thickness. Nearby surfaces still block rear clouds.
The nearest water depth at each coverage sample separates two optical-thickness
accumulators, composited before and after water. Both retain scene MSAA
coverage and use thickness-weighted color within each layer. As water
fades, the front resolve shifts overlapping cloud colors toward their
combined thickness ratio while preserving both opacities. Fully faded
water gives the same result as a dry view. Without sample
shading, enabling clouds and water together selects one scene sample so
both depths are evaluated at the same position. With water disabled,
masked instances reconstruct cloud depth and the ray at Vulkan standard
2× or 4× sample positions. Unknown layouts use one sample. The
sampled attachment limits apply only with clouds enabled; otherwise
the scene uses attachment-only MSAA limits. Dry views need only one
accumulator. Water depth and the rear accumulator are allocated on first
joint use and retained while clouds are enabled. Switching clouds off
retires both frame slots before releasing cached framebuffers and cloud
images. If optional images do not fit, the backend retries after
retiring an overlapping generation
when present, then skips only the failed configuration until the next
target generation. Dry views can still allocate or reuse the front layer
after a water split fails. Both user settings are preserved.
Volume boundaries each carry half the thickness and fade within three
blocks of the eye, so the far boundary remains visible during flight
through a cloud. Flat clouds are two-sided. The opaque shadow maps
exclude clouds because they cannot represent partial coverage.

The sky and distant terrain share the directional gradient and
forward scattering in `atmosphere.glsl` and the same jittered volumetric
integration in `sky_volume.glsl`. Under TAA, the surface determines the
fade weight, but the atmosphere uses the unjittered sky ray and terrain
velocity fades to zero with the surface. At and below the horizon they
converge on the snapshot's linear horizon RGB, independent of the local
fog color used for intermediate haze. The star filter expands
to neighboring cells when the projected footprint crosses cell margins.
The clear-sky fraction travels in the zenith's fourth component.
[`solarBody`](../../assets/shaders/vulkan/solar_body.glsl) intersects the
unjittered view ray with a sphere one unit along the light direction. Its
six-degree angular diameter is independent of position and clip planes.
The near-hit normal controls emissive limb darkening and surface detail.
`sky_background.glsl` supplies weather-attenuated sunlight once; surrounding
glow remains in `atmosphere.glsl`.
The stream fade blends in this same background, including sun, moon and
stars, so nearby ridges occlude the discs and fully faded ones do not.
Water fades its opacity instead, exposing the already composited sky,
terrain and rear clouds without painting over them a second time.
The [water shader](../../assets/shaders/vulkan/water_reflection.glsl)
reflects the unjittered camera ray around the surface normal. It evaluates
`atmosphere` and `solarBody` once with the current sky and weather. The
planar pass supplies opaque hits over that background, not a second sun.
It clips submerged terrain and clears alpha to zero for misses. Low skips
the planar pass. See [reflection comparisons and timing](../../docs/shaders/water-reflection.md).

## Extension and verification

For a new gameplay effect, derive an intensity in `weather`, expose it on
`Weather` and consume it during the simulation tick. Put visual geometry
and its caching in a separate module, and send it to the renderer through
the client. Test seed stability, clamp behavior, pause and visibility
independently.

```sh
cargo test --locked -p zc-environment -p zc-game
cargo xtask graphics weather --output screenshots/weather
```

The [weather recording](../../tests/replays/weather.json) freezes the sun,
moves the clouds, hides and restores them, reverses the wind, clears the
sky and enables the dynamic profile. Its checks use both simulation values
and rendered pixels.

The [sky recording](../../tests/replays/sky.json) uses `time` to set the
day fraction before a step without resetting weather. It includes camera
angles in degrees, a sunset sequence, and a moving front at frozen noon.
For a fixed comparison run this from the workspace in a graphics shell
with an empty data directory, then repeat with `--preset low`:

```sh
timeout 200s target/release/craftination --skip-present --defaults --no-audio \
  --no-hud --validation --data-dir "$(mktemp -d)" --auto-world normal \
  --seed 12345 --width 960 --height 540 --replay tests/replays/sky.json \
  --replay-output screenshots/sky
```

Set `RUST_LOG=info,craftination::replay=debug` for retired GPU frame and
pass timings. Use repeated steps without captures or validation for cost
comparisons; PNG readback adds frame work.

[Sky comparison sheet](../../docs/sky-comparison.webp) — columns are
default before/after, then low before/after, against `7b8e499a` with the
same replay controls. Rows: noon horizon, zenith, flight, dawn, dusk,
moon, night flight, overcast and overcast flight. Low starts without
clouds; the replay explicitly enables flat clouds for the weather front.

The [solar replay](../../tests/replays/solar.json) looks into the noon sun
from below and above the clouds, then follows it behind a ridge. Use the
same command with `--width 1280 --height 720 --replay tests/replays/solar.json`
and `--replay-output screenshots/solar`. The [comparison sheet](../../docs/shaders/solar-comparison.webp)
uses `21aadc9d` as the baseline. The bloom crop enables `bloom_enabled`
at the default intensity of 0.5. The [ridge sequence](../../docs/shaders/solar-ridge.webp)
shows the center of frames `ridge-00` through `ridge-28` at native resolution.
