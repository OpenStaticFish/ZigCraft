//! Thread-safe chunk storage for World.

const std = @import("std");
const sync = @import("sync");
const Chunk = @import("world-core").Chunk;
const ChunkMesh = @import("chunk_mesh.zig").ChunkMesh;

pub const IChunkStorage = struct {
    ptr: *anyopaque,
    vtable: *const VTable,

    pub const VTable = struct {
        get: *const fn (ptr: *anyopaque, cx: i32, cz: i32) ?*ChunkData,
        count: *const fn (ptr: *anyopaque) usize,
        totalVertexCount: *const fn (ptr: *anyopaque) u64,
        isChunkRenderable: *const fn (ptr: *anyopaque, cx: i32, cz: i32) bool,
    };

    pub fn get(self: IChunkStorage, cx: i32, cz: i32) ?*ChunkData {
        return self.vtable.get(self.ptr, cx, cz);
    }

    pub fn count(self: IChunkStorage) usize {
        return self.vtable.count(self.ptr);
    }

    pub fn totalVertexCount(self: IChunkStorage) u64 {
        return self.vtable.totalVertexCount(self.ptr);
    }

    pub fn isChunkRenderable(self: IChunkStorage, cx: i32, cz: i32) bool {
        return self.vtable.isChunkRenderable(self.ptr, cx, cz);
    }
};

pub const ChunkKey = @import("world-core").ChunkKey;

const ChunkKeyContext = struct {
    pub fn hash(self: @This(), key: ChunkKey) u64 {
        _ = self;
        return key.hash();
    }

    pub fn eql(self: @This(), a: ChunkKey, b: ChunkKey) bool {
        _ = self;
        return a.eql(b);
    }
};

pub const RenderPayload = struct {
    mesh: ChunkMesh,
};

pub const ChunkData = struct {
    chunk: Chunk,
    render: RenderPayload,
    resident_index: usize = 0,

    pub fn getMesh(self: *ChunkData) *ChunkMesh {
        return &self.render.mesh;
    }

    pub fn getMeshConst(self: *const ChunkData) *const ChunkMesh {
        return &self.render.mesh;
    }
};

pub const ChunkStorage = struct {
    const CHUNK_POOL_CAPACITY = 256;
    const ResidentEntry = struct { key: ChunkKey, data: *ChunkData };

    chunks: std.HashMap(ChunkKey, *ChunkData, ChunkKeyContext, 80),
    resident: std.ArrayListUnmanaged(ResidentEntry) = .empty,
    free_list: std.ArrayListUnmanaged(*ChunkData),
    chunks_mutex: sync.RwLock,
    /// Serializes light/block writes against mesh and save readers.
    /// Acquire before chunks_mutex when both locks are needed.
    lighting_mutex: sync.RwLock,
    allocator: std.mem.Allocator,
    next_job_token: u32,
    next_residency_id: u64 = 1,
    map_surface_revision: std.atomic.Value(u64),

    pub fn init(allocator: std.mem.Allocator) ChunkStorage {
        return .{
            .chunks = std.HashMap(ChunkKey, *ChunkData, ChunkKeyContext, 80).init(allocator),
            .free_list = .empty,
            .chunks_mutex = .{},
            .lighting_mutex = .{},
            .allocator = allocator,
            .next_job_token = 1,
            .map_surface_revision = .init(0),
        };
    }

    pub fn interface(self: *ChunkStorage) IChunkStorage {
        return .{ .ptr = self, .vtable = &ICHUNKSTORAGE_VTABLE };
    }

    const ICHUNKSTORAGE_VTABLE = IChunkStorage.VTable{
        .get = iget,
        .count = icount,
        .totalVertexCount = itotalVertexCount,
        .isChunkRenderable = iisChunkRenderable,
    };

    fn iget(ptr: *anyopaque, cx: i32, cz: i32) ?*ChunkData {
        const self: *ChunkStorage = @ptrCast(@alignCast(ptr));
        return self.get(cx, cz);
    }

    fn icount(ptr: *anyopaque) usize {
        const self: *ChunkStorage = @ptrCast(@alignCast(ptr));
        return self.count();
    }

    fn itotalVertexCount(ptr: *anyopaque) u64 {
        const self: *ChunkStorage = @ptrCast(@alignCast(ptr));
        return self.totalVertexCount();
    }

    fn iisChunkRenderable(ptr: *anyopaque, cx: i32, cz: i32) bool {
        return isChunkRenderable(cx, cz, ptr);
    }

    pub fn deinit(self: *ChunkStorage, vertex_allocator: anytype) void {
        var iter = self.chunks.iterator();
        while (iter.next()) |entry| {
            entry.value_ptr.*.render.mesh.deinit(vertex_allocator);
            self.allocator.destroy(entry.value_ptr.*);
        }
        for (self.free_list.items) |data| {
            self.allocator.destroy(data);
        }
        self.free_list.deinit(self.allocator);
        self.resident.deinit(self.allocator);
        self.chunks.deinit();
    }

    pub fn deinitWithoutRHI(self: *ChunkStorage) void {
        var iter = self.chunks.iterator();
        while (iter.next()) |entry| {
            entry.value_ptr.*.render.mesh.deinitWithoutRHI();
            self.allocator.destroy(entry.value_ptr.*);
        }
        for (self.free_list.items) |data| {
            self.allocator.destroy(data);
        }
        self.free_list.deinit(self.allocator);
        self.resident.deinit(self.allocator);
        self.chunks.deinit();
    }

    pub fn count(self: *ChunkStorage) usize {
        self.chunks_mutex.lockShared();
        defer self.chunks_mutex.unlockShared();
        return self.chunks.count();
    }

    pub fn markMapSurfaceChanged(self: *ChunkStorage) void {
        _ = self.map_surface_revision.fetchAdd(1, .release);
    }

    pub fn getMapSurfaceRevision(self: *const ChunkStorage) u64 {
        return self.map_surface_revision.load(.acquire);
    }

    /// Sum total vertex count across all chunk meshes
    pub fn totalVertexCount(self: *ChunkStorage) u64 {
        self.chunks_mutex.lockShared();
        defer self.chunks_mutex.unlockShared();
        var total: u64 = 0;
        var iter = self.chunks.iterator();
        while (iter.next()) |entry| {
            const mesh = &entry.value_ptr.*.render.mesh;
            if (mesh.solid_allocation) |alloc| total += alloc.count;
            if (mesh.cutout_allocation) |alloc| total += alloc.count;
            if (mesh.fluid_allocation) |alloc| total += alloc.count;
        }
        return total;
    }

    pub fn get(self: *ChunkStorage, cx: i32, cz: i32) ?*ChunkData {
        self.chunks_mutex.lockShared();
        defer self.chunks_mutex.unlockShared();
        return self.chunks.get(ChunkKey{ .x = cx, .z = cz });
    }

    pub fn getOrCreate(self: *ChunkStorage, cx: i32, cz: i32) !*ChunkData {
        const key = ChunkKey{ .x = cx, .z = cz };

        self.chunks_mutex.lockShared();
        if (self.chunks.get(key)) |data| {
            self.chunks_mutex.unlockShared();
            return data;
        }
        self.chunks_mutex.unlockShared();

        self.chunks_mutex.lock();
        defer self.chunks_mutex.unlock();

        return self.getOrCreateUnlocked(key);
    }

    /// Caller holds chunks_mutex exclusively.
    pub fn getOrCreateUnlocked(self: *ChunkStorage, key: ChunkKey) !*ChunkData {
        if (self.chunks.get(key)) |data| return data;
        try self.chunks.ensureUnusedCapacity(1);
        try self.resident.ensureUnusedCapacity(self.allocator, 1);
        const data = try self.createChunkDataUnlocked(key.x, key.z);
        data.resident_index = self.resident.items.len;
        self.resident.appendAssumeCapacity(.{ .key = key, .data = data });
        self.chunks.putAssumeCapacityNoClobber(key, data);
        return data;
    }

    fn createChunkDataUnlocked(self: *ChunkStorage, cx: i32, cz: i32) !*ChunkData {
        const data = if (self.free_list.items.len > 0) blk: {
            const last_index = self.free_list.items.len - 1;
            const pooled = self.free_list.items[last_index];
            self.free_list.items.len = last_index;
            break :blk pooled;
        } else try self.allocator.create(ChunkData);
        data.* = .{
            .chunk = Chunk.init(cx, cz),
            .render = .{
                .mesh = ChunkMesh.init(self.allocator),
            },
        };
        data.chunk.residency_id = self.next_residency_id;
        self.next_residency_id += 1;
        self.renewJobTokenLocked(&data.chunk);
        return data;
    }

    /// Caller holds chunks_mutex exclusively. A token must not be reused by
    /// a replacement job or a new chunk at the same coordinates.
    pub fn renewJobTokenLocked(self: *ChunkStorage, chunk: *Chunk) void {
        chunk.job_token = self.next_job_token;
        self.next_job_token +%= 1;
    }

    pub fn remove(self: *ChunkStorage, cx: i32, cz: i32, vertex_allocator: anytype) bool {
        self.chunks_mutex.lock();
        defer self.chunks_mutex.unlock();
        return self.removeUnlocked(cx, cz, vertex_allocator);
    }

    /// Remove a chunk without acquiring the lock.
    /// SAFETY: Caller must hold chunks_mutex (exclusive lock)!
    pub fn removeUnlocked(self: *ChunkStorage, cx: i32, cz: i32, vertex_allocator: anytype) bool {
        const data = self.detachLocked(.{ .x = cx, .z = cz }) orelse return false;
        data.render.mesh.deinit(vertex_allocator);
        self.recycleUnlocked(data);
        return true;
    }

    /// Under the exclusive storage lock, transfer ownership from the resident
    /// map to the caller. No worker may retain a pin when the caller disposes it.
    pub fn detachLocked(self: *ChunkStorage, key: ChunkKey) ?*ChunkData {
        const entry = self.chunks.fetchRemove(key) orelse return null;
        const index = entry.value.resident_index;
        _ = self.resident.swapRemove(index);
        if (index < self.resident.items.len) self.resident.items[index].data.resident_index = index;
        self.markMapSurfaceChanged();
        return entry.value;
    }

    /// Frame-thread cleanup after detaching. Pooling is optional: never wait
    /// for a streaming worker just to cache a now-unused allocation.
    pub fn releaseDetached(self: *ChunkStorage, data: *ChunkData, vertex_allocator: anytype) void {
        std.debug.assert(!data.chunk.isPinned());
        data.render.mesh.deinit(vertex_allocator);
        if (!self.chunks_mutex.tryLock()) {
            self.allocator.destroy(data);
            return;
        }
        defer self.chunks_mutex.unlock();
        self.recycleUnlocked(data);
    }

    fn recycleUnlocked(self: *ChunkStorage, data: *ChunkData) void {
        data.render.mesh = ChunkMesh.init(self.allocator);
        if (self.free_list.items.len < CHUNK_POOL_CAPACITY) {
            self.free_list.append(self.allocator, data) catch self.allocator.destroy(data);
        } else {
            self.allocator.destroy(data);
        }
    }

    /// Unsafe iterator - caller must hold chunks_mutex!
    /// Using next() on the returned iterator is not thread-safe without external locking.
    pub fn iteratorUnsafe(self: *ChunkStorage) std.HashMap(ChunkKey, *ChunkData, ChunkKeyContext, 80).Iterator {
        return self.chunks.iterator();
    }

    /// Caller holds chunks_mutex. Unpublished or evicting chunks cannot be
    /// mesh inputs, even if their block and light arrays have been populated.
    pub fn pinMeshNeighborLocked(self: *ChunkStorage, key: ChunkKey) ?*const Chunk {
        const data = self.chunks.get(key) orelse return null;
        const chunk = &data.chunk;
        if (!chunk.state.isPublished() or !chunk.generated) return null;
        chunk.pin();
        return chunk;
    }

    pub fn isChunkRenderable(cx: i32, cz: i32, ctx: *anyopaque) bool {
        const self: *ChunkStorage = @ptrCast(@alignCast(ctx));
        self.chunks_mutex.lockShared();
        defer self.chunks_mutex.unlockShared();

        if (self.chunks.get(.{ .x = cx, .z = cz })) |data| {
            return data.chunk.state == .renderable and data.render.mesh.ready;
        }
        return false;
    }

    /// Diagnostic: get chunk state as a string for logging (not for hot path).
    pub fn getChunkState(cx: i32, cz: i32, ctx: *anyopaque) ?Chunk.State {
        const self: *ChunkStorage = @ptrCast(@alignCast(ctx));
        self.chunks_mutex.lockShared();
        defer self.chunks_mutex.unlockShared();

        if (self.chunks.get(.{ .x = cx, .z = cz })) |data| {
            return data.chunk.state;
        }
        return null; // not in storage
    }
};
