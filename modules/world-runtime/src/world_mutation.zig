//! World mutation coordinator — single path for all block edits.
//!
//! Every block mutation (place, break, etc.) goes through `applyBlockMutation()`.
//! The coordinator handles:
//!   1. Writing the block to chunk data
//!   2. Signalling the GPU block buffer (if active)
//!   3. Recomputing skylight for the affected chunk
//!   4. Marking neighbor chunks dirty when the edit touches a boundary
//!
//! Callers should never call `Chunk.setBlock` directly for runtime player edits.

const std = @import("std");
const log = @import("engine-core").log;
const world_core = @import("world-core");
const BlockType = world_core.BlockType;
const worldToChunk = world_core.worldToChunk;
const worldToLocal = world_core.worldToLocal;
const CHUNK_SIZE_X = world_core.CHUNK_SIZE_X;
const CHUNK_SIZE_Z = world_core.CHUNK_SIZE_Z;
const block_registry = world_core.block_registry;
const ChunkStorage = @import("world-meshing").ChunkStorage;
const ChunkData = @import("world-meshing").ChunkData;
const GpuBlockBuffer = @import("world-meshing").GpuBlockBuffer;
const WorldLightingEngine = @import("lighting_engine.zig").WorldLightingEngine;
const RelightMeshes = @import("lighting_engine.zig").RelightMeshes;
const RemovalInputs = @import("lighting_engine.zig").RemovalInputs;

pub const WorldMutationCoordinator = struct {
    storage: *ChunkStorage,
    allocator: std.mem.Allocator,
    gpu_block_buffer: ?*GpuBlockBuffer,
    gpu_mesher_active: bool,

    pub fn init(storage: *ChunkStorage, allocator: std.mem.Allocator, gpu_block_buffer: ?*GpuBlockBuffer, gpu_mesher_active: bool) WorldMutationCoordinator {
        return .{
            .storage = storage,
            .allocator = allocator,
            .gpu_block_buffer = gpu_block_buffer,
            .gpu_mesher_active = gpu_mesher_active,
        };
    }

    pub const MutationResult = struct {
        pub const LightingUpdate = union(enum) { none, removal: RemovalInputs, recompute };

        chunk_data: *ChunkData,
        chunk_x: i32,
        chunk_z: i32,
        local_x: u32,
        local_y: u32,
        local_z: u32,
        lighting_update: LightingUpdate,
    };

    pub fn applyBlockMutation(self: *WorldMutationCoordinator, world_x: i32, world_y: i32, world_z: i32, block: BlockType) !?MutationResult {
        if (world_y < 0 or world_y >= 256) return null;

        self.storage.lighting_mutex.lock();
        defer self.storage.lighting_mutex.unlock();

        const cp = worldToChunk(world_x, world_z);
        const local = worldToLocal(world_x, world_z);
        const local_y: u32 = @intCast(world_y);
        const data, const lighting_update = edit: {
            self.storage.chunks_mutex.lock();
            defer self.storage.chunks_mutex.unlock();
            const data = self.storage.chunks.get(.{ .x = cp.chunk_x, .z = cp.chunk_z }) orelse return null;
            if (!data.chunk.state.isPublished() or !data.chunk.generated) return null;
            const old = data.chunk.getBlock(local.x, local_y, local.z);
            if (old == block) return null;
            data.chunk.setBlock(local.x, local_y, local.z, block);
            const update = self.lightingUpdateLocked(&data.chunk, old, block, local.x, local.z);
            self.invalidateNeighborsLocked(cp.chunk_x, cp.chunk_z, local.x, local.z);
            break :edit .{ data, update };
        };

        if (self.gpu_mesher_active) {
            if (self.gpu_block_buffer) |buf| {
                buf.updateBlock(cp.chunk_x, cp.chunk_z, local.x, @intCast(world_y), local.z, @intFromEnum(block)) catch |err| {
                    log.log.warn("GPU block buffer update failed: {}", .{err});
                };
            }
        }

        return .{
            .chunk_data = data,
            .chunk_x = cp.chunk_x,
            .chunk_z = cp.chunk_z,
            .local_x = local.x,
            .local_y = local_y,
            .local_z = local.z,
            .lighting_update = lighting_update,
        };
    }

    fn lightingUpdateLocked(self: *WorldMutationCoordinator, chunk: *world_core.Chunk, old: BlockType, new: BlockType, local_x: u32, local_z: u32) MutationResult.LightingUpdate {
        const old_def = block_registry.getBlockDefinition(old);
        const new_def = block_registry.getBlockDefinition(new);
        if (std.mem.eql(u4, &old_def.light_emission, &new_def.light_emission) and old_def.isOpaque() == new_def.isOpaque() and
            block_registry.lightAttenuation(old) == block_registry.lightAttenuation(new)) return .none;

        // An additive pass covers one opening, not an earlier pending edit
        // in the same chunk. Capture revisions after writing the new block.
        const incremental = new == .air and old_def.isOpaque() and old_def.getLightEmissionLevel() == 0 and !chunk.hasPendingOwnLightEdit();
        WorldLightingEngine.beginBlockEditLocked(self.storage, chunk.chunk_x, chunk.chunk_z, local_x, local_z);
        if (!incremental) return .recompute;
        return .{ .removal = RemovalInputs.captureLocked(self.storage, chunk.chunk_x, chunk.chunk_z, local_x, local_z) };
    }

    pub fn updateLighting(self: *WorldMutationCoordinator, result: MutationResult) !void {
        var meshes: RelightMeshes = .{};
        try self.updateLightingWithMeshes(result, &meshes);
    }

    pub fn updateLightingWithMeshes(self: *WorldMutationCoordinator, result: MutationResult, meshes: *RelightMeshes) !void {
        var lighting = WorldLightingEngine.init(self.storage, self.allocator);
        switch (result.lighting_update) {
            .none => {},
            .removal => |inputs| try lighting.afterBlockRemoval(result.chunk_x, result.chunk_z, result.local_x, result.local_y, result.local_z, inputs, meshes),
            .recompute => try lighting.recomputeAreaWithMeshes(result.chunk_x, result.chunk_z, result.local_x, result.local_z, meshes),
        }
    }

    fn invalidateNeighborsLocked(self: *WorldMutationCoordinator, cx: i32, cz: i32, local_x: u32, local_z: u32) void {
        if (local_x == 0) self.invalidateNeighborLocked(cx - 1, cz);
        if (local_x == CHUNK_SIZE_X - 1) self.invalidateNeighborLocked(cx + 1, cz);
        if (local_z == 0) self.invalidateNeighborLocked(cx, cz - 1);
        if (local_z == CHUNK_SIZE_Z - 1) self.invalidateNeighborLocked(cx, cz + 1);
    }

    fn invalidateNeighborLocked(self: *WorldMutationCoordinator, cx: i32, cz: i32) void {
        const neighbor = self.storage.chunks.get(.{ .x = cx, .z = cz }) orelse return;
        if (neighbor.chunk.state.isPublished()) neighbor.chunk.dirty = true;
    }
};

test "WorldMutationCoordinator places block within bounds" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    data.chunk.state = .generated;
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    const result = (try mutation.applyBlockMutation(1, 64, 2, .stone)).?;

    try testing.expectEqual(@as(i32, 0), result.chunk_x);
    try testing.expectEqual(@as(i32, 0), result.chunk_z);
    try testing.expectEqual(@as(u32, 1), result.local_x);
    try testing.expectEqual(@as(u32, 64), result.local_y);
    try testing.expectEqual(@as(u32, 2), result.local_z);
    try testing.expectEqual(BlockType.stone, result.chunk_data.chunk.getBlock(1, 64, 2));
}

test "WorldMutationCoordinator ignores out-of-bounds y" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    try testing.expect((try mutation.applyBlockMutation(1, -1, 2, .stone)) == null);
    try testing.expect((try mutation.applyBlockMutation(1, 256, 2, .stone)) == null);
    try testing.expectEqual(@as(usize, 0), storage.count());
}

test "WorldMutationCoordinator marks boundary neighbors dirty" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const center = try storage.getOrCreate(0, 0);
    const west = try storage.getOrCreate(-1, 0);
    const east = try storage.getOrCreate(1, 0);
    const north = try storage.getOrCreate(0, -1);
    const south = try storage.getOrCreate(0, 1);
    center.chunk.generated = true;
    center.chunk.state = .generated;
    for ([_]*ChunkData{ west, east, north, south }) |neighbor| {
        neighbor.chunk.generated = true;
        neighbor.chunk.state = .generated;
    }
    center.chunk.dirty = false;
    west.chunk.dirty = false;
    east.chunk.dirty = false;
    north.chunk.dirty = false;
    south.chunk.dirty = false;

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    _ = try mutation.applyBlockMutation(0, 64, 0, .stone);
    try testing.expect(west.chunk.dirty);
    try testing.expect(north.chunk.dirty);
    try testing.expect(!east.chunk.dirty);
    try testing.expect(!south.chunk.dirty);

    west.chunk.dirty = false;
    north.chunk.dirty = false;
    _ = try mutation.applyBlockMutation(CHUNK_SIZE_X - 1, 64, CHUNK_SIZE_Z - 1, .dirt);
    try testing.expect(east.chunk.dirty);
    try testing.expect(south.chunk.dirty);
}

test "WorldMutationCoordinator seam edit leaves unpublished and unloading neighbors alone" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const center = try storage.getOrCreate(0, 0);
    const west = try storage.getOrCreate(-1, 0);
    const north = try storage.getOrCreate(0, -1);
    center.chunk.generated = true;
    center.chunk.state = .generated;
    west.chunk.generated = true;
    west.chunk.state = .generating;
    west.chunk.dirty = false;
    north.chunk.generated = true;
    north.chunk.state = .unloading;
    north.chunk.dirty = false;

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    try mutation.updateLighting((try mutation.applyBlockMutation(0, 64, 0, .stone)).?);
    try testing.expect(!west.chunk.dirty and !north.chunk.dirty);
}

test "WorldMutationCoordinator does not create missing chunks" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    try testing.expect((try mutation.applyBlockMutation(1, 64, 2, .stone)) == null);
    try testing.expectEqual(@as(usize, 0), storage.count());
}

test "WorldMutationCoordinator ignores no-op mutations" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    data.chunk.state = .generated;
    data.chunk.setBlock(1, 64, 2, .stone);
    data.chunk.dirty = false;

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    try testing.expect((try mutation.applyBlockMutation(1, 64, 2, .stone)) == null);
    try testing.expect(!data.chunk.dirty);
}

test "WorldMutationCoordinator relights water transitions" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    data.chunk.state = .generated;
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);

    const result = (try mutation.applyBlockMutation(1, 64, 2, .water)).?;
    try testing.expectEqual(MutationResultKind.recompute, std.meta.activeTag(result.lighting_update));
}

test "WorldMutationCoordinator relights dug tunnel from skylight shaft" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    data.chunk.state = .generated;
    for (0..CHUNK_SIZE_Z) |z| {
        for (0..CHUNK_SIZE_X) |x| {
            data.chunk.setBlock(@intCast(x), 5, @intCast(z), .stone);
        }
    }
    data.chunk.setBlock(1, 5, 1, .air);
    data.chunk.setBlock(5, 4, 1, .stone);

    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, 1, 1);

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    const tunnel_result = (try mutation.applyBlockMutation(5, 4, 1, .air)).?;
    try mutation.updateLighting(tunnel_result);

    try testing.expectEqual(@as(u4, world_core.MAX_LIGHT), data.chunk.getSkyLight(1, 4, 1));
    try testing.expect(data.chunk.getSkyLight(5, 4, 1) > 0);

    const seal_result = (try mutation.applyBlockMutation(1, 5, 1, .stone)).?;
    try mutation.updateLighting(seal_result);
    try testing.expectEqual(@as(u4, 0), data.chunk.getSkyLight(5, 4, 1));
}

test "WorldMutationCoordinator opens and seals a lit tunnel one voxel inside a chunk border" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var reference = ChunkStorage.init(testing.allocator);
    defer reference.deinitWithoutRHI();

    const obstruction_x = CHUNK_SIZE_X - 2;
    for ([_]*ChunkStorage{ &storage, &reference }) |world| {
        const center = try addSolidLightingChunk(world, 0);
        const east = try addSolidLightingChunk(world, 1);
        _ = try addSolidLightingChunk(world, 2);
        center.setBlock(obstruction_x - 2, 4, 4, .torch);
        for (4..world_core.CHUNK_SIZE_Y) |y| center.setBlock(obstruction_x - 1, @intCast(y), 4, .air);
        center.setBlock(CHUNK_SIZE_X - 1, 4, 4, .air);
        east.setBlock(0, 4, 4, .air);
        east.setBlock(1, 4, 4, .air);

        var lighting = WorldLightingEngine.init(world, testing.allocator);
        try lighting.recomputeArea(1, 0, 0, 0);
    }
    const exterior = &storage.get(2, 0).?.chunk;
    exterior.dirty = false;
    exterior.modified = false;
    const exterior_revision = exterior.light_revision.load(.acquire);

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    var clean = WorldLightingEngine.init(&reference, testing.allocator);
    for ([_]BlockType{ .air, .stone }) |block| {
        const result = (try mutation.applyBlockMutation(obstruction_x, 4, 4, block)).?;
        try testing.expectEqual(if (block == .air) MutationResultKind.removal else .recompute, std.meta.activeTag(result.lighting_update));
        try mutation.updateLighting(result);

        reference.get(0, 0).?.chunk.setBlock(obstruction_x, 4, 4, block);
        try clean.recomputeArea(1, 0, 0, 0);
        try expectLightingMatches(&reference, &storage);
        const across_seam = storage.get(1, 0).?.chunk.getLight(1, 4, 4);
        try testing.expectEqual(block == .air, across_seam.getSkyLight() > 0);
        try testing.expectEqual(block == .air, across_seam.getBlockLightB() > 0);
        try testing.expectEqual(exterior_revision, exterior.light_revision.load(.acquire));
        try testing.expect(exterior.lighting_valid and !exterior.dirty and !exterior.modified);
    }
}

test "WorldMutationCoordinator local recompute keeps exterior skylight and RGB through gains and losses" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var reference = ChunkStorage.init(testing.allocator);
    defer reference.deinitWithoutRHI();

    const emitter_x = CHUNK_SIZE_X - 2;
    for ([_]*ChunkStorage{ &storage, &reference }) |world| {
        const center = try addSolidLightingChunk(world, 0);
        const east = try addSolidLightingChunk(world, 1);
        const exterior = try addSolidLightingChunk(world, 2);
        center.setBlock(emitter_x, 4, 1, .air);
        center.setBlock(CHUNK_SIZE_X - 1, 4, 1, .air);
        east.setBlock(0, 4, 1, .air);
        east.setBlock(1, 4, 1, .air);
        // Independent channels enter the reset window from the exterior.
        exterior.setBlock(0, 4, 4, .torch);
        for (4..world_core.CHUNK_SIZE_Y) |y| exterior.setBlock(0, @intCast(y), 8, .air);
        for (CHUNK_SIZE_X - 4..CHUNK_SIZE_X) |x| {
            east.setBlock(@intCast(x), 4, 4, .air);
            east.setBlock(@intCast(x), 4, 8, .air);
        }
        east.setBlock(CHUNK_SIZE_X - 1, 4, 8, .water);
        var lighting = WorldLightingEngine.init(world, testing.allocator);
        try lighting.recomputeArea(1, 0, 0, 0);
    }
    const exterior = &storage.get(2, 0).?.chunk;
    exterior.dirty = false;
    exterior.modified = false;
    const exterior_revision = exterior.light_revision.load(.acquire);
    const east = &storage.get(1, 0).?.chunk;
    const rgb_before = east.getLight(CHUNK_SIZE_X - 2, 4, 4);
    const sky_before = east.getSkyLight(CHUNK_SIZE_X - 2, 4, 8);
    try testing.expect(rgb_before.getBlockLightB() > 0);
    try testing.expectEqual(@as(u4, world_core.MAX_LIGHT - 3), sky_before);

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    var clean = WorldLightingEngine.init(&reference, testing.allocator);
    for ([_]BlockType{ .torch, .air }) |block| {
        const result = (try mutation.applyBlockMutation(emitter_x, 4, 1, block)).?;
        try testing.expectEqual(MutationResultKind.recompute, std.meta.activeTag(result.lighting_update));
        try mutation.updateLighting(result);

        reference.get(0, 0).?.chunk.setBlock(emitter_x, 4, 1, block);
        try clean.recomputeArea(1, 0, 0, 0);
        try expectLightingMatches(&reference, &storage);
        try testing.expectEqual(block == .torch, east.getLight(1, 4, 1).getBlockLightB() > 0);
        try testing.expectEqual(rgb_before, east.getLight(CHUNK_SIZE_X - 2, 4, 4));
        try testing.expectEqual(sky_before, east.getSkyLight(CHUNK_SIZE_X - 2, 4, 8));
        try testing.expectEqual(exterior_revision, exterior.light_revision.load(.acquire));
        try testing.expect(exterior.lighting_valid and !exterior.dirty and !exterior.modified);
    }
}

test "WorldMutationCoordinator interior removal skips unloading and generating neighbors" {
    const testing = std.testing;
    for ([_]world_core.Chunk.State{ .unloading, .generating }) |state| {
        var storage = ChunkStorage.init(testing.allocator);
        defer storage.deinitWithoutRHI();
        const center = try addSolidLightingChunk(&storage, 0);
        const east = try addSolidLightingChunk(&storage, 1);
        const obstruction_x = CHUNK_SIZE_X - 2;
        center.setBlock(obstruction_x - 1, 4, 4, .torch);
        center.setBlock(CHUNK_SIZE_X - 1, 4, 4, .air);
        east.setBlock(0, 4, 4, .air);
        var lighting = WorldLightingEngine.init(&storage, testing.allocator);
        try lighting.recomputeArea(0, 0, obstruction_x, 4);
        east.state = state;
        east.dirty = false;
        const revision = east.light_revision.load(.acquire);

        var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
        try mutation.updateLighting((try mutation.applyBlockMutation(obstruction_x, 4, 4, .air)).?);
        try testing.expect(center.getBlockLight(CHUNK_SIZE_X - 1, 4, 4) > 0);
        try testing.expectEqual(@as(u4, 0), east.getBlockLight(0, 4, 4));
        try testing.expectEqual(revision, east.light_revision.load(.acquire));
        try testing.expect(!east.dirty and !east.isPinned());
    }
}

test "WorldMutationCoordinator overlapping rebuild cannot swallow a queued tunnel opening" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var reference = ChunkStorage.init(testing.allocator);
    defer reference.deinitWithoutRHI();
    const obstruction = CHUNK_SIZE_X - 2;
    for ([_]*ChunkStorage{ &storage, &reference }) |world| {
        const center = try addSolidLightingChunk(world, 0);
        const east = try addSolidLightingChunk(world, 1);
        const far = try addSolidLightingChunk(world, 2);
        east.setBlock(obstruction - 1, 4, 4, .torch);
        east.setBlock(CHUNK_SIZE_X - 1, 4, 4, .air);
        far.setBlock(0, 4, 4, .air);
        if (world == &reference) {
            center.setBlock(4, 4, 4, .torch);
            east.setBlock(obstruction, 4, 4, .air);
        }
        var lighting = WorldLightingEngine.init(world, testing.allocator);
        try lighting.recomputeArea(1, 0, 0, 0);
    }
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    const rebuild = (try mutation.applyBlockMutation(4, 4, 4, .torch)).?;
    const removal = (try mutation.applyBlockMutation(CHUNK_SIZE_X + obstruction, 4, 4, .air)).?;
    try mutation.updateLighting(rebuild);
    try testing.expect(!storage.get(1, 0).?.chunk.hasCurrentLighting());
    try testing.expect(!storage.get(2, 0).?.chunk.hasCurrentLighting());
    try testing.expect(storage.get(1, 0).?.chunk.getBlockLight(CHUNK_SIZE_X - 1, 4, 4) > 0);
    try testing.expectEqual(@as(u4, 0), storage.get(2, 0).?.chunk.getBlockLight(0, 4, 4));
    try mutation.updateLighting(removal);
    try testing.expect(storage.get(1, 0).?.chunk.hasCurrentLighting());
    try testing.expect(storage.get(2, 0).?.chunk.hasCurrentLighting());
    try expectLightingMatches(&reference, &storage);
}

test "WorldMutationCoordinator newer opening covers a queued emitter color change in the same chunk" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const center = try addSolidLightingChunk(&storage, 0);
    const east = try addSolidLightingChunk(&storage, 1);
    const seam_x = CHUNK_SIZE_X - 1;
    center.setBlock(seam_x, 4, 4, .torch);
    center.setBlock(seam_x - 1, 4, 8, .torch);
    east.setBlock(0, 4, 4, .air);
    east.setBlock(0, 4, 8, .air);
    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, seam_x, 4);
    const old_blue = east.getLight(0, 4, 4).getBlockLightB();

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    const earlier = (try mutation.applyBlockMutation(seam_x, 4, 4, .lava)).?;
    try testing.expect(!center.hasCurrentLighting() and !east.hasCurrentLighting());
    const later = (try mutation.applyBlockMutation(seam_x, 4, 8, .air)).?;
    try mutation.updateLighting(later);
    try testing.expect(center.hasCurrentLighting() and east.hasCurrentLighting());
    try testing.expect(east.getLight(0, 4, 4).getBlockLightB() < old_blue);
    try testing.expect(east.getBlockLight(0, 4, 8) > 0);
    try mutation.updateLighting(earlier);
    try testing.expect(center.hasCurrentLighting() and east.hasCurrentLighting());
}

test "WorldMutationCoordinator arrival beside a queued source removal stays stale until repaired" {
    const testing = std.testing;
    for ([_]bool{ true, false }) |fresh| {
        var storage = ChunkStorage.init(testing.allocator);
        defer storage.deinitWithoutRHI();
        const center = try addSolidLightingChunk(&storage, 0);
        const seam_x = CHUNK_SIZE_X - 1;
        center.setBlock(seam_x, 4, 4, .torch);
        var lighting = WorldLightingEngine.init(&storage, testing.allocator);
        try lighting.recomputeArea(0, 0, seam_x, 4);
        var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
        const edit = (try mutation.applyBlockMutation(seam_x, 4, 4, .air)).?;

        const east = try addSolidLightingChunk(&storage, 1);
        east.setBlock(0, 4, 4, .air);
        east.state = .generating;
        east.lighting_valid = true;
        {
            storage.lighting_mutex.lock();
            defer storage.lighting_mutex.unlock();
            const meshes = if (fresh) try lighting.reconcileFreshArrivalLocked(east, east.job_token) else try lighting.reconcileChunkArrivalLocked(east, east.job_token);
            try testing.expect(meshes != null);
            east.state = .generated;
        }
        try testing.expect(!east.hasCurrentLighting());
        try mutation.updateLighting(edit);
        try testing.expect(east.hasCurrentLighting());
        try testing.expectEqual(@as(u4, 0), east.getBlockLight(0, 4, 4));
    }
}

test "WorldMutationCoordinator invalidates a mesh just beyond positive skylight reach" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const west = try addSolidLightingChunk(&storage, -1);
    const center = try addSolidLightingChunk(&storage, 0);
    const shaft_x = world_core.MAX_LIGHT - 1;
    for (0..shaft_x) |x| center.setBlock(@intCast(x), 4, 8, .air);
    for (5..world_core.CHUNK_SIZE_Y) |y| center.setBlock(shaft_x, @intCast(y), 8, .air);
    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, shaft_x, 8);
    try testing.expectEqual(@as(u4, 0), center.getSkyLight(0, 4, 8));
    west.state = .renderable;
    west.dirty = false;
    const before = try testing.allocator.dupe(world_core.PackedLight, &west.light);
    defer testing.allocator.free(before);
    const revision = west.light_revision.load(.acquire);

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    try mutation.updateLighting((try mutation.applyBlockMutation(shaft_x, 4, 8, .air)).?);
    try testing.expectEqual(@as(u4, 1), center.getSkyLight(0, 4, 8));
    try testing.expect(west.dirty);
    try testing.expectEqual(revision, west.light_revision.load(.acquire));
    try testing.expectEqualSlices(world_core.PackedLight, before, &west.light);
}

test "WorldMutationCoordinator reloaded exterior sheds stale light and keeps its live source" {
    const testing = std.testing;
    const serializer = @import("world-persistence").chunk_serializer;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    _ = try addSolidLightingChunk(&storage, 0);
    const east = try addSolidLightingChunk(&storage, 1);
    const exterior = try addSolidLightingChunk(&storage, 2);
    const seam_x = CHUNK_SIZE_X - 1;
    east.setBlock(seam_x, 4, 4, .torch);
    east.setBlock(seam_x, 4, 8, .air);
    exterior.setBlock(0, 4, 4, .air);
    exterior.setBlock(0, 4, 8, .torch);
    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(1, 0, seam_x, 4);
    try testing.expect(exterior.getBlockLight(0, 4, 4) > 0);
    const saved = try serializer.serializeChunk(exterior, testing.allocator);
    defer testing.allocator.free(saved);
    // The fixture never creates a mesh or allocates GPU vertices.
    var vertex_allocator: @import("world-meshing").GlobalVertexAllocator = undefined;
    try testing.expect(storage.remove(2, 0, &vertex_allocator));

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    try mutation.updateLighting((try mutation.applyBlockMutation(2 * CHUNK_SIZE_X - 1, 4, 4, .air)).?);
    const reloaded = &(try storage.getOrCreate(2, 0)).chunk;
    try serializer.deserializeChunk(saved, reloaded);
    reloaded.generated = true;
    reloaded.state = .generating;
    try testing.expect(reloaded.lighting_valid and reloaded.getBlockLight(0, 4, 4) > 0);
    {
        storage.lighting_mutex.lock();
        defer storage.lighting_mutex.unlock();
        try testing.expect((try lighting.reconcileChunkArrivalLocked(reloaded, reloaded.job_token)) != null);
        reloaded.state = .generated;
    }
    try testing.expect(reloaded.lighting_valid);
    try testing.expectEqual(@as(u4, 0), reloaded.getBlockLight(0, 4, 4));

    const revision = reloaded.light_revision.load(.acquire);
    try mutation.updateLighting((try mutation.applyBlockMutation(4, 4, 4, .torch)).?);
    try testing.expectEqual(@as(u4, 0), east.getBlockLight(seam_x, 4, 4));
    try testing.expect(east.getLight(seam_x, 4, 8).getBlockLightB() > 0);
    try testing.expectEqual(revision, reloaded.light_revision.load(.acquire));
}

const MutationResultKind = std.meta.Tag(WorldMutationCoordinator.MutationResult.LightingUpdate);

fn addSolidLightingChunk(storage: *ChunkStorage, cx: i32) !*world_core.Chunk {
    const data = try storage.getOrCreate(cx, 0);
    data.chunk.generated = true;
    data.chunk.state = .generated;
    data.chunk.fill(.stone);
    return &data.chunk;
}

fn expectLightingMatches(reference: *ChunkStorage, actual: *ChunkStorage) !void {
    for (0..3) |cx| {
        const expected = &reference.get(@intCast(cx), 0).?.chunk.light;
        const light = &actual.get(@intCast(cx), 0).?.chunk.light;
        try std.testing.expectEqualSlices(world_core.PackedLight, expected, light);
    }
}

test "WorldMutationCoordinator clears stale block light after emitter removal" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    data.chunk.state = .generated;
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);

    const place_result = (try mutation.applyBlockMutation(4, 4, 4, .torch)).?;
    try mutation.updateLighting(place_result);
    try testing.expect(data.chunk.getBlockLight(5, 4, 4) > 0);

    const remove_result = (try mutation.applyBlockMutation(4, 4, 4, .air)).?;
    try mutation.updateLighting(remove_result);
    try testing.expectEqual(@as(u4, 0), data.chunk.getBlockLight(5, 4, 4));
}
