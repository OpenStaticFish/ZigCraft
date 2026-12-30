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
The backend owns the actual buffers. Atmospheric effects and the renderer
can read the snapshot concurrently without advancing it.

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
