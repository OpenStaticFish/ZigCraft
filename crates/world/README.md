# World runtime

`World` owns the live chunks of one session. Its public boundary consists of
voxel data, immutable CPU meshes, map pixels, light volumes and diagnostics.
The client owns input, presentation and all GPU resources. The world, mesh
and storage crates have no dependency on SDL or a graphics backend.

## Using a world

1. Construct a `WorldConfig` with the generator, seed and options. For a saved
   world, pass the selected directory and the generator and seed from its
   `Level`. The writer checks this identity and holds a lock for the session.
2. Call `World::new`, then `set_tiles` with the active atlas. If the player
   needs a collision surface before play, `load_square(center, radius)` waits
   for a small spawn area. After a high-altitude teleport, use
   `load_arrival(center, forward_xz)` to include a strip of terrain ahead
   of the viewer. Both calls use the normal workers and mesh validation.
3. Call `tick(center)` each frame with a `ChunkPos` from `zc-voxel`. It plans a
   disk around the player, accepts worker results, advances light propagation
   and submits new work without waiting for completion. Near chunks come
   first. Travel direction breaks distance ties. `set_paused(true)` in
   the chunk inspector defers travel and new generation and meshing jobs.
   Pending work, lighting and saves can finish. The ordinary pause menu
   freezes the simulation while continuing to stream terrain.
   Tests can use `settle(center)` to wait for the disk or
   `settle_loaded()` to finish the existing plan.
4. Consume `drain_meshes_budget(bytes)` on the rendering thread. One entry per
   coordinate carries either an immutable mesh or a removal. Removals are
   free. A single oversized upload can make progress with a nonzero budget.
   Stage consecutive entries with the same `upload_group` before publishing
   any of them. Recheck deferred items with `mesh_is_current`. On failure,
   call `retry_upload` in drain order starting with the first member of the
   failed group. Each item belongs to its originating session.
5. Use `flush()` for a checkpoint during play. Call `prepare_close()`
   before switching sessions. A successful close avoids another metadata
   update on drop. A failed window close keeps the world and the writer
   lock alive. Resolve the storage problem and close again to retry.
   Dropping an active world stops and joins map and terrain workers,
   attempts a final flush and logs any failure.

## Work and invalidation

Use `resident_block` when an operation requires loaded terrain. It returns
`None` until the containing column is available and `Some(BlockId::AIR)`
for empty cells in that column. The game uses this distinction for movement
and targeting. Recorded block checks also require a resident column.
The `get` and `block` helpers treat unknown terrain as air.

One owner mutates resident state. A per-world pool of 1–32 workers accepts
at most two outstanding jobs per worker, including unread completions.
Jobs pin their inputs with `Arc`. Edits use copy-on-write, so a worker sees a
consistent snapshot. This replaces the old shared mutable storage pool.
Travel cancels abandoned tickets, including those for coordinates the player
may revisit. Workers check cancellation between loading, generation and
lighting, and between mesh sections. An individual filesystem read, generator
call or section can still run to completion.

Each mesh job records the center and four horizontal neighbors, including
missing neighbors. A changed residency, block revision, light revision or
atlas invalidates the result. A 16-bit mask tracks dirty 16³ sections.
Edits at a boundary invalidate both touching sections or chunks. Arrival
and eviction invalidate neighboring meshes. The CPU mesher greedily merges
compatible faces and emits the registered crosses, planes, wall attachments,
slabs and stairs. It copies clean ranges from the previous mesh into three
contiguous vertex lists. A replacement uploads the whole chunk. The packed
32-byte vertex format is shared with the renderer. The legacy experimental
GPU mesher is outside this runtime.

`lighting::initialize` derives local sunlight and emissions on every load.
Saved light can include a source in a neighbor that has since changed or
left the resident set. Seam exchange and a deduplicated cell queue propagate
both increases and decreases. The default frame budget is 8,192 cells and
eight worker results. `lighting::seed_generation` is the compatibility path
for checking the original generator's initial lighting independently.

## Memory and persistence

The default 1 GiB budget estimates resident CPU storage. `stats().bytes`
counts block and light arrays, an 8 KiB allowance per chunk for supporting
data, retained mesh capacities and sparse transient edits. Continents adds
2 KiB of weather data per chunk and counts cached atlas plans. Streaming
reclaims those plans before reducing terrain distance. Worker snapshots,
queues, temporary allocations, map images, allocator overhead and GPU memory
can raise total process usage above this estimate.

The requested disk radius can exceed 64 chunks. The planner first bounds
the search by the square root of the chunk capacity and then finds the
largest disk that fits before allocating any targets. It uses average
resident mesh size or 4,096 vertices for a cold start. The arrival strip
uses the same budgeted radius. Under
pressure the runtime reduces the active radius and retains that limit until
the distance setting changes. Check `stats().active_distance` and
`budget_limited`. Explicit spawn squares keep their requested size. If the
center cannot fit, the caller receives `Capacity` or `Unsaved`.

Without a save directory, sparse overrides survive eviction for this session.
Restoring a block to its generated value removes the override. With a
directory, `zc-world-store` serializes up to 16 outstanding snapshots on one
writer. It saves dirty chunks on eviction and every 60 seconds. A successful
acknowledgement clears only the matching revision. A failed write retains
the dirty chunk for retry. The warning count survives reopening until
`acknowledge_save_failures` succeeds.

The reader distinguishes an absent slot from damaged data. It validates
region extents, compressed lengths, chunk coordinates and checksums.
Writes replace a complete region using a synced temporary file beside the
destination. This trades extra disk traffic for atomic replacement. A flush
waits for lighting and all dirty snapshots before updating metadata. Each
file has its own commit point.

## Import and recovery

The catalog only reads metadata while listing worlds. Opening a world checks
that the updated `level.dat` will fit the original 4 KiB limit. Renaming or
successfully playing a legacy world converts its metadata on the first write.
Both the original menu format and the original save manager format get a
byte-for-byte `level.dat.legacy` beside the active file. A failed spawn load
leaves that metadata alone.

Region versioning applies to individual chunk records. Replacing a version 2
record first creates a copy of its entire region, for example
`regions/r.-1.1.mca.legacy`. Existing version 3 records use the same format
in both games and need no backup. A backup is synced before the active file
is replaced. A retry can reuse a matching backup. A conflicting backup, a
symbolic link or a missing active file beside a backup stops the operation.

To recover, close the game and copy the **entire world directory** to a safe
location outside the save library. In a second working copy, keep the damaged
file under another name and copy the matching `.legacy` file to its original
name, removing only that suffix. Open the working copy with `--save-dir` and
verify the seed, spawn and affected terrain before returning it to use.
Restoring a region rolls back every chunk in its 32 × 32 area to the time
of that region's first upgrade. These per-file copies can have different
dates. Deleting a world removes its local backups too.

Keep separate copies for the two executables. The original save manager
rewrites `level.dat` on exit and drops fields it does not recognize, including
the library name. If its new metadata differs from `level.dat.legacy`, Rust
reports a conflicting backup and leaves both files untouched. To import
that later session, work in a fresh copy of the entire world. Archive the
older `level.dat.legacy` outside that copy, retain the current `level.dat`
in place and launch the copy with `--save-dir`. Rust can now save a second
original metadata file before upgrading. Recheck the name, seed, spawn
and edited blocks. Keep the earlier backup until recovery is complete.

## Maps and diagnostics

Call `request_map(view)` and `poll_map()` while visible, then `cancel_map()`
on close. One lazy worker keeps a single pending request and a single
completed image. View changes supersede old work. Surface edits wait for the
current render to finish so streaming cannot starve the map. Only the
immutable surface columns are pinned. Unloaded areas use generator samples.

`write_lpv_grid` extracts occupancy and emitters into reusable CPU buffers.
Cache them by volume placement, dimensions and `geometry_revision()`.
`chunk_state`, `debug_light` and `boundary_report` support live inspection.
`diagnose_region` scans only resident chunks. Set
`ZIGCRAFT_DIAGNOSE_REGION=-1,-1,1,1` to log each accepted mesh revision in
that inclusive rectangle of chunk coordinates. The client joins the
read-only `stream_targets` list to the rendered scene for a separate
[camera visibility report](../../docs/commands.md#environment-compatibility).

Run the local CPU suites with
`devenv shell --profile unit -- cargo test -p zc-world -p zc-world-store -p zc-meshing`.
They cover legacy binary fixtures, packed shape geometry, section and region
seams, interrupted saves, paused shutdown, rapid travel, map replacement and
memory pressure.
