# Block ID Capacity Policy

Issue: [#621](https://github.com/OpenStaticFish/Craftination/issues/621), part of [#616](https://github.com/OpenStaticFish/Craftination/issues/616).

## Current Capacity

[BlockId](../../crates/voxel/src/block.rs) wraps a single `u8`. The catalog
defines 79 concrete IDs from 0 through 78. The remaining 177 byte values
round-trip losslessly through the storage codec and use fallback definitions
until registered. Existing numeric IDs must stay stable.

## Policy

Keep block IDs as `u8` in the near term. This keeps chunk storage compact and avoids adding palette/remapping complexity before the project needs it.

Revisit a `u16` block ID representation with a palette/remapping layer when the concrete block catalog approaches roughly 200 entries. At that point, open or update a follow-up issue to define the migration order, save compatibility requirements, chunk storage layout, serialization changes, and rendering/meshing impacts before adding large block families that would risk exhausting the `u8` space.

No block ID widening, palette storage, or remapping layer is needed for the current 79/256 catalog.
