# Simulation and game rules

`zc-game` owns a player's session, inventory, actors and environment. Its
production dependencies are Rust libraries. It can run in a test without
a window, an adapter, a world generator or a filesystem.

## Advancing one frame

[Play](../client/src/play.rs) adapts a streaming world to the
[Terrain](src/lib.rs) trait. `Terrain` exposes a block read, a fallible edit
and an optional column climate. A read returns `None` while a column is
unavailable. Missing terrain holds a moving player or actor at the loaded
boundary and stops targeting through gaps between resident chunks.
A successful edit is the point at which game rules can
charge an item or issue an effect. The world remains responsible for light,
mesh and save revisions on both sides of a seam.

1. Convert device input to [commands and held controls](../client/src/bindings.rs).
   Queue a command for a button edge. Supply a held control every frame.
2. Call `Session::advance` with elapsed seconds. It runs at most eight
   1/60-second ticks. Commands and pointer deltas accumulate across short
   frames and are consumed once. When a menu or focus change interrupts
   play, call `release_input` to discard pending controls.
3. Each tick applies movement modes, resolves player collisions, updates
   the target, then executes slots, inventory and edit commands in order.
   Successful edits refresh the ray for the next command. Actors step
   before the [environment](../environment/README.md) advances. With dynamic
   weather enabled the game samples climate after movement on the first tick
   in a new column, including each step during catch-up.
4. Consume `drain_events` once after advancing. The host uses edit events
   for positional sound. Read `Session::eye` to interpolate between player
   positions. [Scene](../client/src/scene.rs) extracts camera, actor and
   cloud draws without giving the renderer mutable access to the session.

For a new interaction, add a `Command` in [the game](src/lib.rs), a binding
in the client and a case in the tick stage that owns the decision. A rule
that needs more information about the terrain can use a narrow query on
`Terrain`. Test the rule with the in-memory [Ground](src/tests.rs) fixture
before adding an on-screen recording. Gameplay events carry data. Device
handles belong to the layer consuming them.

## Dynamic entities

[Actors](src/actors.rs) stores a `hecs::World`. Systems query only the
components they need. An entity with a transform and an appearance is
visible. Adding a body enables collisions, acceleration and gravity.

```rust
use glam::Vec3;
use zc_game::actors::{Actors, Appearance, Body, Transform};
use zc_voxel::BlockId;

let mut actors = Actors::default();
let entity = actors.0.spawn((
    Transform::at(Vec3::new(12.0, 67.5, 8.5)),
    Body::default(),
    Appearance::from(BlockId::STONE),
));
assert!(actors.0.contains(entity));
```

`Transform::center` is the center of the mesh and collision box.
The player's position is at the feet. Body size and visual scale
are independent. A hidden appearance can still have an active body.
Visual materials use the same block IDs as the inventory.

[Snapshot](src/actors/snapshot.rs) is a versioned, serializable checkpoint
for replays of the built-in components. A checkpoint retains live entity
generations, including sparse IDs and empty entities. Restoration validates
every row and replaces the actor world as a unit. Discard references to the
previous world on restore. Handles are opaque to game code. Their encoding
is specific to the snapshot schema. Extending a snapshot requires recording
the component, validating it, restoring it and adding a round-trip test.
Unknown components cause capture to fail explicitly.

The legacy world format stores terrain and metadata. Actor checkpoints
belong to simulation tools and are independent of those saves. Opening a
world starts a new player session with the standard inventory. Both modes
allow unlimited placement, as in the original game.

## Local checks

```sh
devenv shell -- cargo test --locked -p zc-game
timeout 300s devenv shell --profile graphics -- cargo xtask graphics actors
timeout 300s devenv shell --profile graphics -- cargo xtask replay --validation
```

The [actor recording](../../tests/replays/actors.json) covers gravity,
ground contact, appearance tint and hiding. The
[edit recording](../../tests/replays/saved-edit.json) crosses a chunk
boundary. A [second process](../../tests/replays/reopen-edit.json) verifies
the stored edit and its rendered result.
