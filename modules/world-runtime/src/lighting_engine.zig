//! Authoritative lighting propagation across the loaded chunk graph.

const std = @import("std");
const world_core = @import("world-core");
const Chunk = world_core.Chunk;
const PackedLight = world_core.PackedLight;
const CHUNK_SIZE_X = world_core.CHUNK_SIZE_X;
const CHUNK_SIZE_Y = world_core.CHUNK_SIZE_Y;
const CHUNK_SIZE_Z = world_core.CHUNK_SIZE_Z;
const MAX_LIGHT = world_core.MAX_LIGHT;
const block_registry = world_core.block_registry;
const ChunkKey = world_core.ChunkKey;
const ChunkStorage = @import("world-meshing").ChunkStorage;

pub const RelightMeshes = struct {
    // A 3x3 rebuild plus its twelve exterior face neighbors.
    keys: [21]ChunkKey = undefined,
    count: usize = 0,

    pub fn items(self: *const RelightMeshes) []const ChunkKey {
        return self.keys[0..self.count];
    }

    fn add(self: *RelightMeshes, key: ChunkKey) void {
        for (self.items()) |existing| {
            if (existing.x == key.x and existing.z == key.z) return;
        }
        self.keys[self.count] = key;
        self.count += 1;
    }
};

const Arrival = struct {
    chunk: *Chunk,
    token: u32,
    rebuild_neighbors: bool = false,

    fn owns(self: Arrival, chunk: *const Chunk) bool {
        return self.chunk == chunk and chunk.state == .generating and chunk.job_token == self.token;
    }
};

const LightingRevision = struct {
    residency_id: u64,
    content: u64,
    light: u64,
    valid: bool,

    fn of(chunk: *const Chunk) LightingRevision {
        return .{
            .residency_id = chunk.residency_id,
            .content = chunk.content_revision.load(.acquire),
            .light = chunk.light_revision.load(.acquire),
            .valid = chunk.lighting_valid,
        };
    }
};

/// A queued opening borrows no neighbor pointers. Compare the same reachable
/// slots at execution, including absent chunks and replaced chunk lifetimes.
pub const RemovalInputs = struct {
    slots: [9]?LightingRevision = .{null} ** 9,

    pub fn captureLocked(storage: *ChunkStorage, cx: i32, cz: i32, local_x: u32, local_z: u32) RemovalInputs {
        const xs = editReach(local_x, CHUNK_SIZE_X);
        const zs = editReach(local_z, CHUNK_SIZE_Z);
        var inputs: RemovalInputs = .{};
        var dz = zs.min;
        while (dz <= zs.max) : (dz += 1) {
            var dx = xs.min;
            while (dx <= xs.max) : (dx += 1) {
                const chunk = lightingChunkLocked(storage, .{ .x = cx + dx, .z = cz + dz }, null) orelse continue;
                inputs.slots[@intCast((dz + 1) * 3 + dx + 1)] = LightingRevision.of(chunk);
            }
        }
        return inputs;
    }
};

/// Record the target slots and the exterior faces actually probed.
/// An empty probe matters too: a newly published source can change the result.
const RelightInputs = struct {
    const Kind = enum { target, boundary };
    const Entry = struct { key: ChunkKey, kind: Kind, revision: ?LightingRevision };
    const target_count = 9;
    entries: [target_count + target_count * CHUNK_INTERFACES.len]Entry = undefined,
    count: usize = 0,

    fn record(self: *RelightInputs, key: ChunkKey, kind: Kind, chunk: ?*Chunk) void {
        self.entries[self.count] = .{ .key = key, .kind = kind, .revision = if (chunk) |c| LightingRevision.of(c) else null };
        self.count += 1;
    }

    fn matchesLocked(self: *const RelightInputs, storage: *ChunkStorage, arrival: ?Arrival) bool {
        for (self.entries[0..self.count]) |entry| {
            const live = switch (entry.kind) {
                .target => lightingChunkLocked(storage, entry.key, arrival),
                .boundary => boundarySourceLocked(storage, entry.key, null),
            };
            const current: ?LightingRevision = if (live) |chunk| LightingRevision.of(chunk) else null;
            if (!std.meta.eql(entry.revision, current)) return false;
        }
        return true;
    }
};

pub const Eviction = struct {
    chunk: *Chunk,
    inputs: Inputs = undefined,
    scratch: []Chunk = &.{},
    changed: std.StaticBitSet(9) = .initEmpty(),
    meshes: RelightMeshes = .{},

    const input_width = 5;
    const center_index = (input_width * input_width) / 2;
    const Inputs = [input_width * input_width]?LightingRevision;

    // Includes the rebuild window and the incoming light at its exterior.
    // Comparing local lifetimes/revisions lets unrelated streaming continue.
    pub fn captureInputsLocked(self: *const Eviction, storage: *ChunkStorage) Inputs {
        var inputs = [_]?LightingRevision{null} ** (input_width * input_width);
        for (&inputs, 0..) |*input, i| {
            const x = std.math.add(i32, self.chunk.chunk_x, @as(i32, @intCast(i % input_width)) - 2) catch continue;
            const z = std.math.add(i32, self.chunk.chunk_z, @as(i32, @intCast(i / input_width)) - 2) catch continue;
            const chunk = lightingChunkLocked(storage, .{ .x = x, .z = z }, null) orelse continue;
            input.* = LightingRevision.of(chunk);
        }
        return inputs;
    }

    fn hasSurvivor(self: *const Eviction, key: ChunkKey) bool {
        const x: usize = @intCast(key.x - self.chunk.chunk_x + 2);
        const z: usize = @intCast(key.z - self.chunk.chunk_z + 2);
        const i = z * input_width + x;
        return i != center_index and self.inputs[i] != null;
    }

    pub fn canCommitLocked(self: *const Eviction, storage: *ChunkStorage) bool {
        return canClaimEviction(self.chunk, 1) and std.meta.eql(self.inputs, self.captureInputsLocked(storage));
    }

    /// The frame thread already checked the current view and owns both locks.
    pub fn publishLocked(self: *const Eviction, storage: *ChunkStorage) void {
        self.chunk.state = .unloading;
        for (self.scratch, 0..) |*updated, i| {
            const chunk = &storage.chunks.get(.{ .x = updated.chunk_x, .z = updated.chunk_z }).?.chunk;
            chunk.lighting_valid = true;
            if (self.changed.isSet(i)) {
                @memcpy(&chunk.light, &updated.light);
                chunk.markLightChanged();
            }
        }
        for (self.meshes.items()) |key| storage.chunks.get(key).?.chunk.dirty = true;
    }
};

pub fn canClaimEviction(chunk: *const Chunk, owned_pins: u32) bool {
    return switch (chunk.state) {
        .generating, .meshing, .uploading, .unloading => false,
        else => chunk.pin_count.load(.acquire) == owned_pins and !chunk.relight_pending,
    };
}

/// Rebuilds local lighting for saved chunks and propagates runtime edits.
pub const WorldLightingEngine = struct {
    storage: *ChunkStorage,
    allocator: std.mem.Allocator,

    pub fn init(storage: *ChunkStorage, allocator: std.mem.Allocator) WorldLightingEngine {
        return .{ .storage = storage, .allocator = allocator };
    }

    /// Called with both locks held, before the edited blocks can be saved.
    pub fn beginBlockEditLocked(storage: *ChunkStorage, cx: i32, cz: i32, local_x: u32, local_z: u32) void {
        setEditWindowPendingLocked(storage, cx, cz, editReach(local_x, CHUNK_SIZE_X), editReach(local_z, CHUNK_SIZE_Z), true);
    }

    /// The generation worker holds lighting_mutex through publication. Saved
    /// light can refer to sources edited while this chunk was absent, so rebuild
    /// it and its neighbors from blocks before exposing it as boundary input.
    pub fn reconcileChunkArrivalLocked(self: *WorldLightingEngine, arriving: *Chunk, token: u32) !?RelightMeshes {
        var meshes: RelightMeshes = .{};
        const arrival = Arrival{ .chunk = arriving, .token = token, .rebuild_neighbors = !arriving.lighting_valid };
        if (!try self.relightWithSnapshot(arriving.chunk_x, arriving.chunk_z, arrival, &meshes)) return null;
        return meshes;
    }

    /// Fresh chunks start with current local lighting and only need to
    /// exchange light across their seams before publication.
    pub fn reconcileFreshArrivalLocked(self: *WorldLightingEngine, arriving: *Chunk, token: u32) !?RelightMeshes {
        const cx = arriving.chunk_x;
        const cz = arriving.chunk_z;
        var component = ComponentChunks.init(self.allocator);
        defer component.deinit();
        defer {
            var chunks = component.valueIterator();
            while (chunks.next()) |chunk| chunk.*.unpin();
        }
        if (!try self.pinLoadedArea(&component, cx, cz, -1, 1, -1, 1, .{ .chunk = arriving, .token = token }, true, null)) return null;

        var sky_queue: std.ArrayListUnmanaged(SkyNode) = .empty;
        defer sky_queue.deinit(self.allocator);
        var rgb_queue: std.ArrayListUnmanaged(RgbNode) = .empty;
        defer rgb_queue.deinit(self.allocator);
        errdefer rollbackIncrementalLight(sky_queue.items, rgb_queue.items);
        try seedResidentSeams(&component, arriving, self.allocator, &sky_queue, &rgb_queue);
        try spreadSkylight(&component, self.allocator, &sky_queue);
        try spreadBlockLight(&component, self.allocator, &rgb_queue);
        inheritPendingEdits(arriving, &component);
        var meshes: RelightMeshes = .{};
        if (sky_queue.items.len != 0 or rgb_queue.items.len != 0) {
            self.publishIncrementalLighting(.arrival, cx, cz, sky_queue.items, rgb_queue.items, &meshes);
        }
        return meshes;
    }

    fn relightWithSnapshot(self: *WorldLightingEngine, cx: i32, cz: i32, arrival: ?Arrival, meshes: *RelightMeshes) !bool {
        return self.relightArea(cx, cz, arrival, meshes, true, null) catch |err| switch (err) {
            // A competing relight/edit/publication won the race. Retry once
            // under the lock so continuous mutations cannot starve a rebuild.
            error.RelightInputsChanged => self.relightArea(cx, cz, arrival, meshes, false, null),
            else => err,
        };
    }

    /// Prepare private light data only. No resident state changes until the
    /// frame thread accepts this result, even when no rebuild is necessary.
    pub fn stageEvictionLocked(self: *WorldLightingEngine, eviction: *Eviction, budget: *usize) !bool {
        const source = eviction.chunk;
        if (eviction.inputs[Eviction.center_index] == null or !self.hasSurvivingLightContribution(source)) return true;
        if (budget.* == 0) return false;
        budget.* -= 1;
        return self.relightArea(source.chunk_x, source.chunk_z, null, &eviction.meshes, true, eviction);
    }

    fn hasSurvivingLightContribution(self: *WorldLightingEngine, source: *const Chunk) bool {
        for (CHUNK_INTERFACES) |edge| {
            self.storage.chunks_mutex.lockShared();
            const neighbor = self.storage.pinMeshNeighborLocked(.{ .x = source.chunk_x + edge.dx, .z = source.chunk_z + edge.dz });
            self.storage.chunks_mutex.unlockShared();
            if (neighbor) |chunk| {
                defer @constCast(chunk).unpin();
                if (faceCanSupplyLight(source, chunk, edge.face)) return true;
            }
        }
        return false;
    }

    pub fn recomputeArea(self: *WorldLightingEngine, center_cx: i32, center_cz: i32, local_x: u32, local_z: u32) !void {
        var meshes: RelightMeshes = .{};
        try self.recomputeAreaWithMeshes(center_cx, center_cz, local_x, local_z, &meshes);
    }

    pub fn recomputeAreaWithMeshes(self: *WorldLightingEngine, center_cx: i32, center_cz: i32, local_x: u32, local_z: u32, meshes: *RelightMeshes) !void {
        self.storage.lighting_mutex.lock();
        defer self.storage.lighting_mutex.unlock();

        _ = local_x;
        _ = local_z;
        // Every horizontal step costs at least one level, even if the edit
        // changes direct sunlight down its entire column. The neighboring
        // chunks are a full chunk wide, so exterior light cannot depend on
        // this edit and is safe to seed back into the reset window.
        comptime std.debug.assert(MAX_LIGHT <= @min(CHUNK_SIZE_X, CHUNK_SIZE_Z));
        _ = try self.relightWithSnapshot(center_cx, center_cz, null, meshes);
    }

    pub fn afterBlockRemoval(self: *WorldLightingEngine, center_cx: i32, center_cz: i32, local_x: u32, local_y: u32, local_z: u32, inputs: RemovalInputs, meshes: *RelightMeshes) !void {
        self.storage.lighting_mutex.lock();
        defer self.storage.lighting_mutex.unlock();

        // Another job may already have lit the opening without reaching
        // this edit's whole window. An additive pass would stop at that light.
        self.storage.chunks_mutex.lockShared();
        const current = RemovalInputs.captureLocked(self.storage, center_cx, center_cz, local_x, local_z);
        self.storage.chunks_mutex.unlockShared();
        if (!std.meta.eql(inputs, current)) {
            _ = try self.relightWithSnapshot(center_cx, center_cz, null, meshes);
            return;
        }

        const dx = editReach(local_x, CHUNK_SIZE_X);
        const dz = editReach(local_z, CHUNK_SIZE_Z);

        var component = ComponentChunks.init(self.allocator);
        defer component.deinit();
        defer {
            var chunks = component.valueIterator();
            while (chunks.next()) |chunk| chunk.*.unpin();
        }

        if (!try self.pinLoadedArea(&component, center_cx, center_cz, dx.min, dx.max, dz.min, dz.max, null, true, null)) return;

        var sky_queue = std.ArrayListUnmanaged(SkyNode).empty;
        defer sky_queue.deinit(self.allocator);
        var rgb_queue = std.ArrayListUnmanaged(RgbNode).empty;
        defer rgb_queue.deinit(self.allocator);
        errdefer rollbackIncrementalLight(sky_queue.items, rgb_queue.items);

        try seedSunlightColumn(&component, self.allocator, &sky_queue, center_cx, center_cz, local_x, local_z);
        try seedLightFromNeighbors(&component, self.allocator, &sky_queue, &rgb_queue, center_cx, center_cz, local_x, local_y, local_z);
        try spreadSkylight(&component, self.allocator, &sky_queue);
        try spreadBlockLight(&component, self.allocator, &rgb_queue);
        self.publishIncrementalLighting(.edit, center_cx, center_cz, sky_queue.items, rgb_queue.items, meshes);
    }

    fn publishIncrementalLighting(self: *WorldLightingEngine, cause: enum { edit, arrival }, center_cx: i32, center_cz: i32, sky: []const SkyNode, rgb: []const RgbNode, meshes: *RelightMeshes) void {
        // Chunk dimensions exceed the propagation reach, so writes are
        // limited to the 3x3 window even when its mesh dependencies are not.
        var changes = [_]IncrementalChange{.{}} ** 9;
        inline for (.{ sky, rgb }) |nodes| {
            for (nodes) |node| {
                const dx: usize = @intCast(node.chunk.chunk_x - center_cx + 1);
                const dz: usize = @intCast(node.chunk.chunk_z - center_cz + 1);
                const change = &changes[dz * 3 + dx];
                change.chunk = node.chunk;
                change.faces.west = change.faces.west or node.x == 0;
                change.faces.east = change.faces.east or node.x == CHUNK_SIZE_X - 1;
                change.faces.north = change.faces.north or node.z == 0;
                change.faces.south = change.faces.south or node.z == CHUNK_SIZE_Z - 1;
            }
        }
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();
        if (cause == .edit) {
            // Newly published neighbors can conservatively inherit the edit
            // even outside its reach. The successful pass covers those too.
            const neighborhood = ChunkRange{ .min = -1, .max = 1 };
            setEditWindowPendingLocked(self.storage, center_cx, center_cz, neighborhood, neighborhood, false);
        }
        for (changes) |change| {
            const chunk = change.chunk orelse continue;
            chunk.dirty = true;
            chunk.markLightChanged();
            meshes.add(.{ .x = chunk.chunk_x, .z = chunk.chunk_z });
            inline for (CHUNK_INTERFACES) |edge| {
                if (@field(change.faces, @tagName(edge.face))) {
                    const key = ChunkKey{ .x = chunk.chunk_x + edge.dx, .z = chunk.chunk_z + edge.dz };
                    if (self.storage.chunks.get(key)) |neighbor| {
                        if (canPinForLighting(&neighbor.chunk, null)) {
                            neighbor.chunk.dirty = true;
                            meshes.add(key);
                        }
                    }
                }
            }
        }
    }

    fn relightArea(self: *WorldLightingEngine, center_cx: i32, center_cz: i32, arriving: ?Arrival, meshes: *RelightMeshes, allow_concurrent_readers: bool, eviction: ?*Eviction) !bool {
        var component = ComponentChunks.init(self.allocator);
        defer component.deinit();
        defer {
            var chunks = component.valueIterator();
            while (chunks.next()) |chunk| chunk.*.unpin();
        }

        var snapshot: RelightInputs = .{};
        const inputs: ?*RelightInputs = if (allow_concurrent_readers and eviction == null) &snapshot else null;
        if (!try self.pinLoadedArea(&component, center_cx, center_cz, -1, 1, -1, 1, arriving, eviction == null, inputs)) return false;

        // Propagation can allocate. Keep the completed lighting (and its
        // revision) intact until both passes have succeeded.
        var staged = ComponentChunks.init(self.allocator);
        defer staged.deinit();
        try staged.ensureTotalCapacity(component.count());
        const scratch = try self.allocator.alloc(Chunk, component.count());
        var transferred = false;
        defer if (!transferred) self.allocator.free(scratch);
        var entries = component.iterator();
        const local_arrival = if (arriving) |arrival| !arrival.rebuild_neighbors else false;
        var index: usize = 0;
        while (entries.next()) |entry| : (index += 1) {
            const source = entry.value_ptr.*;
            const target = &scratch[index];
            target.* = Chunk.init(source.chunk_x, source.chunk_z);
            @memcpy(&target.blocks, &source.blocks);
            if (local_arrival and source != arriving.?.chunk) {
                @memcpy(&target.light, &source.light);
                target.lighting_valid = source.lighting_valid;
            }
            staged.putAssumeCapacity(entry.key_ptr.*, target);
        }

        var sky_queue = std.ArrayListUnmanaged(SkyNode).empty;
        defer sky_queue.deinit(self.allocator);
        var rgb_queue = std.ArrayListUnmanaged(RgbNode).empty;
        defer rgb_queue.deinit(self.allocator);

        // Snapshot incoming light under the same lock as the block copies.
        // Apply it only after direct sunlight is initialized in scratch.
        const boundaries = try self.allocator.alloc(BoundaryFace, if (local_arrival) 0 else staged.count() * CHUNK_INTERFACES.len);
        defer self.allocator.free(boundaries);
        const excluded = if (eviction) |departing| departing.chunk else null;
        const faces = if (local_arrival) boundaries else self.captureRelightBoundary(&staged, boundaries, excluded, inputs);
        defer for (faces) |face| face.source.unpin();
        {
            if (allow_concurrent_readers) self.storage.lighting_mutex.unlock();
            defer if (allow_concurrent_readers) self.storage.lighting_mutex.lock();
            if (local_arrival) {
                // A current-format save may contain stale incoming light;
                // discard it only in the arriving chunk. Resident fields
                // already reflect the sources in their own loaded blocks.
                const center = staged.get(.{ .x = center_cx, .z = center_cz }).?;
                seedChunkSunlight(center);
                try seedChunkBlockLight(center, self.allocator, &rgb_queue);
                const no_neighbors = ComponentChunks.init(self.allocator);
                try seedDiffuseChunkSkylight(&no_neighbors, center, self.allocator, &sky_queue);
                try seedResidentSeams(&staged, center, self.allocator, &sky_queue, &rgb_queue);
            } else {
                for (scratch) |*chunk| {
                    seedChunkSunlight(chunk);
                    try seedChunkBlockLight(chunk, self.allocator, &rgb_queue);
                }
                for (faces) |*face| try face.seed(self.allocator, &sky_queue, &rgb_queue);
                try seedDiffuseSkylight(&staged, self.allocator, &sky_queue);
            }
            try spreadSkylight(&staged, self.allocator, &sky_queue);
            try spreadBlockLight(&staged, self.allocator, &rgb_queue);
        }

        if (eviction) |plan| {
            self.storage.chunks_mutex.lockShared();
            const current = plan.canCommitLocked(self.storage);
            self.storage.chunks_mutex.unlockShared();
            if (!current) return error.RelightInputsChanged;
            // Compute face changes here. The frame only validates revisions,
            // copies changed lighting, and marks the affected meshes dirty.
            for (scratch, 0..) |*updated, i| {
                const key = ChunkKey{ .x = updated.chunk_x, .z = updated.chunk_z };
                const chunk = component.get(key).?;
                if (std.mem.eql(PackedLight, &chunk.light, &updated.light)) continue;
                plan.changed.set(i);
                meshes.add(key);
                self.collectChangedFaces(chunk, updated, meshes, plan);
            }
            plan.scratch = scratch;
            transferred = true;
            return true;
        }
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();
        if (arriving) |arrival| {
            const current = self.storage.chunks.get(.{ .x = center_cx, .z = center_cz }) orelse return false;
            if (!arrival.owns(&current.chunk)) return false;
        }
        if (inputs) |captured| {
            if (!captured.matchesLocked(self.storage, arriving)) return error.RelightInputsChanged;
        }
        if (arriving) |arrival| inheritPendingEdits(arrival.chunk, &component);
        entries = component.iterator();
        while (entries.next()) |entry| {
            const chunk = entry.value_ptr.*;
            const updated = staged.get(entry.key_ptr.*).?;
            const was_valid = chunk.lighting_valid;
            if (!local_arrival or chunk == arriving.?.chunk) chunk.lighting_valid = true;
            // A full rebuild covers all outstanding edits originating at its
            // center, including later edits in the validated block snapshot.
            if (arriving == null) chunk.setLightEditPending(center_cx, center_cz, false);
            if (!was_valid and (arriving == null or chunk == arriving.?.chunk)) chunk.modified = true;
            if (std.mem.eql(u8, std.mem.asBytes(&chunk.light), std.mem.asBytes(&updated.light))) {
                continue;
            }
            self.collectChangedFaces(chunk, updated, meshes, null);
            @memcpy(&chunk.light, &updated.light);
            chunk.dirty = true;
            if (arriving == null) chunk.modified = true;
            chunk.markLightChanged();
            meshes.add(entry.key_ptr.*);
        }
        for (meshes.items()) |key| {
            if (self.storage.chunks.get(key)) |data| data.chunk.dirty = true;
        }
        return true;
    }

    fn collectChangedFaces(self: *WorldLightingEngine, chunk: *Chunk, updated: *Chunk, meshes: *RelightMeshes, eviction: ?*const Eviction) void {
        for (CHUNK_INTERFACES) |edge| {
            const key = ChunkKey{ .x = chunk.chunk_x + edge.dx, .z = chunk.chunk_z + edge.dz };
            if (eviction) |plan| {
                if (!plan.hasSurvivor(key)) continue;
            } else {
                const neighbor = self.storage.chunks.get(key) orelse continue;
                if (!canPinForLighting(&neighbor.chunk, null)) continue;
            }
            if (faceLightChanged(chunk, updated, edge.face)) meshes.add(key);
        }
    }

    fn captureRelightBoundary(self: *WorldLightingEngine, component: *const ComponentChunks, faces: []BoundaryFace, excluded: ?*Chunk, inputs: ?*RelightInputs) []BoundaryFace {
        self.storage.chunks_mutex.lockShared();

        var count: usize = 0;
        var chunks = component.iterator();
        while (chunks.next()) |entry| {
            for (CHUNK_INTERFACES) |edge| {
                const key = ChunkKey{ .x = entry.key_ptr.x + edge.dx, .z = entry.key_ptr.z + edge.dz };
                if (component.contains(key)) continue;
                const source = boundarySourceLocked(self.storage, key, excluded);
                if (inputs) |captured| captured.record(key, .boundary, source);
                const chunk = source orelse continue;
                chunk.pin();
                faces[count] = .{ .target = entry.value_ptr.*, .source = chunk, .side = edge.face, .light = undefined };
                count += 1;
            }
        }
        self.storage.chunks_mutex.unlockShared();
        for (faces[0..count]) |*face| face.capture();
        return faces[0..count];
    }

    fn pinLoadedArea(self: *WorldLightingEngine, component: *ComponentChunks, center_cx: i32, center_cz: i32, min_dx: i32, max_dx: i32, min_dz: i32, max_dz: i32, arriving: ?Arrival, require_center: bool, inputs: ?*RelightInputs) !bool {
        self.storage.chunks_mutex.lockShared();
        defer self.storage.chunks_mutex.unlockShared();

        if (require_center) {
            const center = self.storage.chunks.get(.{ .x = center_cx, .z = center_cz }) orelse return false;
            if (arriving) |arrival| {
                if (!arrival.owns(&center.chunk)) return false;
            }
            if (!canPinForLighting(&center.chunk, arriving)) return false;
        }

        var dz = min_dz;
        while (dz <= max_dz) : (dz += 1) {
            var dx = min_dx;
            while (dx <= max_dx) : (dx += 1) {
                const key = ChunkKey{ .x = center_cx + dx, .z = center_cz + dz };
                if (!require_center and dx == 0 and dz == 0) continue;
                const source = lightingChunkLocked(self.storage, key, arriving);
                if (inputs) |captured| captured.record(key, .target, source);
                const chunk = source orelse continue;
                try component.put(key, chunk);
                chunk.pin();
            }
        }
        return component.count() != 0;
    }
};

fn lightingChunkLocked(storage: *ChunkStorage, key: ChunkKey, arriving: ?Arrival) ?*Chunk {
    const data = storage.chunks.get(key) orelse return null;
    return if (canPinForLighting(&data.chunk, arriving)) &data.chunk else null;
}

fn boundarySourceLocked(storage: *ChunkStorage, key: ChunkKey, excluded: ?*Chunk) ?*Chunk {
    const chunk = lightingChunkLocked(storage, key, null) orelse return null;
    return if (chunk != excluded and chunk.lighting_valid) chunk else null;
}

fn canPinForLighting(chunk: *const Chunk, arriving: ?Arrival) bool {
    // Test the synchronized lifecycle state before reading worker-owned data.
    if (chunk.state.isPublished()) return chunk.generated;
    const arrival = arriving orelse return false;
    if (!arrival.owns(chunk)) return false;
    return chunk.generated;
}

const ComponentChunks = std.AutoHashMap(ChunkKey, *Chunk);

const ChunkRange = struct { min: i32, max: i32 };

fn editReach(local: u32, chunk_size: i32) ChunkRange {
    const coord: i32 = @intCast(local);
    const reach = MAX_LIGHT - 1;
    return .{ .min = @divFloor(coord - reach, chunk_size), .max = @divFloor(coord + reach, chunk_size) };
}

fn setEditWindowPendingLocked(storage: *ChunkStorage, cx: i32, cz: i32, xs: ChunkRange, zs: ChunkRange, pending: bool) void {
    var dz = zs.min;
    while (dz <= zs.max) : (dz += 1) {
        var dx = xs.min;
        while (dx <= xs.max) : (dx += 1) {
            const data = storage.chunks.get(.{ .x = cx + dx, .z = cz + dz }) orelse continue;
            if (canPinForLighting(&data.chunk, null)) data.chunk.setLightEditPending(cx, cz, pending);
        }
    }
}

/// A worker-owned arrival wasn't resident when neighboring edits invalidated
/// their windows. Keep its save marker stale until those windows are repaired.
fn inheritPendingEdits(arriving: *Chunk, component: *const ComponentChunks) void {
    var chunks = component.valueIterator();
    while (chunks.next()) |ptr| {
        const origin = ptr.*;
        if (origin != arriving and origin.hasPendingOwnLightEdit()) {
            arriving.setLightEditPending(origin.chunk_x, origin.chunk_z, true);
        }
    }
}

const SkyNode = struct { chunk: *Chunk, x: u8, y: u16, z: u8, light: u4, previous: u4 };
const RgbNode = struct { chunk: *Chunk, x: u8, y: u16, z: u8, light: PackedLight, previous: PackedLight };
const LoadedStep = struct { cx: i32, cz: i32, x: u32, y: u32, z: u32, chunk: *Chunk };
const ChunkInterface = enum {
    west,
    east,
    north,
    south,

    fn opposite(self: ChunkInterface) ChunkInterface {
        return switch (self) {
            .west => .east,
            .east => .west,
            .north => .south,
            .south => .north,
        };
    }
};
const BoundaryFace = struct {
    target: *Chunk,
    source: *Chunk,
    side: ChunkInterface,
    light: [@max(CHUNK_SIZE_X, CHUNK_SIZE_Z) * CHUNK_SIZE_Y]PackedLight,

    fn capture(self: *BoundaryFace) void {
        for (0..faceWidth(self.side)) |h| {
            const x, const z = facePosition(self.side.opposite(), @intCast(h));
            for (0..CHUNK_SIZE_Y) |y| self.light[h * CHUNK_SIZE_Y + y] = self.source.getLight(x, @intCast(y), z);
        }
    }

    fn seed(self: *const BoundaryFace, allocator: std.mem.Allocator, sky: *std.ArrayListUnmanaged(SkyNode), rgb: *std.ArrayListUnmanaged(RgbNode)) !void {
        for (0..faceWidth(self.side)) |h| {
            const x, const z = facePosition(self.side, @intCast(h));
            for (0..CHUNK_SIZE_Y) |height| {
                const y: u32 = @intCast(height);
                const incoming = self.light[h * CHUNK_SIZE_Y + height];
                try propagateSkyInto(self.target, x, y, z, incoming.getSkyLight(), allocator, sky);
                try propagateRgbInto(self.target, x, y, z, incoming, allocator, rgb);
            }
        }
    }
};
const IncrementalChange = struct {
    chunk: ?*Chunk = null,
    faces: packed struct {
        west: bool = false,
        east: bool = false,
        north: bool = false,
        south: bool = false,
    } = .{},
};
const CHUNK_INTERFACES = [_]struct { dx: i32, dz: i32, face: ChunkInterface }{
    .{ .dx = -1, .dz = 0, .face = .west },
    .{ .dx = 1, .dz = 0, .face = .east },
    .{ .dx = 0, .dz = -1, .face = .north },
    .{ .dx = 0, .dz = 1, .face = .south },
};
const VOXEL_NEIGHBOR_OFFSETS = [_][3]i32{ .{ 1, 0, 0 }, .{ -1, 0, 0 }, .{ 0, 1, 0 }, .{ 0, -1, 0 }, .{ 0, 0, 1 }, .{ 0, 0, -1 } };

fn seedChunkSunlight(chunk: *Chunk) void {
    for (0..CHUNK_SIZE_Z) |z| {
        for (0..CHUNK_SIZE_X) |x| {
            var sky_light: u4 = MAX_LIGHT;
            var y: i32 = CHUNK_SIZE_Y - 1;
            while (y >= 0) : (y -= 1) {
                const uy: u32 = @intCast(y);
                const block = chunk.getBlock(@intCast(x), uy, @intCast(z));
                if (block_registry.getBlockDefinition(block).isOpaque()) break;
                chunk.setSkyLight(@intCast(x), uy, @intCast(z), @max(sky_light, chunk.getSkyLight(@intCast(x), uy, @intCast(z))));
                sky_light = block_registry.attenuateVerticalSkylight(sky_light, block);
            }
        }
    }
}

// Seed only improvements over the direct-sunlight field. Uniform open sky
// never enters the propagation queue.
fn seedDiffuseSkylight(component: *const ComponentChunks, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(SkyNode)) !void {
    var chunks = component.valueIterator();
    while (chunks.next()) |entry| try seedDiffuseChunkSkylight(component, entry.*, allocator, queue);
}

fn seedDiffuseChunkSkylight(component: *const ComponentChunks, chunk: *Chunk, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(SkyNode)) !void {
    for (0..CHUNK_SIZE_Y) |height| for (0..CHUNK_SIZE_Z) |depth| for (0..CHUNK_SIZE_X) |width| {
        const x: u8 = @intCast(width);
        const y: u16 = @intCast(height);
        const z: u8 = @intCast(depth);
        const current = chunk.getSkyLight(x, y, z);
        if (current >= MAX_LIGHT - 1) continue;
        const block = chunk.getBlock(x, y, z);
        if (block_registry.getBlockDefinition(block).isOpaque()) continue;
        var incoming = current;
        for (VOXEL_NEIGHBOR_OFFSETS) |offset| {
            const pos = stepLoadedPos(component, chunk, x, y, z, offset) orelse continue;
            incoming = @max(incoming, pos.chunk.getSkyLight(pos.x, pos.y, pos.z));
            if (incoming == MAX_LIGHT) break;
        }
        const next = incoming -| block_registry.lightAttenuation(block);
        if (next <= current) continue;
        try queue.append(allocator, skyNode(chunk, x, y, z, next));
        chunk.setSkyLight(x, y, z, next);
    };
}

fn seedChunkBlockLight(chunk: *Chunk, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(RgbNode)) !void {
    for (0..CHUNK_SIZE_Z) |z| for (0..CHUNK_SIZE_Y) |y| for (0..CHUNK_SIZE_X) |x| {
        const block = chunk.getBlock(@intCast(x), @intCast(y), @intCast(z));
        const emission = block_registry.getBlockDefinition(block).light_emission;
        if (emission[0] == 0 and emission[1] == 0 and emission[2] == 0) continue;
        const current = chunk.getLight(@intCast(x), @intCast(y), @intCast(z));
        chunk.setBlockLightRGB(
            @intCast(x),
            @intCast(y),
            @intCast(z),
            @max(emission[0], current.getBlockLightR()),
            @max(emission[1], current.getBlockLightG()),
            @max(emission[2], current.getBlockLightB()),
        );
        try queue.append(allocator, rgbNode(chunk, @intCast(x), @intCast(y), @intCast(z), chunk.getLight(@intCast(x), @intCast(y), @intCast(z))));
    };
}

fn faceWidth(interface: ChunkInterface) usize {
    return switch (interface) {
        .west, .east => CHUNK_SIZE_Z,
        .north, .south => CHUNK_SIZE_X,
    };
}

fn facePosition(interface: ChunkInterface, h: u32) [2]u32 {
    return switch (interface) {
        .west => .{ 0, h },
        .east => .{ CHUNK_SIZE_X - 1, h },
        .north => .{ h, 0 },
        .south => .{ h, CHUNK_SIZE_Z - 1 },
    };
}

fn faceCanSupplyLight(source: *const Chunk, target: *const Chunk, side: ChunkInterface) bool {
    for (0..faceWidth(side)) |horizontal| {
        const sx, const sz = facePosition(side, @intCast(horizontal));
        const tx, const tz = facePosition(side.opposite(), @intCast(horizontal));
        for (0..CHUNK_SIZE_Y) |height| {
            const y: u32 = @intCast(height);
            const block = target.getBlock(tx, y, tz);
            if (block_registry.getBlockDefinition(block).isOpaque()) continue;
            const outgoing = source.getLight(sx, y, sz);
            const current = target.getLight(tx, y, tz);
            if (canSupply(outgoing.getSkyLight() -| block_registry.lightAttenuation(block), current.getSkyLight()) or
                canSupply(outgoing.getBlockLightR() -| 1, current.getBlockLightR()) or
                canSupply(outgoing.getBlockLightG() -| 1, current.getBlockLightG()) or
                canSupply(outgoing.getBlockLightB() -| 1, current.getBlockLightB())) return true;
        }
    }
    return false;
}

fn canSupply(outgoing: u4, current: u4) bool {
    return current != 0 and outgoing >= current;
}

fn faceLightChanged(before: *const Chunk, after: *const Chunk, interface: ChunkInterface) bool {
    for (0..faceWidth(interface)) |horizontal| {
        const x, const z = facePosition(interface, @intCast(horizontal));
        for (0..CHUNK_SIZE_Y) |height| {
            const y: u32 = @intCast(height);
            if (@as(u16, @bitCast(before.getLight(x, y, z))) != @as(u16, @bitCast(after.getLight(x, y, z)))) return true;
        }
    }
    return false;
}

fn seedIncomingFace(center: *Chunk, neighbor: *const Chunk, interface: ChunkInterface, allocator: std.mem.Allocator, sky_queue: *std.ArrayListUnmanaged(SkyNode), rgb_queue: *std.ArrayListUnmanaged(RgbNode)) !void {
    const opposite = interface.opposite();
    for (0..faceWidth(interface)) |horizontal| {
        // Saved/player-placed emitters can sit above generated surface heights.
        const ax, const az = facePosition(interface, @intCast(horizontal));
        const bx, const bz = facePosition(opposite, @intCast(horizontal));
        for (0..CHUNK_SIZE_Y) |height| {
            const y: u32 = @intCast(height);
            const incoming = neighbor.getLight(bx, y, bz);
            try propagateSkyInto(center, ax, y, az, incoming.getSkyLight(), allocator, sky_queue);
            try propagateRgbInto(center, ax, y, az, incoming, allocator, rgb_queue);
        }
    }
}

fn seedResidentSeams(component: *const ComponentChunks, center: *Chunk, allocator: std.mem.Allocator, sky: *std.ArrayListUnmanaged(SkyNode), rgb: *std.ArrayListUnmanaged(RgbNode)) !void {
    for (CHUNK_INTERFACES) |edge| {
        const neighbor = component.get(.{ .x = center.chunk_x + edge.dx, .z = center.chunk_z + edge.dz }) orelse continue;
        if (neighbor.lighting_valid) try seedIncomingFace(center, neighbor, edge.face, allocator, sky, rgb);
        try seedIncomingFace(neighbor, center, edge.face.opposite(), allocator, sky, rgb);
    }
}

fn rollbackIncrementalLight(sky: []const SkyNode, rgb: []const RgbNode) void {
    var rgb_index = rgb.len;
    while (rgb_index > 0) {
        rgb_index -= 1;
        const node = rgb[rgb_index];
        node.chunk.setLight(node.x, node.y, node.z, node.previous);
    }
    var sky_index = sky.len;
    while (sky_index > 0) {
        sky_index -= 1;
        const node = sky[sky_index];
        node.chunk.setSkyLight(node.x, node.y, node.z, node.previous);
    }
}

fn skyNode(chunk: *Chunk, x: u32, y: u32, z: u32, light: u4) SkyNode {
    return .{ .chunk = chunk, .x = @intCast(x), .y = @intCast(y), .z = @intCast(z), .light = light, .previous = chunk.getSkyLight(x, y, z) };
}

fn rgbNode(chunk: *Chunk, x: u32, y: u32, z: u32, light: PackedLight) RgbNode {
    return .{ .chunk = chunk, .x = @intCast(x), .y = @intCast(y), .z = @intCast(z), .light = light, .previous = chunk.getLight(x, y, z) };
}

fn seedSunlightColumn(component: *const ComponentChunks, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(SkyNode), cx: i32, cz: i32, x: u32, z: u32) !void {
    const chunk = component.get(.{ .x = cx, .z = cz }) orelse return;
    var sunlit = true;
    var sky_light: u4 = MAX_LIGHT;
    var y: i32 = CHUNK_SIZE_Y - 1;
    while (y >= 0) : (y -= 1) {
        const uy: u32 = @intCast(y);
        const block = chunk.getBlock(x, uy, z);
        if (sunlit and block_registry.getBlockDefinition(block).isOpaque()) sunlit = false;
        if (!sunlit) continue;
        if (chunk.getSkyLight(x, uy, z) < sky_light) {
            try queue.append(allocator, skyNode(chunk, x, uy, z, sky_light));
            chunk.setSkyLight(x, uy, z, sky_light);
        }
        sky_light = block_registry.attenuateVerticalSkylight(sky_light, block);
    }
}

fn seedLightFromNeighbors(component: *const ComponentChunks, allocator: std.mem.Allocator, sky_queue: *std.ArrayListUnmanaged(SkyNode), block_queue: *std.ArrayListUnmanaged(RgbNode), cx: i32, cz: i32, x: u32, y: u32, z: u32) !void {
    const chunk = component.get(.{ .x = cx, .z = cz }) orelse return;
    if (block_registry.getBlockDefinition(chunk.getBlock(x, y, z)).isOpaque()) return;

    var best_sky = chunk.getSkyLight(x, y, z);
    var best_r = chunk.getLight(x, y, z).getBlockLightR();
    var best_g = chunk.getLight(x, y, z).getBlockLightG();
    var best_b = chunk.getLight(x, y, z).getBlockLightB();

    for (VOXEL_NEIGHBOR_OFFSETS) |offset| {
        const pos = stepLoadedPos(component, chunk, @intCast(x), @intCast(y), @intCast(z), offset) orelse continue;
        const light = pos.chunk.getLight(pos.x, pos.y, pos.z);
        best_sky = @max(best_sky, if (light.getSkyLight() > 1) light.getSkyLight() - 1 else 0);
        best_r = @max(best_r, if (light.getBlockLightR() > 1) light.getBlockLightR() - 1 else 0);
        best_g = @max(best_g, if (light.getBlockLightG() > 1) light.getBlockLightG() - 1 else 0);
        best_b = @max(best_b, if (light.getBlockLightB() > 1) light.getBlockLightB() - 1 else 0);
    }

    if (best_sky > chunk.getSkyLight(x, y, z)) {
        try sky_queue.append(allocator, skyNode(chunk, x, y, z, best_sky));
        chunk.setSkyLight(x, y, z, best_sky);
    }

    const current = chunk.getLight(x, y, z);
    if (best_r > current.getBlockLightR() or best_g > current.getBlockLightG() or best_b > current.getBlockLightB()) {
        var next = current;
        next.setBlockLightRGB(best_r, best_g, best_b);
        try block_queue.append(allocator, rgbNode(chunk, x, y, z, next));
        chunk.setLight(x, y, z, next);
    }
}

fn spreadSkylight(component: *const ComponentChunks, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(SkyNode)) !void {
    var head: usize = 0;
    while (head < queue.items.len) : (head += 1) {
        const node = queue.items[head];
        if (node.light <= 1) continue;
        for (VOXEL_NEIGHBOR_OFFSETS) |offset| {
            const pos = stepLoadedPos(component, node.chunk, node.x, node.y, node.z, offset) orelse continue;
            try propagateSkyInto(pos.chunk, pos.x, pos.y, pos.z, node.light, allocator, queue);
        }
    }
}

fn propagateSkyInto(chunk: *Chunk, x: u32, y: u32, z: u32, incoming: u4, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(SkyNode)) !void {
    const block = chunk.getBlock(x, y, z);
    if (block_registry.getBlockDefinition(block).isOpaque()) return;
    const sky = incoming -| block_registry.lightAttenuation(block);
    if (sky <= chunk.getSkyLight(x, y, z)) return;
    try queue.append(allocator, skyNode(chunk, x, y, z, sky));
    chunk.setSkyLight(x, y, z, sky);
}

fn spreadBlockLight(component: *const ComponentChunks, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(RgbNode)) !void {
    var head: usize = 0;
    while (head < queue.items.len) : (head += 1) {
        const node = queue.items[head];
        for (VOXEL_NEIGHBOR_OFFSETS) |offset| {
            const pos = stepLoadedPos(component, node.chunk, node.x, node.y, node.z, offset) orelse continue;
            try propagateRgbInto(pos.chunk, pos.x, pos.y, pos.z, node.light, allocator, queue);
        }
    }
}

fn propagateRgbInto(chunk: *Chunk, x: u32, y: u32, z: u32, incoming: PackedLight, allocator: std.mem.Allocator, queue: *std.ArrayListUnmanaged(RgbNode)) !void {
    if (block_registry.getBlockDefinition(chunk.getBlock(x, y, z)).isOpaque()) return;
    const current = chunk.getLight(x, y, z);
    const r = @max(incoming.getBlockLightR() -| 1, current.getBlockLightR());
    const g = @max(incoming.getBlockLightG() -| 1, current.getBlockLightG());
    const b = @max(incoming.getBlockLightB() -| 1, current.getBlockLightB());
    if (r == current.getBlockLightR() and g == current.getBlockLightG() and b == current.getBlockLightB()) return;
    var next = current;
    next.setBlockLightRGB(r, g, b);
    try queue.append(allocator, rgbNode(chunk, x, y, z, next));
    chunk.setLight(x, y, z, next);
}

fn stepLoadedPos(component: *const ComponentChunks, current_chunk: *Chunk, x: u8, y: u16, z: u8, offset: [3]i32) ?LoadedStep {
    var ncx = current_chunk.chunk_x;
    var ncz = current_chunk.chunk_z;
    var nx = @as(i32, x) + offset[0];
    const ny = @as(i32, y) + offset[1];
    var nz = @as(i32, z) + offset[2];
    if (ny < 0 or ny >= CHUNK_SIZE_Y) return null;
    if (nx < 0) {
        ncx -= 1;
        nx = CHUNK_SIZE_X - 1;
    } else if (nx >= CHUNK_SIZE_X) {
        ncx += 1;
        nx = 0;
    }
    if (nz < 0) {
        ncz -= 1;
        nz = CHUNK_SIZE_Z - 1;
    } else if (nz >= CHUNK_SIZE_Z) {
        ncz += 1;
        nz = 0;
    }
    const chunk = if (ncx == current_chunk.chunk_x and ncz == current_chunk.chunk_z)
        current_chunk
    else
        component.get(.{ .x = ncx, .z = ncz }) orelse return null;
    return .{ .cx = ncx, .cz = ncz, .x = @intCast(nx), .y = @intCast(ny), .z = @intCast(nz), .chunk = chunk };
}

test "WorldLightingEngine propagates RGB light through loaded chunk boundaries" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const center = try storage.getOrCreate(0, 0);
    const east = try storage.getOrCreate(1, 0);
    center.chunk.generated = true;
    center.chunk.state = .generating;
    east.chunk.generated = true;
    east.chunk.state = .generated;
    center.chunk.setBlock(CHUNK_SIZE_X - 1, 200, 1, .torch);
    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    storage.lighting_mutex.lock();
    defer storage.lighting_mutex.unlock();
    try testing.expect((try lighting.reconcileChunkArrivalLocked(&center.chunk, center.chunk.job_token)) != null);
    try testing.expect(east.chunk.getLight(2, 200, 1).getBlockLightR() > 0);
}

test "WorldLightingEngine unchanged saved arrival preserves resident mesh revision" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const arriving = &(try storage.getOrCreate(0, 0)).chunk;
    const east = &(try storage.getOrCreate(1, 0)).chunk;
    for ([_]*Chunk{ arriving, east }) |chunk| {
        chunk.generated = true;
        chunk.state = .generated;
        chunk.fill(.stone);
    }
    arriving.setBlock(CHUNK_SIZE_X - 1, 4, 4, .torch);
    east.setBlock(0, 4, 4, .air);
    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, 0, 0);
    const before = east.getLight(0, 4, 4);
    try testing.expect(before.getBlockLightB() > 0);
    const revision = east.light_revision.load(.acquire);
    east.dirty = false;
    east.modified = false;
    arriving.state = .generating;

    storage.lighting_mutex.lock();
    defer storage.lighting_mutex.unlock();
    try testing.expect((try lighting.reconcileChunkArrivalLocked(arriving, arriving.job_token)) != null);
    try testing.expectEqual(before, east.getLight(0, 4, 4));
    try testing.expectEqual(revision, east.light_revision.load(.acquire));
    try testing.expect(!east.dirty and !east.modified and east.lighting_valid);
}

test "WorldLightingEngine relight snapshots retry local changes and ignore distant publications" {
    const testing = std.testing;
    const EditDuringPropagation = struct {
        storage: *ChunkStorage,
        change: union(enum) { seal: *Chunk, publish: *Chunk, remesh: *Chunk, light_face: *Chunk },
        exterior: *Chunk,
        edited: bool = false,
        exterior_pinned: bool = false,

        fn alloc(context: *anyopaque, len: usize, alignment: std.mem.Alignment, ret_addr: usize) ?[*]u8 {
            const self: *@This() = @ptrCast(@alignCast(context));
            if (!self.edited and self.storage.lighting_mutex.tryLock()) {
                self.exterior_pinned = self.exterior.isPinned();
                self.storage.chunks_mutex.lock();
                switch (self.change) {
                    .seal => |chunk| chunk.setBlock(0, 4, 4, .stone),
                    .remesh => |chunk| self.storage.renewJobTokenLocked(chunk),
                    .publish => |chunk| {
                        chunk.state = .generated;
                        self.storage.markMapSurfaceChanged();
                    },
                    .light_face => |chunk| {
                        chunk.setLight(0, 4, 4, PackedLight.init(0, 15));
                        chunk.markLightChanged();
                    },
                }
                self.edited = true;
                self.storage.chunks_mutex.unlock();
                self.storage.lighting_mutex.unlock();
            }
            return testing.allocator.rawAlloc(len, alignment, ret_addr);
        }

        fn free(_: *anyopaque, memory: []u8, alignment: std.mem.Alignment, ret_addr: usize) void {
            testing.allocator.rawFree(memory, alignment, ret_addr);
        }
    };
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const arriving = &(try storage.getOrCreate(0, 0)).chunk;
    const east = &(try storage.getOrCreate(1, 0)).chunk;
    const exterior = &(try storage.getOrCreate(2, 0)).chunk;
    exterior.fill(.stone);
    exterior.generated = true;
    exterior.state = .generated;
    exterior.lighting_valid = true;
    arriving.fill(.stone);
    arriving.setBlock(CHUNK_SIZE_X - 1, 4, 4, .torch);
    arriving.generated = true;
    arriving.state = .generating;
    east.fill(.stone);
    east.setBlock(0, 4, 4, .air);
    east.generated = true;
    east.state = .generated;
    const revision = east.light_revision.load(.acquire);
    var edit = EditDuringPropagation{ .storage = &storage, .change = .{ .seal = east }, .exterior = exterior };
    var lighting = WorldLightingEngine.init(&storage, .{ .ptr = &edit, .vtable = &.{
        .alloc = EditDuringPropagation.alloc,
        .resize = std.mem.Allocator.noResize,
        .remap = std.mem.Allocator.noRemap,
        .free = EditDuringPropagation.free,
    } });
    {
        storage.lighting_mutex.lock();
        defer storage.lighting_mutex.unlock();
        try testing.expect((try lighting.reconcileChunkArrivalLocked(arriving, arriving.job_token)) != null);
        arriving.state = .generated;
    }
    try testing.expect(edit.edited);
    try testing.expect(edit.exterior_pinned and !exterior.isPinned());
    try testing.expectEqual(@as(u4, 0), east.getBlockLight(0, 4, 4));
    try testing.expectEqual(revision, east.light_revision.load(.acquire));

    east.setBlock(0, 4, 4, .air);
    edit.edited = false;
    edit.exterior_pinned = false;
    try lighting.recomputeArea(0, 0, 0, 0);
    try testing.expect(edit.edited);
    try testing.expect(edit.exterior_pinned and !exterior.isPinned());
    try testing.expectEqual(@as(u4, 0), east.getBlockLight(0, 4, 4));
    try testing.expectEqual(revision, east.light_revision.load(.acquire));

    // Drive a single optimistic pass, without the retry wrapper, so a hidden
    // fallback to rebuilding under the writer cannot make this test pass.
    east.setBlock(0, 4, 4, .air);
    const publications = [_]ChunkKey{
        .{ .x = 40, .z = 8 }, // Unrelated to all sampled faces.
        .{ .x = -1, .z = 0 }, // Previously empty target.
        .{ .x = -2, .z = 0 }, // Previously empty face of the new west target.
    };
    for (publications, 0..) |key, i| {
        const chunk = &(try storage.getOrCreate(key.x, key.z)).chunk;
        chunk.generated = true;
        chunk.state = .generating;
        chunk.lighting_valid = true;
        edit.change = .{ .publish = chunk };
        edit.edited = false;
        var meshes: RelightMeshes = .{};
        storage.lighting_mutex.lock();
        defer storage.lighting_mutex.unlock();
        const pass = lighting.relightArea(0, 0, null, &meshes, true, null);
        if (i == 0) {
            try testing.expect(try pass);
            try testing.expect(east.getBlockLight(0, 4, 4) > 0);
        } else {
            try testing.expectError(error.RelightInputsChanged, pass);
            try testing.expectEqual(@as(usize, 0), meshes.count);
        }
        try testing.expect(edit.edited and !chunk.isPinned());
    }

    var meshes: RelightMeshes = .{};
    storage.lighting_mutex.lock();
    defer storage.lighting_mutex.unlock();
    edit.change = .{ .remesh = exterior };
    edit.edited = false;
    try testing.expect(try lighting.relightArea(0, 0, null, &meshes, true, null));
    try testing.expect(edit.edited and edit.exterior_pinned and !exterior.isPinned());

    meshes = .{};
    edit.change = .{ .light_face = exterior };
    edit.edited = false;
    try testing.expectError(error.RelightInputsChanged, lighting.relightArea(0, 0, null, &meshes, true, null));
    try testing.expect(edit.edited and !exterior.isPinned());
    try testing.expectEqual(@as(usize, 0), meshes.count);
}

test "queued lighting inputs distinguish a pooled replacement with the same revisions" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    // No mesh or GPU allocations. Recreate the neighbor at the same address.
    var vertices: @import("world-meshing").GlobalVertexAllocator = undefined;
    storage.chunks_mutex.lock();
    defer storage.chunks_mutex.unlock();
    const key = ChunkKey{ .x = 1, .z = 0 };
    const east = try storage.getOrCreateUnlocked(key);
    east.chunk.state = .generated;
    east.chunk.generated = true;
    const before = RemovalInputs.captureLocked(&storage, 0, 0, CHUNK_SIZE_X - 1, 4);
    try testing.expect(storage.removeUnlocked(key.x, key.z, &vertices));
    const replacement = try storage.getOrCreateUnlocked(key);
    try testing.expectEqual(east, replacement);
    replacement.chunk.state = .generated;
    replacement.chunk.generated = true;
    const after = RemovalInputs.captureLocked(&storage, 0, 0, CHUNK_SIZE_X - 1, 4);
    try testing.expect(!std.meta.eql(before, after));
}

test "WorldLightingEngine does not queue direct sunlight across uniform open sky" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var component = ComponentChunks.init(testing.allocator);
    defer component.deinit();
    for (0..3) |z| for (0..3) |x| {
        const key = ChunkKey{ .x = @intCast(x), .z = @intCast(z) };
        const data = try storage.getOrCreate(key.x, key.z);
        seedChunkSunlight(&data.chunk);
        try component.put(key, &data.chunk);
    };
    var queue: std.ArrayListUnmanaged(SkyNode) = .empty;
    defer queue.deinit(testing.allocator);
    try seedDiffuseSkylight(&component, testing.allocator, &queue);
    try testing.expectEqual(@as(usize, 0), queue.items.len);
    var chunks = component.valueIterator();
    while (chunks.next()) |chunk| {
        for (chunk.*.light) |light| try testing.expectEqual(@as(u4, MAX_LIGHT), light.getSkyLight());
    }
}

test "WorldLightingEngine full relight queues no light from a uniform sky perimeter" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    for (0..3) |z| for (0..3) |x| {
        const chunk = &(try storage.getOrCreate(@intCast(x), @intCast(z))).chunk;
        chunk.generated = true;
        chunk.state = .generated;
    };
    var counting = testing.FailingAllocator.init(testing.allocator, .{});
    var lighting = WorldLightingEngine.init(&storage, counting.allocator());
    try lighting.recomputeArea(1, 1, 0, 0);
    // Add every exterior face. An extra allocation during the same rebuild
    // would mean boundary seeding tried to grow a propagation queue.
    for (0..3) |i| {
        const offset: i32 = @intCast(i);
        for ([_]ChunkKey{ .{ .x = -1, .z = offset }, .{ .x = 3, .z = offset }, .{ .x = offset, .z = -1 }, .{ .x = offset, .z = 3 } }) |key| {
            const chunk = &(try storage.getOrCreate(key.x, key.z)).chunk;
            chunk.generated = true;
            chunk.state = .generated;
            chunk.lighting_valid = true;
            seedChunkSunlight(chunk);
        }
    }
    var capped = testing.FailingAllocator.init(testing.allocator, .{ .fail_index = counting.alloc_index });
    lighting.allocator = capped.allocator();
    try lighting.recomputeArea(1, 1, 0, 0);
    var chunks = storage.iteratorUnsafe();
    while (chunks.next()) |entry| {
        for (entry.value_ptr.*.chunk.light) |light| {
            try testing.expectEqual(@as(u4, MAX_LIGHT), light.getSkyLight());
        }
    }
}

test "WorldLightingEngine saved arrival preserves resident light at every allocation failure" {
    const testing = std.testing;
    const Fixture = struct {
        fn run(allocator: std.mem.Allocator) !void {
            var storage = ChunkStorage.init(testing.allocator);
            defer storage.deinitWithoutRHI();
            const arriving = &(try storage.getOrCreate(0, 0)).chunk;
            const east = &(try storage.getOrCreate(1, 0)).chunk;
            for ([_]*Chunk{ arriving, east }) |chunk| {
                chunk.generated = true;
                chunk.state = .generated;
                chunk.fill(.stone);
                chunk.lighting_valid = true;
            }
            arriving.state = .generating;
            arriving.setBlock(CHUNK_SIZE_X - 1, 4, 4, .torch);
            east.setBlock(0, 4, 4, .air);
            east.setBlock(1, 4, 4, .air);
            for (4..CHUNK_SIZE_Y) |y| east.setBlock(1, @intCast(y), 8, .air);
            east.setLight(0, 4, 4, PackedLight.init(5, 2));
            east.dirty = false;
            east.modified = false;
            const revision = east.light_revision.load(.acquire);
            const before = try testing.allocator.dupe(PackedLight, &east.light);
            defer testing.allocator.free(before);

            storage.lighting_mutex.lock();
            defer storage.lighting_mutex.unlock();
            var lighting = WorldLightingEngine.init(&storage, allocator);
            const relit = lighting.reconcileChunkArrivalLocked(arriving, arriving.job_token) catch |err| {
                try testing.expectEqualSlices(PackedLight, before, &east.light);
                try testing.expectEqual(revision, east.light_revision.load(.acquire));
                try testing.expect(east.lighting_valid and !east.dirty and !east.modified);
                try testing.expect(!east.isPinned() and !arriving.isPinned());

                // Reattempt the same saved arrival with memory available.
                lighting.allocator = testing.allocator;
                try testing.expect((try lighting.reconcileChunkArrivalLocked(arriving, arriving.job_token)) != null);
                try testing.expect(east.getLight(1, 4, 4).getBlockLightB() > 0);
                return err;
            };
            try testing.expect(relit != null);
            try testing.expect(east.getLight(1, 4, 4).getBlockLightB() > 0);
            try testing.expectEqual(revision + 1, east.light_revision.load(.acquire));
        }
    };
    try testing.checkAllAllocationFailures(testing.allocator, Fixture.run, .{});
}

test "WorldLightingEngine removes stale light across an affected chunk boundary" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const center = try storage.getOrCreate(0, 0);
    const east = try storage.getOrCreate(1, 0);
    center.chunk.generated = true;
    east.chunk.generated = true;
    center.chunk.state = .generated;
    east.chunk.state = .generated;
    center.chunk.setBlock(CHUNK_SIZE_X - 1, 4, 1, .torch);
    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, CHUNK_SIZE_X - 1, 1);
    try testing.expect(east.chunk.getLight(2, 4, 1).getBlockLightR() > 0);
    center.chunk.setBlock(CHUNK_SIZE_X - 1, 4, 1, .air);
    try lighting.recomputeArea(0, 0, CHUNK_SIZE_X - 1, 1);
    try testing.expectEqual(@as(u4, 0), east.chunk.getLight(2, 4, 1).getBlockLightR());
}

test "WorldLightingEngine keeps unaffected chunks out of local recomputes" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const center = try storage.getOrCreate(0, 0);
    const distant = try storage.getOrCreate(2, 0);
    center.chunk.generated = true;
    distant.chunk.generated = true;
    center.chunk.state = .generated;
    distant.chunk.state = .generated;
    distant.chunk.setLight(1, 1, 1, PackedLight.init(0, 13));

    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, 4, 4);

    try testing.expect(!distant.chunk.lighting_valid);
    try testing.expectEqual(@as(u4, 13), distant.chunk.getLight(1, 1, 1).getBlockLightR());
}

test "WorldLightingEngine preserves neighbor light during interior recompute" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const center = try storage.getOrCreate(0, 0);
    const east = try storage.getOrCreate(1, 0);
    center.chunk.generated = true;
    east.chunk.generated = true;
    center.chunk.state = .generated;
    east.chunk.state = .generated;
    east.chunk.setBlock(0, 4, 1, .torch);

    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, 4, 4);

    try testing.expect(center.chunk.getLight(CHUNK_SIZE_X - 2, 4, 1).getBlockLightR() > 0);
}
