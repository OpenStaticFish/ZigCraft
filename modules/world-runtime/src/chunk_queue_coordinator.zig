//! Chunk generation, meshing, and upload queue coordination.

const std = @import("std");
const world_core = @import("world-core");
const Chunk = world_core.Chunk;
const ChunkKey = world_core.ChunkKey;
const CHUNK_UNLOAD_BUFFER = world_core.CHUNK_UNLOAD_BUFFER;
const world_meshing = @import("world-meshing");
const ChunkStorage = world_meshing.ChunkStorage;
const NeighborChunks = world_meshing.NeighborChunks;
const engine_core = @import("engine-core");
const JobQueue = engine_core.JobQueue;
const Job = engine_core.Job;
const RingBuffer = engine_core.ring_buffer.RingBuffer;
const Generator = @import("world-worldgen").Generator;
const GlobalVertexAllocator = world_meshing.GlobalVertexAllocator;
const TextureAtlas = @import("engine-assets").TextureAtlas;
const log = @import("engine-core").log;
const SaveManager = @import("world-persistence").SaveManager;
const LoadResult = @import("world-persistence").LoadResult;
const GpuAccelerationCoordinator = @import("gpu_acceleration_coordinator.zig").GpuAccelerationCoordinator;
const WorldLightingEngine = @import("lighting_engine.zig").WorldLightingEngine;
const RelightMeshes = @import("lighting_engine.zig").RelightMeshes;

/// A pending chunk transition reference captured by a worker when it flips a
/// chunk into the `.generated` state. The main thread later drains the queue
/// and pushes the mesh job. Carries the job_token so stale entries (chunk was
/// reset to `.missing` in the meantime) can be discarded cheaply.
const PendingMeshRef = struct {
    x: i32,
    z: i32,
    job_token: u32,
};

const UploadRef = struct {
    key: ChunkKey,
    job_token: u32,
};

const CpuUpload = struct {
    ref: UploadRef,
    expected: *world_meshing.ChunkData,
    staged: ?world_meshing.ChunkMesh.StagedUpload,

    fn discard(self: CpuUpload, vertices: *GlobalVertexAllocator) void {
        if (self.staged) |transfer| transfer.discard(vertices);
    }
};

const UploadQueue = struct {
    ready: RingBuffer(UploadRef),
    // Main-thread only. Keep at most one replacement's vertex ranges alive
    // across frames; the rest keep their original, unstaged mesh buffers.
    pending_cpu: ?CpuUpload = null,

    pub fn count(self: *const UploadQueue) usize {
        return self.ready.count() + @intFromBool(self.pending_cpu != null);
    }

    fn discardPendingCpu(self: *UploadQueue, vertices: *GlobalVertexAllocator) void {
        if (self.pending_cpu) |pending| pending.discard(vertices);
        self.pending_cpu = null;
    }
};

const ChunkRevisions = struct {
    residency: u64,
    content: u64,
    light: u64,

    fn capture(chunk: *const Chunk) ChunkRevisions {
        return .{
            .residency = chunk.residency_id,
            .content = chunk.content_revision.load(.acquire),
            .light = chunk.light_revision.load(.acquire),
        };
    }
};

const CpuMeshInputs = struct {
    const Slot = enum { target, north, south, east, west };
    const offsets = [_][2]i32{ .{ 0, 0 }, .{ 0, -1 }, .{ 0, 1 }, .{ 1, 0 }, .{ -1, 0 } };
    const Revisions = [offsets.len]?ChunkRevisions;
    chunks: [offsets.len]Chunk,
    revisions: Revisions,

    /// Both locks held. Use the same published slots for capture and validation,
    /// including absent neighbors and pooled replacements with equal revisions.
    fn captureLocked(storage: *ChunkStorage, key: ChunkKey, snapshot: ?*CpuMeshInputs) Revisions {
        var revisions: Revisions = .{null} ** offsets.len;
        for (offsets, 0..) |offset, i| {
            const x = std.math.add(i32, key.x, offset[0]) catch continue;
            const z = std.math.add(i32, key.z, offset[1]) catch continue;
            const data = storage.chunks.get(.{ .x = x, .z = z }) orelse continue;
            const chunk = &data.chunk;
            if (!chunk.state.isPublished() or !chunk.generated) continue;
            revisions[i] = .capture(chunk);
            if (snapshot) |inputs| {
                // Only voxel and biome data are read by the mesher. In
                // particular, never copy live atomics or ownership fields.
                inputs.chunks[i].blocks = chunk.blocks;
                inputs.chunks[i].light = chunk.light;
                inputs.chunks[i].biomes = chunk.biomes;
            }
        }
        return revisions;
    }

    fn get(self: *const CpuMeshInputs, slot: Slot) ?*const Chunk {
        const i = @intFromEnum(slot);
        return if (self.revisions[i] != null) &self.chunks[i] else null;
    }

    fn neighbors(self: *const CpuMeshInputs) NeighborChunks {
        return .{ .north = self.get(.north), .south = self.get(.south), .east = self.get(.east), .west = self.get(.west) };
    }
};

/// How often (in frames) the slow recovery scan runs. The dominant transitions
/// (.generated -> queued_for_mesh and .mesh_ready -> uploading) are handled
/// every frame by the pending queues; the scan only catches stuck chunks and
/// any state that was reset outside the worker path (e.g. resetPausedChunks).
const RECOVERY_SCAN_PERIOD: u64 = 60;
const MAX_MISSING_SCAN_STEPS: usize = 1024;

pub const ChunkQueueCoordinator = struct {
    allocator: std.mem.Allocator,
    storage: *ChunkStorage,
    generator: Generator,
    atlas: *const TextureAtlas,
    gen_queue: *JobQueue,
    mesh_queue: *JobQueue,
    upload_queue: UploadQueue,
    vertex_allocator: *GlobalVertexAllocator,
    gpu: *GpuAccelerationCoordinator,
    max_uploads_per_frame: usize,
    save_manager: ?*SaveManager = null,

    chunks_generated_total: std.atomic.Value(u64) = .init(0),
    chunks_meshed_total: std.atomic.Value(u64) = .init(0),
    chunks_uploaded_total: std.atomic.Value(u64) = .init(0),
    generation_jobs_in_flight: std.atomic.Value(u32) = .init(0),
    mesh_jobs_in_flight: std.atomic.Value(u32) = .init(0),
    last_pc_x: std.atomic.Value(i32) = .init(0),
    last_pc_z: std.atomic.Value(i32) = .init(0),
    effective_render_dist: std.atomic.Value(i32) = .init(0),
    missing_scan_initialized: bool = false,
    missing_scan_player_x: i32 = 0,
    missing_scan_player_z: i32 = 0,
    missing_scan_radius: i32 = -1,
    missing_scan_ring: i64 = 0,
    missing_scan_ring_index: i64 = 0,
    missing_rescan_requested: std.atomic.Value(bool) = .init(false),
    relight_retry_requested: std.atomic.Value(bool) = .init(false),
    relight_retry_head: ?*Chunk = null,
    relight_retry_tail: ?*Chunk = null,

    // Pending transition queues. Workers append under the respective mutex
    // when they flip a chunk into `.generated` or `.mesh_ready`; the main
    // thread drains these each frame. This replaces the per-frame full-storage
    // scan that previously held chunks_mutex exclusive while iterating every
    // loaded chunk (often 1500+ at high render distance).
    pending_mesh_mutex: engine_core.sync.Mutex = .{},
    pending_mesh_incoming: std.ArrayListUnmanaged(PendingMeshRef) = .empty,
    pending_upload_mutex: engine_core.sync.Mutex = .{},
    pending_upload_incoming: std.ArrayListUnmanaged(ChunkKey) = .empty,

    pub fn init(allocator: std.mem.Allocator, storage: *ChunkStorage, generator: Generator, atlas: *const TextureAtlas, gen_queue: *JobQueue, mesh_queue: *JobQueue, vertex_allocator: *GlobalVertexAllocator, max_uploads_per_frame: usize, gpu: *GpuAccelerationCoordinator) !ChunkQueueCoordinator {
        return .{
            .allocator = allocator,
            .storage = storage,
            .generator = generator,
            .atlas = atlas,
            .gen_queue = gen_queue,
            .mesh_queue = mesh_queue,
            .upload_queue = .{ .ready = try RingBuffer(UploadRef).init(allocator, 256) },
            .vertex_allocator = vertex_allocator,
            .gpu = gpu,
            .max_uploads_per_frame = max_uploads_per_frame,
        };
    }

    pub fn deinit(self: *ChunkQueueCoordinator) void {
        while (self.takeRelightRetry()) |chunk| chunk.unpin();
        self.upload_queue.discardPendingCpu(self.vertex_allocator);
        self.upload_queue.ready.deinit();
        self.pending_mesh_incoming.deinit(self.allocator);
        self.pending_upload_incoming.deinit(self.allocator);
    }

    pub fn setSaveManager(self: *ChunkQueueCoordinator, sm: ?*SaveManager) void {
        self.save_manager = sm;
    }

    pub fn setView(self: *ChunkQueueCoordinator, pc_x: i32, pc_z: i32, render_dist: i32) void {
        self.last_pc_x.store(pc_x, .release);
        self.last_pc_z.store(pc_z, .release);
        self.effective_render_dist.store(render_dist, .release);
    }

    pub fn takeMissingRescanRequest(self: *ChunkQueueCoordinator) bool {
        return self.missing_rescan_requested.swap(false, .acq_rel);
    }

    pub fn requestRelightRetry(self: *ChunkQueueCoordinator, key: ChunkKey) void {
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();
        const data = self.storage.chunks.get(key) orelse return;
        self.requestRelightRetryLocked(&data.chunk);
    }

    /// Caller holds chunks_mutex. Retry membership owns one pin per chunk.
    pub fn requestRelightRetryLocked(self: *ChunkQueueCoordinator, chunk: *Chunk) void {
        if (!chunk.state.isPublished() or chunk.relight_pending) return;
        chunk.relight_pending = true;
        chunk.pin();
        if (self.relight_retry_tail) |tail| {
            tail.relight_next = chunk;
        } else {
            self.relight_retry_head = chunk;
        }
        self.relight_retry_tail = chunk;
        self.relight_retry_requested.store(true, .release);
    }

    pub fn takeRelightRetry(self: *ChunkQueueCoordinator) ?*Chunk {
        if (!self.relight_retry_requested.load(.acquire)) return null;
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();
        return self.takeRelightRetryLocked();
    }

    /// Remove the head and transfer its pin to the caller under chunks_mutex.
    pub fn takeRelightRetryLocked(self: *ChunkQueueCoordinator) ?*Chunk {
        const chunk = self.relight_retry_head orelse return null;
        self.relight_retry_head = chunk.relight_next;
        if (self.relight_retry_head == null) {
            self.relight_retry_tail = null;
            self.relight_retry_requested.store(false, .release);
        }
        chunk.relight_next = null;
        chunk.relight_pending = false;
        return chunk;
    }

    pub fn hasInFlightWork(self: *const ChunkQueueCoordinator) bool {
        return self.generation_jobs_in_flight.load(.acquire) > 0 or self.mesh_jobs_in_flight.load(.acquire) > 0;
    }

    pub fn restartMissingScan(self: *ChunkQueueCoordinator) void {
        self.missing_scan_initialized = false;
    }

    fn weightedDistanceSq(dist_sq: i32, movement: anytype, dx: i32, dz: i32) i32 {
        const weighted = @as(f32, @floatFromInt(dist_sq)) * movement.priorityWeight(dx, dz);
        return @max(0, @as(i32, @intFromFloat(@min(weighted, @as(f32, @floatFromInt(std.math.maxInt(i32)))))));
    }

    fn isWithinDistance(dx: i64, dz: i64, radius: i64) bool {
        const wide_dx: i128 = dx;
        const wide_dz: i128 = dz;
        const safe_radius: i128 = @max(radius, 0);
        return wide_dx * wide_dx + wide_dz * wide_dz <= safe_radius * safe_radius;
    }

    fn clampedDistanceSquared(dx: i64, dz: i64) i32 {
        const wide_dx: i128 = dx;
        const wide_dz: i128 = dz;
        const distance_sq = wide_dx * wide_dx + wide_dz * wide_dz;
        return @intCast(@min(distance_sq, std.math.maxInt(i32)));
    }

    fn resetMissingScan(self: *ChunkQueueCoordinator, pc_x: i32, pc_z: i32, radius: i32) void {
        self.missing_scan_initialized = true;
        self.missing_scan_player_x = pc_x;
        self.missing_scan_player_z = pc_z;
        self.missing_scan_radius = radius;
        self.missing_scan_ring = 0;
        self.missing_scan_ring_index = 0;
    }

    fn nextMissingScanCoordinate(self: *ChunkQueueCoordinator, pc_x: i32, pc_z: i32, radius: i64) ?[2]i64 {
        if (self.missing_scan_ring > radius) return null;
        if (self.missing_scan_ring == 0) {
            self.missing_scan_ring = 1;
            self.missing_scan_ring_index = 0;
            return .{ pc_x, pc_z };
        }

        const ring = self.missing_scan_ring;
        const side_length = ring * 2;
        const perimeter_length = side_length * 4;
        const index = self.missing_scan_ring_index;
        const side = @divFloor(index, side_length);
        const offset = @mod(index, side_length);
        const relative = switch (side) {
            0 => [2]i64{ -ring + offset, -ring },
            1 => [2]i64{ ring, -ring + offset },
            2 => [2]i64{ ring - offset, ring },
            else => [2]i64{ -ring, ring - offset },
        };

        self.missing_scan_ring_index += 1;
        if (self.missing_scan_ring_index >= perimeter_length) {
            self.missing_scan_ring += 1;
            self.missing_scan_ring_index = 0;
        }
        return .{ @as(i64, pc_x) + relative[0], @as(i64, pc_z) + relative[1] };
    }

    pub fn resetPausedChunks(self: *ChunkQueueCoordinator) void {
        self.upload_queue.discardPendingCpu(self.vertex_allocator);
        self.upload_queue.ready.clear();
        self.storage.lighting_mutex.lock();
        defer self.storage.lighting_mutex.unlock();
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();

        var iter = self.storage.iteratorUnsafe();
        while (iter.next()) |entry| {
            const chunk = &entry.value_ptr.*.chunk;
            if (chunk.state == .queued_for_generation or chunk.state == .generating) {
                self.storage.renewJobTokenLocked(chunk);
                chunk.state = .missing;
            } else if (chunk.state == .queued_for_mesh or chunk.state == .meshing or chunk.state == .uploading) {
                self.storage.renewJobTokenLocked(chunk);
                chunk.state = .generated;
            }
        }
    }

    /// Scans a bounded portion of the full-detail disk. Returns true after one
    /// complete pass; false asks the streamer to continue on the next frame.
    pub fn scanForMissingChunks(self: *ChunkQueueCoordinator, pc_x: i32, pc_z: i32, render_dist: i32, movement: anytype) !bool {
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();

        const safe_radius = @max(render_dist, 0);
        const radius = @as(i64, safe_radius);
        if (!self.missing_scan_initialized) {
            self.resetMissingScan(pc_x, pc_z, safe_radius);
        } else {
            const previous_radius = self.missing_scan_radius;
            const previous_pass_complete = self.missing_scan_ring > previous_radius;
            if (safe_radius < previous_radius) {
                self.resetMissingScan(pc_x, pc_z, safe_radius);
            } else {
                self.missing_scan_radius = safe_radius;
                if (pc_x != self.missing_scan_player_x or pc_z != self.missing_scan_player_z) {
                    const moved_x = @abs(@as(i64, pc_x) - @as(i64, self.missing_scan_player_x));
                    const moved_z = @abs(@as(i64, pc_z) - @as(i64, self.missing_scan_player_z));
                    self.missing_scan_player_x = pc_x;
                    self.missing_scan_player_z = pc_z;
                    if (previous_pass_complete or @max(moved_x, moved_z) > 8) {
                        self.missing_scan_ring = 0;
                        self.missing_scan_ring_index = 0;
                    }
                } else if (safe_radius == previous_radius and previous_pass_complete) {
                    // Same-radius calls after a completed pass are periodic
                    // recovery scans; start a fresh bounded traversal.
                    self.missing_scan_ring = 0;
                    self.missing_scan_ring_index = 0;
                }
            }
        }

        var examined: usize = 0;
        while (examined < MAX_MISSING_SCAN_STEPS) : (examined += 1) {
            const coordinate = self.nextMissingScanCoordinate(pc_x, pc_z, radius) orelse {
                return true;
            };
            const cx = coordinate[0];
            const cz = coordinate[1];
            const dx = cx - @as(i64, pc_x);
            const dz = cz - @as(i64, pc_z);
            if (!isWithinDistance(dx, dz, radius)) continue;
            if (cx < std.math.minInt(i32) or cx > std.math.maxInt(i32) or cz < std.math.minInt(i32) or cz > std.math.maxInt(i32)) continue;
            const chunk_x: i32 = @intCast(cx);
            const chunk_z: i32 = @intCast(cz);
            const dist_sq = clampedDistanceSquared(dx, dz);

            const key = ChunkKey{ .x = chunk_x, .z = chunk_z };
            const data = try self.storage.getOrCreateUnlocked(key);

            switch (data.chunk.state) {
                .missing => {
                    if (data.chunk.isPinned()) continue;
                    const priority_dist_sq = weightedDistanceSq(dist_sq, movement, @intCast(dx), @intCast(dz));
                    self.gen_queue.push(.{
                        .type = .chunk_generation,
                        .dist_sq = priority_dist_sq,
                        .data = .{ .chunk = .{ .x = chunk_x, .z = chunk_z, .job_token = data.chunk.job_token } },
                    }) catch {
                        self.missing_rescan_requested.store(true, .release);
                        continue;
                    };
                    data.chunk.state = .queued_for_generation;
                },
                else => {},
            }
        }
        return false;
    }

    pub fn processChunkStates(self: *ChunkQueueCoordinator, pc_x: i32, pc_z: i32, render_dist: i32, frame_counter: u64) void {
        // Fast path: drain the per-state transition queues that workers
        // appended to. This is O(pending_count) and avoids holding the
        // storage's exclusive lock while iterating every loaded chunk.
        self.drainPendingMesh(pc_x, pc_z, render_dist);
        self.drainPendingUpload();

        // Slow path: a throttled recovery scan that catches stuck chunks and
        // any state reset outside the worker path. Previously this ran every
        // frame; now it runs every RECOVERY_SCAN_PERIOD frames.
        if (frame_counter % RECOVERY_SCAN_PERIOD != 0) return;

        // Fixed-size scratch for chunks the scan flips back to `.generated`
        // (dirty / no-allocations recovery). Sized generously; overflow is
        // silently dropped and picked up by the next scan.
        var recovery_enqueue: [64]PendingMeshRef = undefined;
        var recovery_count: usize = 0;

        self.storage.chunks_mutex.lock();

        var mesh_iter = self.storage.iteratorUnsafe();
        while (mesh_iter.next()) |entry| {
            const key = entry.key_ptr.*;
            const data = entry.value_ptr.*;
            if (data.chunk.state == .generated) {
                // Safety net in case a worker's pending-mesh notification was
                // lost (e.g. allocation failure on append).
                const dx = @as(i64, data.chunk.chunk_x) - @as(i64, pc_x);
                const dz = @as(i64, data.chunk.chunk_z) - @as(i64, pc_z);
                if (isWithinDistance(dx, dz, render_dist)) {
                    self.mesh_queue.push(.{
                        .type = .chunk_meshing,
                        .dist_sq = clampedDistanceSquared(dx, dz),
                        .data = .{ .chunk = .{ .x = data.chunk.chunk_x, .z = data.chunk.chunk_z, .job_token = data.chunk.job_token } },
                    }) catch continue;
                    data.chunk.state = .queued_for_mesh;
                }
            } else if (data.chunk.state == .mesh_ready) {
                // Safety net for lost pending-upload notifications.
                data.chunk.state = .uploading;
                self.upload_queue.ready.push(.{ .key = key, .job_token = data.chunk.job_token }) catch {
                    data.chunk.state = .mesh_ready;
                    continue;
                };
            } else if (data.chunk.state == .renderable) {
                if (data.chunk.dirty) {
                    data.chunk.dirty = false;
                    data.chunk.state = .generated;
                    if (recovery_count < recovery_enqueue.len) {
                        recovery_enqueue[recovery_count] = .{ .x = data.chunk.chunk_x, .z = data.chunk.chunk_z, .job_token = data.chunk.job_token };
                        recovery_count += 1;
                    }
                } else if (data.render.mesh.solid_allocation == null and data.render.mesh.cutout_allocation == null and data.render.mesh.fluid_allocation == null and data.chunk.mesh_attempts < 3) {
                    data.chunk.mesh_attempts += 1;
                    log.log.warn("CHUNK_RECOVERY: ({},{}) renderable with no allocations, re-meshing (attempt {})", .{ data.chunk.chunk_x, data.chunk.chunk_z, data.chunk.mesh_attempts });
                    data.chunk.state = .generated;
                    if (recovery_count < recovery_enqueue.len) {
                        recovery_enqueue[recovery_count] = .{ .x = data.chunk.chunk_x, .z = data.chunk.chunk_z, .job_token = data.chunk.job_token };
                        recovery_count += 1;
                    }
                }
            } else if (data.chunk.state == .generating and !data.chunk.isPinned() and frame_counter % 120 == 0) {
                const dx = @as(i64, data.chunk.chunk_x) - @as(i64, pc_x);
                const dz = @as(i64, data.chunk.chunk_z) - @as(i64, pc_z);
                const max_dist = @as(i64, render_dist) + CHUNK_UNLOAD_BUFFER;
                if (isWithinDistance(dx, dz, max_dist)) {
                    self.storage.renewJobTokenLocked(&data.chunk);
                    data.chunk.state = .missing;
                    log.log.warn("CHUNK_STUCK: ({},{}) in generating state too long, resetting to missing", .{ data.chunk.chunk_x, data.chunk.chunk_z });
                }
            } else if (data.chunk.state == .uploading and frame_counter % 60 == 0) {
                if (self.upload_queue.pending_cpu) |pending| {
                    if (pending.expected == data and pending.ref.job_token == data.chunk.job_token) continue;
                    // Other CPU uploads are still queued with intact pending
                    // vertices while publication is backpressured.
                    if (!self.gpu.isGpuMeshingEnabled() or data.chunk.force_cpu_mesh) continue;
                }
                const dx = @as(i64, data.chunk.chunk_x) - @as(i64, pc_x);
                const dz = @as(i64, data.chunk.chunk_z) - @as(i64, pc_z);
                if (isWithinDistance(dx, dz, render_dist)) {
                    data.chunk.mesh_attempts +|= 1;
                    if (data.chunk.mesh_attempts < 3) {
                        log.log.warn("CHUNK_UPLOAD_STUCK: ({},{}) in uploading state too long, resetting to generated (attempt {})", .{ data.chunk.chunk_x, data.chunk.chunk_z, data.chunk.mesh_attempts });
                        self.storage.renewJobTokenLocked(&data.chunk);
                        data.chunk.state = .generated;
                        if (recovery_count < recovery_enqueue.len) {
                            recovery_enqueue[recovery_count] = .{ .x = data.chunk.chunk_x, .z = data.chunk.chunk_z, .job_token = data.chunk.job_token };
                            recovery_count += 1;
                        }
                    } else {
                        log.log.warn("CHUNK_UPLOAD_STUCK: ({},{}) exceeded max upload recovery attempts ({}), leaving as uploading", .{ data.chunk.chunk_x, data.chunk.chunk_z, data.chunk.mesh_attempts });
                    }
                }
            }
        }
        self.storage.chunks_mutex.unlock();

        // Enqueue recovery flips outside the storage lock to avoid a
        // lock-order inversion with the pending mutexes (the drain path
        // acquires pending_mutex first, then chunks_mutex).
        for (recovery_enqueue[0..recovery_count]) |ref| {
            self.enqueuePendingMesh(ref.x, ref.z, ref.job_token);
        }
    }

    /// Worker-facing helper: notify the main thread that a chunk is now in the
    /// `.generated` state and needs a mesh job. Safe to call from any thread;
    /// takes a brief spinlock and never blocks on the storage mutex.
    pub fn enqueuePendingMesh(self: *ChunkQueueCoordinator, cx: i32, cz: i32, job_token: u32) void {
        self.pending_mesh_mutex.lock();
        defer self.pending_mesh_mutex.unlock();
        self.pending_mesh_incoming.append(self.allocator, .{ .x = cx, .z = cz, .job_token = job_token }) catch return;
    }

    /// Worker-facing helper: notify the main thread that a chunk is now in the
    /// `.mesh_ready` state and needs to be uploaded.
    pub fn enqueuePendingUpload(self: *ChunkQueueCoordinator, cx: i32, cz: i32) void {
        self.pending_upload_mutex.lock();
        defer self.pending_upload_mutex.unlock();
        self.pending_upload_incoming.append(self.allocator, .{ .x = cx, .z = cz }) catch return;
    }

    /// Immediately schedules dirty chunks near a runtime edit instead of
    /// waiting for the periodic recovery scan.
    pub fn requestDirtyRemesh(self: *ChunkQueueCoordinator, center_cx: i32, center_cz: i32) void {
        var enqueue_refs: [9]PendingMeshRef = undefined;
        var enqueue_count: usize = 0;

        self.storage.chunks_mutex.lock();
        var dz: i32 = -1;
        while (dz <= 1) : (dz += 1) {
            var dx: i32 = -1;
            while (dx <= 1) : (dx += 1) {
                const data = self.storage.chunks.get(.{ .x = center_cx + dx, .z = center_cz + dz }) orelse continue;
                switch (data.chunk.state) {
                    .generated, .renderable, .mesh_ready, .uploading => {
                        if (!data.chunk.dirty or !data.chunk.generated) continue;
                        // Invalidate in-flight GPU/CPU mesh output before the
                        // replacement job is queued.
                        self.storage.renewJobTokenLocked(&data.chunk);
                        data.chunk.state = .generated;
                        enqueue_refs[enqueue_count] = .{
                            .x = data.chunk.chunk_x,
                            .z = data.chunk.chunk_z,
                            .job_token = data.chunk.job_token,
                        };
                        enqueue_count += 1;
                    },
                    else => {},
                }
            }
        }
        self.storage.chunks_mutex.unlock();

        for (enqueue_refs[0..enqueue_count]) |ref| {
            self.enqueuePendingMesh(ref.x, ref.z, ref.job_token);
        }
    }

    fn drainPendingMesh(self: *ChunkQueueCoordinator, pc_x: i32, pc_z: i32, render_dist: i32) void {
        // Swap-and-clear under the pending mutex, then process outside it so
        // worker appends are unblocked as quickly as possible.
        var local: std.ArrayListUnmanaged(PendingMeshRef) = .empty;
        self.pending_mesh_mutex.lock();
        local.appendSlice(self.allocator, self.pending_mesh_incoming.items) catch {
            self.pending_mesh_mutex.unlock();
            return;
        };
        self.pending_mesh_incoming.clearRetainingCapacity();
        self.pending_mesh_mutex.unlock();
        defer local.deinit(self.allocator);

        if (local.items.len == 0) return;

        // Single exclusive-lock batch to validate state + flip to queued.
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();

        for (local.items) |ref| {
            const data = self.storage.chunks.get(.{ .x = ref.x, .z = ref.z }) orelse continue;
            if (data.chunk.state != .generated or data.chunk.job_token != ref.job_token) continue;
            const dx = @as(i64, ref.x) - @as(i64, pc_x);
            const dz = @as(i64, ref.z) - @as(i64, pc_z);
            if (!isWithinDistance(dx, dz, render_dist)) continue;
            const dist_sq = clampedDistanceSquared(dx, dz);
            self.mesh_queue.push(.{
                .type = .chunk_meshing,
                .dist_sq = dist_sq,
                .data = .{ .chunk = .{ .x = ref.x, .z = ref.z, .job_token = ref.job_token } },
            }) catch continue;
            data.chunk.state = .queued_for_mesh;
        }
    }

    fn drainPendingUpload(self: *ChunkQueueCoordinator) void {
        var local: std.ArrayListUnmanaged(ChunkKey) = .empty;
        self.pending_upload_mutex.lock();
        local.appendSlice(self.allocator, self.pending_upload_incoming.items) catch {
            self.pending_upload_mutex.unlock();
            return;
        };
        self.pending_upload_incoming.clearRetainingCapacity();
        self.pending_upload_mutex.unlock();
        defer local.deinit(self.allocator);

        if (local.items.len == 0) return;

        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();

        for (local.items) |key| {
            const data = self.storage.chunks.get(key) orelse continue;
            if (data.chunk.state != .mesh_ready) continue;
            data.chunk.state = .uploading;
            self.upload_queue.ready.push(.{ .key = key, .job_token = data.chunk.job_token }) catch {
                data.chunk.state = .mesh_ready;
            };
        }
    }

    pub fn processUploads(self: *ChunkQueueCoordinator) void {
        var budget = self.max_uploads_per_frame;
        if (budget == 0) return;
        if (self.upload_queue.pending_cpu) |pending| {
            if (self.tryFinishCpuUpload(pending)) {
                self.upload_queue.pending_cpu = null;
                budget -= 1;
            } else if (!self.gpu.isGpuMeshingEnabled()) {
                return;
            }
        }
        const ready = &self.upload_queue.ready;
        // Visit a request at most once per frame. CPU requests waiting for
        // the staging slot rotate to the tail so GPU submissions can proceed.
        const attempts = @min(ready.count(), budget);
        for (0..attempts) |_| {
            const ref, const data, const force_cpu_mesh = candidate: {
                // A lighting writer may also be committing under chunks_mutex.
                // Leave the FIFO untouched for the next frame in that case.
                if (!self.storage.chunks_mutex.tryLockShared()) return;
                defer self.storage.chunks_mutex.unlockShared();
                const ref = ready.pop().?;
                const data = self.storage.chunks.get(ref.key) orelse continue;
                if (data.chunk.state != .uploading or data.chunk.job_token != ref.job_token) continue;
                break :candidate .{ ref, data, data.chunk.force_cpu_mesh };
            };
            const key = ref.key;
            // Lighting workers can invalidate this upload during the transfer.
            switch (self.gpu.queueGpuMesh(data, ref.job_token, force_cpu_mesh)) {
                .queued => {},
                .deferred => self.deferGpuUpload(ref, data),
                .unavailable => {
                    if (self.upload_queue.pending_cpu != null) {
                        // The pop above reserved room; no allocation or
                        // lost notification even under memory pressure.
                        ready.push(ref) catch unreachable;
                        continue;
                    }
                    const staged = data.render.mesh.stageUpload(self.vertex_allocator);

                    if (data.render.mesh.diag_tile0_count > 0) {
                        log.log.warn("TILE0_MESH: chunk ({},{}) has {}/{} vertices with tile_id=0 (WHITE)", .{
                            data.chunk.chunk_x,                data.chunk.chunk_z,
                            data.render.mesh.diag_tile0_count, data.render.mesh.diag_total_verts,
                        });
                    }

                    if (staged == null) {
                        log.log.warn("CHUNK_UPLOAD: ({},{}) transfer failed | existing solid={} cutout={} fluid={}", .{
                            key.x,                                     key.z,
                            data.render.mesh.solid_allocation != null, data.render.mesh.cutout_allocation != null,
                            data.render.mesh.fluid_allocation != null,
                        });
                    }
                    const pending = CpuUpload{ .ref = ref, .expected = data, .staged = staged };
                    if (!self.tryFinishCpuUpload(pending)) {
                        self.upload_queue.pending_cpu = pending;
                        if (!self.gpu.isGpuMeshingEnabled()) return;
                    }
                },
            }
        }
    }

    fn deferGpuUpload(self: *ChunkQueueCoordinator, ref: UploadRef, expected: *world_meshing.ChunkData) void {
        const key = ref.key;
        const retry_mesh = retry: {
            if (!self.storage.chunks_mutex.tryLock()) {
                // The popped entry reserved a slot. Retry on a later frame,
                // validating its original token before submitting again.
                self.upload_queue.ready.push(ref) catch unreachable;
                return;
            }
            defer self.storage.chunks_mutex.unlock();
            const data = self.storage.chunks.get(key) orelse return;
            const chunk = &data.chunk;
            if (data != expected or chunk.state != .uploading or chunk.job_token != ref.job_token) return;
            chunk.mesh_attempts +|= 1;
            // Persistent GPU queue or block-buffer pressure falls back to CPU.
            if (chunk.mesh_attempts >= 8) chunk.force_cpu_mesh = true;
            const retry_mesh = chunk.force_cpu_mesh;
            chunk.state = if (retry_mesh) .generated else .mesh_ready;
            break :retry retry_mesh;
        };
        if (retry_mesh) self.enqueuePendingMesh(key.x, key.z, ref.job_token) else self.enqueuePendingUpload(key.x, key.z);
    }

    /// False leaves ownership with the caller. True consumes the transfer
    /// (publish or discard), even if eviction has already recycled the chunk.
    fn tryFinishCpuUpload(self: *ChunkQueueCoordinator, pending: CpuUpload) bool {
        if (!self.storage.lighting_mutex.tryLockShared()) return false;
        const key = pending.ref.key;
        const job_token = pending.ref.job_token;
        const state: ?Chunk.State = publish: {
            defer self.storage.lighting_mutex.unlockShared();
            if (!self.storage.chunks_mutex.tryLock()) return false;
            defer self.storage.chunks_mutex.unlock();
            const data = self.storage.chunks.get(key) orelse break :publish null;
            const chunk = &data.chunk;
            if (data != pending.expected or chunk.state != .uploading or chunk.job_token != job_token) break :publish null;

            if (chunk.dirty) {
                chunk.state = .generated;
            } else if (pending.staged) |transfer| {
                data.render.mesh.publishUpload(self.vertex_allocator, transfer);
                chunk.state = .renderable;
                chunk.mesh_attempts = 0;
                chunk.force_cpu_mesh = false;
                _ = self.chunks_uploaded_total.fetchAdd(1, .monotonic);
            } else {
                chunk.state = .mesh_ready;
            }
            break :publish chunk.state;
        };
        if (state != .renderable) pending.discard(self.vertex_allocator);
        switch (state orelse return true) {
            .generated => self.enqueuePendingMesh(key.x, key.z, job_token),
            .mesh_ready => self.enqueuePendingUpload(key.x, key.z),
            else => {},
        }
        return true;
    }

    pub fn processGenJob(ctx: *anyopaque, job: Job) void {
        const self: *ChunkQueueCoordinator = @ptrCast(@alignCast(ctx));
        _ = self.generation_jobs_in_flight.fetchAdd(1, .acq_rel);
        defer _ = self.generation_jobs_in_flight.fetchSub(1, .acq_rel);
        const cx = job.data.chunk.x;
        const cz = job.data.chunk.z;

        self.storage.chunks_mutex.lockShared();
        const chunk_data = self.storage.chunks.get(ChunkKey{ .x = cx, .z = cz }) orelse {
            self.storage.chunks_mutex.unlockShared();
            return;
        };

        const pc_x = self.last_pc_x.load(.acquire);
        const pc_z = self.last_pc_z.load(.acquire);
        const render_dist = self.effective_render_dist.load(.acquire);
        const dx = @as(i64, cx) - @as(i64, pc_x);
        const dz = @as(i64, cz) - @as(i64, pc_z);
        const max_dist = @as(i64, render_dist) + CHUNK_UNLOAD_BUFFER;
        if (!isWithinDistance(dx, dz, max_dist)) {
            self.storage.chunks_mutex.unlockShared();

            self.storage.chunks_mutex.lock();
            if (self.storage.chunks.get(ChunkKey{ .x = cx, .z = cz })) |data| {
                if (data.chunk.state == .queued_for_generation and data.chunk.job_token == job.data.chunk.job_token) {
                    data.chunk.state = .missing;
                }
            }
            self.storage.chunks_mutex.unlock();
            return;
        }

        if (chunk_data.chunk.state != .queued_for_generation or chunk_data.chunk.job_token != job.data.chunk.job_token) {
            self.storage.chunks_mutex.unlockShared();
            return;
        }
        chunk_data.chunk.pin();
        self.storage.chunks_mutex.unlockShared();

        defer {
            self.storage.chunks_mutex.lockShared();
            const needs_retry = chunk_data.chunk.state == .missing;
            chunk_data.chunk.unpin();
            self.storage.chunks_mutex.unlockShared();
            if (needs_retry) self.missing_rescan_requested.store(true, .release);
        }

        self.storage.chunks_mutex.lock();
        if (self.storage.chunks.get(ChunkKey{ .x = cx, .z = cz })) |data| {
            if (data.chunk.state == .queued_for_generation and data.chunk.job_token == job.data.chunk.job_token) {
                data.chunk.state = .generating;
            } else {
                self.storage.chunks_mutex.unlock();
                return;
            }
        } else {
            self.storage.chunks_mutex.unlock();
            return;
        }
        self.storage.chunks_mutex.unlock();

        {
            const load_result = blk: {
                const sm = self.save_manager orelse break :blk LoadResult.not_found;
                break :blk sm.loadResidentChunk(&chunk_data.chunk);
            };

            const generated_new = load_result != .success and load_result != .success_relight_required;
            if (generated_new) {
                if (load_result == .read_error or load_result == .corrupt_data) {
                    log.log.warn("Save load failed for chunk ({}, {}): {}, regenerating", .{ cx, cz, load_result });
                }
                self.generator.generate(&chunk_data.chunk, &self.gen_queue.abort_worker) catch |err| {
                    log.log.warn("CHUNK_GEN_ERROR: ({},{}) generator failed: {}", .{ cx, cz, err });
                    self.storage.chunks_mutex.lock();
                    chunk_data.chunk.state = .missing;
                    chunk_data.chunk.generated = false;
                    self.missing_rescan_requested.store(true, .release);
                    self.storage.chunks_mutex.unlock();
                    return;
                };
                if (self.gen_queue.abort_worker) {
                    self.storage.chunks_mutex.lock();
                    chunk_data.chunk.state = .missing;
                    self.missing_rescan_requested.store(true, .release);
                    self.storage.chunks_mutex.unlock();
                    return;
                }
                // The generator computes current lighting within this chunk.
                chunk_data.chunk.lighting_valid = true;
            }

            // Validate worker-owned block data before taking the global storage
            // writer lock. Scanning all 65,536 blocks under that lock serialized
            // otherwise independent generation completions and render access.
            const non_air_count = if (chunk_data.chunk.generated)
                chunk_data.chunk.rebuildMapSurface()
            else
                0;

            // Publish under the same lock as reconciliation, so another
            // arrival or edit sees either a worker-owned chunk or current light.
            self.storage.lighting_mutex.lock();
            var relit_meshes: RelightMeshes = .{};
            if (non_air_count != 0) {
                var lighting = WorldLightingEngine.init(self.storage, self.allocator);
                const reconciled = if (generated_new)
                    lighting.reconcileFreshArrivalLocked(&chunk_data.chunk, job.data.chunk.job_token)
                else
                    lighting.reconcileChunkArrivalLocked(&chunk_data.chunk, job.data.chunk.job_token);
                const result = reconciled catch |err| {
                    log.log.warn("CHUNK_LIGHTING_ERROR: ({},{}) arrival lighting failed: {}", .{ cx, cz, err });
                    self.storage.chunks_mutex.lock();
                    if (chunk_data.chunk.state == .generating and chunk_data.chunk.job_token == job.data.chunk.job_token) {
                        chunk_data.chunk.generated = false;
                        chunk_data.chunk.state = .missing;
                        self.missing_rescan_requested.store(true, .release);
                    }
                    self.storage.chunks_mutex.unlock();
                    self.storage.lighting_mutex.unlock();
                    return;
                };
                relit_meshes = result orelse {
                    self.storage.lighting_mutex.unlock();
                    return;
                };
            }
            self.storage.chunks_mutex.lock();
            const publishable = if (self.storage.chunks.get(ChunkKey{ .x = cx, .z = cz })) |data|
                data == chunk_data and data.chunk.state == .generating and data.chunk.job_token == job.data.chunk.job_token
            else
                false;
            if (!publishable) {
                self.storage.chunks_mutex.unlock();
                self.storage.lighting_mutex.unlock();
                return;
            }
            if (!chunk_data.chunk.generated) {
                log.log.warn("CHUNK_GEN_FAILED: ({},{}) generator returned without setting generated=true, resetting to missing", .{ cx, cz });
                chunk_data.chunk.state = .missing;
            } else {
                if (non_air_count == 0) {
                    log.log.warn("CHUNK_GEN_EMPTY: ({},{}) generated chunk has ZERO non-air blocks, resetting to missing", .{ cx, cz });
                    chunk_data.chunk.generated = false;
                    chunk_data.chunk.state = .missing;
                } else {
                    chunk_data.chunk.state = .generated;
                    self.storage.markMapSurfaceChanged();
                    _ = self.chunks_generated_total.fetchAdd(1, .monotonic);
                }
            }
            const published = chunk_data.chunk.state == .generated;
            self.storage.chunks_mutex.unlock();
            self.storage.lighting_mutex.unlock();
            if (published) {
                self.requestRelitMeshes(relit_meshes);
                self.markNeighborsForRemesh(cx, cz);
                self.enqueueReadyNeighborhood(cx, cz);
            }
        }
    }

    pub fn requestRelitMeshes(self: *ChunkQueueCoordinator, meshes: RelightMeshes) void {
        self.storage.chunks_mutex.lock();
        const pending = self.takeRelitMeshesLocked(meshes);
        self.storage.chunks_mutex.unlock();
        pending.enqueue(self);
    }

    pub const RelitMeshRequests = struct {
        refs: [21]PendingMeshRef = undefined,
        count: usize = 0,

        pub fn enqueue(self: *const RelitMeshRequests, coordinator: *ChunkQueueCoordinator) void {
            for (self.refs[0..self.count]) |ref| coordinator.enqueuePendingMesh(ref.x, ref.z, ref.job_token);
        }
    };

    pub fn takeRelitMeshesLocked(self: *ChunkQueueCoordinator, meshes: RelightMeshes) RelitMeshRequests {
        var pending = RelitMeshRequests{};
        for (meshes.items()) |key| {
            const data = self.storage.chunks.get(key) orelse continue;
            const chunk = &data.chunk;
            switch (chunk.state) {
                .renderable, .mesh_ready, .uploading => {
                    if (!chunk.dirty) continue;
                    self.storage.renewJobTokenLocked(chunk);
                    chunk.state = .generated;
                    pending.refs[pending.count] = .{ .x = key.x, .z = key.z, .job_token = chunk.job_token };
                    pending.count += 1;
                },
                else => {},
            }
        }
        return pending;
    }

    pub fn processMeshJob(ctx: *anyopaque, job: Job) void {
        const self: *ChunkQueueCoordinator = @ptrCast(@alignCast(ctx));
        _ = self.mesh_jobs_in_flight.fetchAdd(1, .acq_rel);
        defer _ = self.mesh_jobs_in_flight.fetchSub(1, .acq_rel);
        const key = ChunkKey{ .x = job.data.chunk.x, .z = job.data.chunk.z };
        const token = job.data.chunk.job_token;
        const gpu_ready = claim: {
            self.storage.lighting_mutex.lockShared();
            defer self.storage.lighting_mutex.unlockShared();
            self.storage.chunks_mutex.lock();
            defer self.storage.chunks_mutex.unlock();
            const data = self.storage.chunks.get(key) orelse return;
            const chunk = &data.chunk;
            if (chunk.job_token != token or (chunk.state != .queued_for_mesh and chunk.state != .meshing)) return;
            const dx = @as(i64, key.x) - self.last_pc_x.load(.acquire);
            const dz = @as(i64, key.z) - self.last_pc_z.load(.acquire);
            const max_dist = @as(i64, self.effective_render_dist.load(.acquire)) + CHUNK_UNLOAD_BUFFER;
            if (!isWithinDistance(dx, dz, max_dist)) {
                if (chunk.state == .meshing) self.storage.renewJobTokenLocked(chunk);
                chunk.state = .generated;
                return;
            }
            if (chunk.state == .meshing) return; // Already claimed by another build.
            if (self.gpu.shouldUseGpuMeshReadyPath() and !chunk.force_cpu_mesh) {
                chunk.state = .mesh_ready;
                chunk.dirty = false;
                break :claim true;
            }
            chunk.state = .meshing;
            break :claim false;
        };
        if (!gpu_ready) {
            const published = self.buildCpuMesh(key, token) catch |err| failed: {
                log.log.errWithTrace("Mesh build failed for chunk ({}, {}): {}", .{ key.x, key.z, err });
                break :failed false;
            };
            if (!published) {
                self.storage.chunks_mutex.lock();
                const data = self.ownedMeshLocked(key, token) orelse {
                    self.storage.chunks_mutex.unlock();
                    return;
                };
                data.chunk.state = .generated;
                data.chunk.dirty = true;
                self.storage.chunks_mutex.unlock();
                self.enqueuePendingMesh(key.x, key.z, token);
                return;
            }
        }
        self.enqueuePendingUpload(key.x, key.z);
        _ = self.chunks_meshed_total.fetchAdd(1, .monotonic);
    }

    fn ownedMeshLocked(self: *ChunkQueueCoordinator, key: ChunkKey, token: u32) ?*world_meshing.ChunkData {
        const data = self.storage.chunks.get(key) orelse return null;
        return if (data.chunk.state == .meshing and data.chunk.job_token == token) data else null;
    }

    fn buildCpuMesh(self: *ChunkQueueCoordinator, key: ChunkKey, token: u32) !bool {
        const inputs = try self.allocator.create(CpuMeshInputs);
        defer self.allocator.destroy(inputs);
        {
            self.storage.lighting_mutex.lockShared();
            defer self.storage.lighting_mutex.unlockShared();
            self.storage.chunks_mutex.lock();
            defer self.storage.chunks_mutex.unlock();
            const data = self.ownedMeshLocked(key, token) orelse return false;
            inputs.revisions = CpuMeshInputs.captureLocked(self.storage, key, inputs);
            data.chunk.dirty = false;
        }

        // No live chunk pointers escape capture. Even the pending vertices
        // belong to this job until its input revisions and token are accepted.
        var built = world_meshing.ChunkMesh.init(self.storage.allocator);
        defer built.deinitWithoutRHI();
        try built.buildWithNeighbors(inputs.get(.target) orelse return false, inputs.neighbors(), self.atlas);
        self.mesh_queue.mutex.lock();
        const canceled = self.mesh_queue.abort_worker;
        self.mesh_queue.mutex.unlock();
        if (canceled) return false;

        self.storage.lighting_mutex.lockShared();
        defer self.storage.lighting_mutex.unlockShared();
        self.storage.chunks_mutex.lock();
        defer self.storage.chunks_mutex.unlock();
        const data = self.ownedMeshLocked(key, token) orelse return false;
        if (data.chunk.dirty or !std.meta.eql(inputs.revisions, CpuMeshInputs.captureLocked(self.storage, key, null))) return false;
        data.render.mesh.swapPendingVertices(&built);
        data.chunk.state = .mesh_ready;
        return true;
    }

    fn markNeighborsForRemesh(self: *ChunkQueueCoordinator, cx: i32, cz: i32) void {
        const offsets = [_][2]i32{ .{ 0, 1 }, .{ 0, -1 }, .{ 1, 0 }, .{ -1, 0 } };

        self.storage.chunks_mutex.lock();
        for (offsets) |off| {
            if (self.storage.chunks.get(ChunkKey{ .x = cx + off[0], .z = cz + off[1] })) |data| {
                switch (data.chunk.state) {
                    .renderable => data.chunk.state = .generated,
                    .mesh_ready, .uploading, .meshing => data.chunk.dirty = true,
                    else => {},
                }
            }
        }
        self.storage.chunks_mutex.unlock();
    }

    /// Coalesce startup boundary invalidations by waiting until each generated
    /// chunk's currently-required cardinal neighbors exist before its first or
    /// replacement mesh is queued. The periodic recovery scan remains the
    /// fallback for failed generation or dropped notifications.
    fn enqueueReadyNeighborhood(self: *ChunkQueueCoordinator, cx: i32, cz: i32) void {
        const offsets = [_][2]i32{ .{ 0, 0 }, .{ 0, 1 }, .{ 0, -1 }, .{ 1, 0 }, .{ -1, 0 } };
        const neighbor_offsets = [_][2]i32{ .{ 0, 1 }, .{ 0, -1 }, .{ 1, 0 }, .{ -1, 0 } };
        const pc_x = self.last_pc_x.load(.acquire);
        const pc_z = self.last_pc_z.load(.acquire);
        const render_dist = self.effective_render_dist.load(.acquire);

        var enqueue_refs: [offsets.len]PendingMeshRef = undefined;
        var enqueue_count: usize = 0;

        self.storage.chunks_mutex.lockShared();
        for (offsets) |off| {
            const candidate_x = cx + off[0];
            const candidate_z = cz + off[1];
            const data = self.storage.chunks.get(ChunkKey{ .x = candidate_x, .z = candidate_z }) orelse continue;
            if (data.chunk.state != .generated) continue;

            var neighborhood_ready = true;
            for (neighbor_offsets) |neighbor_off| {
                const neighbor_x = candidate_x + neighbor_off[0];
                const neighbor_z = candidate_z + neighbor_off[1];
                const dx: i64 = @as(i64, neighbor_x) - pc_x;
                const dz: i64 = @as(i64, neighbor_z) - pc_z;
                const render_dist_i64: i64 = render_dist;
                if (dx * dx + dz * dz > render_dist_i64 * render_dist_i64) continue;

                const neighbor = self.storage.chunks.get(ChunkKey{ .x = neighbor_x, .z = neighbor_z });
                if (neighbor == null or !neighbor.?.chunk.state.isPublished() or !neighbor.?.chunk.generated) {
                    neighborhood_ready = false;
                    break;
                }
            }
            if (!neighborhood_ready) continue;

            enqueue_refs[enqueue_count] = .{
                .x = candidate_x,
                .z = candidate_z,
                .job_token = data.chunk.job_token,
            };
            enqueue_count += 1;
        }
        self.storage.chunks_mutex.unlockShared();

        // Enqueue outside chunks_mutex to keep lock ordering consistent with
        // drainPendingMesh (pending mutex first, then chunks_mutex).
        for (enqueue_refs[0..enqueue_count]) |ref| {
            self.enqueuePendingMesh(ref.x, ref.z, ref.job_token);
        }
    }
};

test "stale generation job resets chunk to missing" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(64, 0);
    data.chunk.state = .queued_for_generation;
    data.chunk.job_token = 7;

    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = ChunkQueueCoordinator{
        .allocator = testing.allocator,
        .storage = &storage,
        .generator = undefined,
        .atlas = undefined,
        .gen_queue = undefined,
        .mesh_queue = undefined,
        .upload_queue = .{ .ready = try RingBuffer(UploadRef).init(testing.allocator, 16) },
        .vertex_allocator = undefined,
        .gpu = &gpu,
        .max_uploads_per_frame = 8,
        .last_pc_x = std.atomic.Value(i32).init(0),
        .last_pc_z = std.atomic.Value(i32).init(0),
        .effective_render_dist = std.atomic.Value(i32).init(8),
    };
    defer coordinator.deinit();

    ChunkQueueCoordinator.processGenJob(&coordinator, .{
        .type = .chunk_generation,
        .dist_sq = 0,
        .data = .{ .chunk = .{ .x = 64, .z = 0, .job_token = 7 } },
    });

    try testing.expectEqual(Chunk.State.missing, data.chunk.state);

    data.chunk.state = .generating;
    data.chunk.pin();
    defer data.chunk.unpin();
    const duplicate = Job{
        .type = .chunk_generation,
        .dist_sq = 0,
        .data = .{ .chunk = .{ .x = 64, .z = 0, .job_token = 7 } },
    };
    ChunkQueueCoordinator.processGenJob(&coordinator, duplicate);
    coordinator.setView(64, 0, 8);
    ChunkQueueCoordinator.processGenJob(&coordinator, duplicate);
    try testing.expectEqual(Chunk.State.generating, data.chunk.state);
    try testing.expectEqual(@as(u32, 1), data.chunk.pin_count.load(.acquire));
}

test "failed mutation relight rejoins the retry queue behind waiting chunks" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const first = &(try storage.getOrCreate(0, 0)).chunk;
    const second = &(try storage.getOrCreate(1, 0)).chunk;
    first.state = .generated;
    second.state = .generated;
    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, undefined, 1, &gpu);
    defer coordinator.deinit();
    const first_key = ChunkKey{ .x = 0, .z = 0 };
    coordinator.requestRelightRetry(first_key);
    coordinator.requestRelightRetry(first_key);
    coordinator.requestRelightRetry(.{ .x = 1, .z = 0 });
    for ([_]*Chunk{ first, second, first }) |expected| {
        const next = coordinator.takeRelightRetry() orelse return error.MissingRetry;
        defer next.unpin();
        try testing.expectEqual(expected, next);
        if (next == first) coordinator.requestRelightRetry(first_key);
    }
    const last = coordinator.takeRelightRetry() orelse return error.MissingRetry;
    defer last.unpin();
    try testing.expectEqual(first, last);
    try testing.expect(coordinator.takeRelightRetry() == null);
}

test "saved arrival relight failure keeps the chunk unpublished until a rescan retries it" {
    const testing = std.testing;
    const fs = @import("fs");
    var tmp = testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = fs.Dir{ .inner = tmp.dir };
    var base_buf: [fs.max_path_bytes]u8 = undefined;
    const base = try dir.realpath(".", &base_buf);
    var path_buf: [fs.max_path_bytes]u8 = undefined;
    const path = try std.fmt.bufPrint(&path_buf, "{s}/relight-retry", .{base});
    const saves = try SaveManager.init(testing.allocator, path, "relight-retry", 0, "flat");
    defer saves.deinit();
    var saved = Chunk.init(0, 0);
    saved.fill(.stone);
    saved.setBlock(1, 4, 4, .torch);
    saved.setBlock(world_core.CHUNK_SIZE_X - 1, 4, world_core.CHUNK_SIZE_Z - 1, .torch);
    saved.generated = true;
    saved.lighting_valid = true;
    saved.pin();
    saves.enqueueSave(&saved);
    saved.unpin();
    try testing.expectEqual(@as(usize, 0), saves.flush().len);

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const data = try storage.getOrCreate(0, 0);
    const east = &(try storage.getOrCreate(1, 0)).chunk;
    const diagonal = &(try storage.getOrCreate(1, 1)).chunk;
    for ([_]*Chunk{ east, diagonal }) |chunk| {
        chunk.fill(.stone);
        chunk.generated = true;
        chunk.state = .renderable;
    }
    east.setBlock(0, 4, world_core.CHUNK_SIZE_Z - 1, .air);
    diagonal.setBlock(0, 4, 0, .air);
    diagonal.dirty = false;
    var gen_queue = JobQueue.init(testing.allocator);
    defer gen_queue.deinit();
    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, &gen_queue, undefined, undefined, 1, &gpu);
    defer coordinator.deinit();
    coordinator.setSaveManager(saves);
    const movement = struct {
        pub fn priorityWeight(_: @This(), _: i32, _: i32) f32 {
            return 1;
        }
    }{};
    _ = try coordinator.scanForMissingChunks(0, 0, 0, movement);
    var failing = testing.FailingAllocator.init(testing.allocator, .{ .fail_index = 0 });
    coordinator.allocator = failing.allocator();
    ChunkQueueCoordinator.processGenJob(&coordinator, gen_queue.pop().?);
    try testing.expectEqual(Chunk.State.missing, data.chunk.state);
    try testing.expect(!data.chunk.generated and !data.chunk.isPinned());
    try testing.expect(coordinator.takeMissingRescanRequest());
    try testing.expectEqual(@as(u64, 0), coordinator.chunks_generated_total.load(.acquire));

    coordinator.allocator = testing.allocator;
    coordinator.restartMissingScan();
    _ = try coordinator.scanForMissingChunks(0, 0, 0, movement);
    ChunkQueueCoordinator.processGenJob(&coordinator, gen_queue.pop().?);
    try testing.expectEqual(Chunk.State.generated, data.chunk.state);
    try testing.expect(data.chunk.generated and data.chunk.lighting_valid);
    try testing.expect(data.chunk.getLight(1, 4, 4).getBlockLightB() > 0);
    try testing.expectEqual(@as(u64, 1), coordinator.chunks_generated_total.load(.acquire));
    try testing.expect(diagonal.getLight(0, 4, 0).getBlockLightB() > 0);
    try testing.expectEqual(Chunk.State.generated, diagonal.state);
    for (coordinator.pending_mesh_incoming.items) |ref| {
        if (ref.x == 1 and ref.z == 1) {
            try testing.expectEqual(diagonal.job_token, ref.job_token);
            break;
        }
    } else return error.DiagonalMeshNotQueued;
}

test "saved and freshly generated chunks restore seam light in either arrival order" {
    const testing = std.testing;
    const fs = @import("fs");
    var tmp = testing.tmpDir(.{});
    defer tmp.cleanup();
    var path_buf: [fs.max_path_bytes]u8 = undefined;
    const dir = fs.Dir{ .inner = tmp.dir };
    const path = try dir.realpath(".", &path_buf);
    const saves = try SaveManager.init(testing.allocator, path, "seam-arrivals", 0, "flat");
    defer saves.deinit();
    const generator = try @import("world-worldgen").createGeneratorById("flat", 0, testing.allocator);
    defer generator.deinit(testing.allocator);

    const y = world_core.CHUNK_SIZE_Y - 2;
    var saved = Chunk.init(1, 0);
    saved.fill(.stone);
    saved.setBlock(0, y, 4, .air);
    saved.setBlock(1, y, 4, .air);
    saved.setSkyLight(0, y, 4, world_core.MAX_LIGHT - 1);
    saved.setSkyLight(1, y, 4, world_core.MAX_LIGHT - 2);
    saved.generated = true;
    saved.lighting_valid = true;
    saved.pin();
    saves.enqueueSave(&saved);
    saved.unpin();
    try testing.expectEqual(@as(usize, 0), saves.flush().len);

    var reference = ChunkStorage.init(testing.allocator);
    defer reference.deinitWithoutRHI();
    const expected_source = &(try reference.getOrCreate(0, 0)).chunk;
    try generator.generate(expected_source, null);
    expected_source.state = .generated;
    const expected_receiver = &(try reference.getOrCreate(1, 0)).chunk;
    expected_receiver.* = saved;
    expected_receiver.state = .generated;
    var lighting = WorldLightingEngine.init(&reference, testing.allocator);
    try lighting.recomputeArea(0, 0, 0, 0);
    try testing.expectEqual(@as(u4, world_core.MAX_LIGHT - 2), expected_receiver.getSkyLight(1, y, 4));

    for ([_][2]i32{ .{ 1, 0 }, .{ 0, 1 } }) |order| {
        var storage = ChunkStorage.init(testing.allocator);
        defer storage.deinitWithoutRHI();
        var gen_queue = JobQueue.init(testing.allocator);
        defer gen_queue.deinit();
        var gpu = GpuAccelerationCoordinator.init(null, null);
        var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, generator, undefined, &gen_queue, undefined, undefined, 1, &gpu);
        defer coordinator.deinit();
        coordinator.setSaveManager(saves);
        coordinator.setView(0, 0, 2);
        for (order) |cx| {
            const chunk = &(try storage.getOrCreate(cx, 0)).chunk;
            chunk.state = .queued_for_generation;
            ChunkQueueCoordinator.processGenJob(&coordinator, .{
                .type = .chunk_generation,
                .data = .{ .chunk = .{ .x = cx, .z = 0, .job_token = chunk.job_token } },
            });
            try testing.expectEqual(Chunk.State.generated, chunk.state);
            if (cx == 1 and order[0] == 1 and storage.get(0, 0) == null) {
                try testing.expectEqual(@as(u4, 0), chunk.getSkyLight(1, y, 4));
                chunk.state = .renderable;
                chunk.dirty = false;
            }
        }
        const source = &storage.get(0, 0).?.chunk;
        const receiver = &storage.get(1, 0).?.chunk;
        try testing.expectEqualSlices(world_core.PackedLight, &expected_source.light, &source.light);
        try testing.expectEqualSlices(world_core.PackedLight, &expected_receiver.light, &receiver.light);
        if (order[0] == 1) {
            for (coordinator.pending_mesh_incoming.items) |ref| {
                if (ref.x == 1 and ref.z == 0 and ref.job_token == receiver.job_token) break;
            } else return error.ReceiverMeshNotQueued;
        }
    }
}

test "paused generation remains excluded from relights and rescan until its worker unpins" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const arriving = &(try storage.getOrCreate(0, 0)).chunk;
    const neighbor = &(try storage.getOrCreate(1, 0)).chunk;
    arriving.fill(.stone);
    arriving.generated = true;
    arriving.state = .generating;
    arriving.setBlock(world_core.CHUNK_SIZE_X - 1, 4, 4, .torch);
    const old_token = arriving.job_token;
    arriving.pin();
    var worker_pinned = true;
    defer if (worker_pinned) arriving.unpin();
    neighbor.fill(.stone);
    neighbor.generated = true;
    neighbor.state = .generated;
    neighbor.setBlock(0, 4, 4, .air);
    var gen_queue = JobQueue.init(testing.allocator);
    defer gen_queue.deinit();
    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, &gen_queue, undefined, undefined, 1, &gpu);
    defer coordinator.deinit();
    coordinator.resetPausedChunks();
    try testing.expectEqual(Chunk.State.missing, arriving.state);
    try testing.expect(arriving.generated);

    var lighting = WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(1, 0, 0, 4);
    try testing.expectEqual(@as(u4, 0), neighbor.getBlockLight(0, 4, 4));
    {
        storage.lighting_mutex.lock();
        defer storage.lighting_mutex.unlock();
        try testing.expect((try lighting.reconcileChunkArrivalLocked(arriving, old_token)) == null);
    }
    const movement = struct {
        pub fn priorityWeight(_: @This(), _: i32, _: i32) f32 {
            return 1;
        }
    }{};
    _ = try coordinator.scanForMissingChunks(0, 0, 1, movement);
    // The east neighbor is already generated; discovery still queues the
    // other three cardinal chunks after skipping the pinned center.
    try testing.expectEqual(@as(usize, 3), gen_queue.count());
    try testing.expect(!coordinator.takeMissingRescanRequest());
    gen_queue.clear();
    arriving.unpin();
    worker_pinned = false;
    coordinator.restartMissingScan();
    _ = try coordinator.scanForMissingChunks(0, 0, 0, movement);
    try testing.expectEqual(Chunk.State.queued_for_generation, arriving.state);
    try testing.expectEqual(@as(usize, 1), gen_queue.count());
    try testing.expect(gen_queue.pop().?.data.chunk.job_token != old_token);
}

test "CPU upload completion requeues a mesh invalidated by a saved arrival" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const arriving = &(try storage.getOrCreate(0, 0)).chunk;
    const uploading = try storage.getOrCreate(1, 0);
    arriving.fill(.stone);
    arriving.generated = true;
    arriving.state = .generating;
    arriving.setBlock(world_core.CHUNK_SIZE_X - 1, 4, 4, .torch);
    uploading.chunk.fill(.stone);
    uploading.chunk.setBlock(0, 4, 4, .air);
    uploading.chunk.generated = true;
    uploading.chunk.state = .uploading;
    uploading.chunk.dirty = false;
    uploading.render.mesh.ready = true;
    const previous_mesh = world_meshing.VertexAllocation{ .offset = 16, .count = 6, .handle = 0 };
    uploading.render.mesh.solid_allocation = previous_mesh;
    defer uploading.render.mesh.solid_allocation = null;
    const token = uploading.chunk.job_token;

    var gpu = GpuAccelerationCoordinator.init(null, null);
    var vertices: GlobalVertexAllocator = undefined;
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, &vertices, 1, &gpu);
    defer coordinator.deinit();
    // Even an empty replacement must not retire the live solid allocation.
    const staged = uploading.render.mesh.stageUpload(&vertices);
    try testing.expect(staged != null);
    // Run the saved-arrival commit between the simulated upload and its
    // publication. No GPU is needed to check the publication transition.
    {
        var lighting = WorldLightingEngine.init(&storage, testing.allocator);
        storage.lighting_mutex.lock();
        defer storage.lighting_mutex.unlock();
        try testing.expect((try lighting.reconcileChunkArrivalLocked(arriving, arriving.job_token)) != null);
    }
    try testing.expect(uploading.chunk.getLight(0, 4, 4).getBlockLightB() > 0);
    const key = ChunkKey{ .x = 1, .z = 0 };
    try testing.expect(coordinator.tryFinishCpuUpload(.{ .ref = .{ .key = key, .job_token = token -% 1 }, .expected = uploading, .staged = .{} }));
    try testing.expectEqual(Chunk.State.uploading, uploading.chunk.state);
    try testing.expect(coordinator.tryFinishCpuUpload(.{ .ref = .{ .key = key, .job_token = token }, .expected = uploading, .staged = staged }));
    try testing.expectEqual(Chunk.State.generated, uploading.chunk.state);
    try testing.expectEqual(@as(usize, 1), coordinator.pending_mesh_incoming.items.len);
    try testing.expectEqual(token, coordinator.pending_mesh_incoming.items[0].job_token);
    try testing.expectEqual(@as(u64, 0), coordinator.chunks_uploaded_total.load(.acquire));
    try testing.expectEqual(previous_mesh, uploading.render.mesh.solid_allocation.?);
    try testing.expect(uploading.render.mesh.ready);
}

test "CPU upload contention retains one transfer until publication, invalidation, pause or shutdown" {
    const testing = std.testing;
    const rhi = @import("engine-rhi").rhi;
    const Device = struct {
        writes: usize = 0,

        fn createBuffer(_: *anyopaque, _: usize, _: rhi.BufferUsage) rhi.RhiError!rhi.BufferHandle {
            return 1;
        }
        fn updateBuffer(ctx: *anyopaque, _: rhi.BufferHandle, _: usize, _: []const u8) rhi.RhiError!void {
            const device: *@This() = @ptrCast(@alignCast(ctx));
            device.writes += 1;
        }
        fn destroyBuffer(_: *anyopaque, _: rhi.BufferHandle) void {}
        fn getFrameIndex(_: *anyopaque) usize {
            return 0;
        }
    };
    var factory: rhi.IResourceFactory.VTable = undefined;
    factory.createBuffer = Device.createBuffer;
    factory.updateBuffer = Device.updateBuffer;
    factory.destroyBuffer = Device.destroyBuffer;
    var query: rhi.IDeviceQuery.VTable = undefined;
    query.getFrameIndex = Device.getFrameIndex;

    const Outcome = enum { publish, stale, pause, shutdown };
    for ([_]Outcome{ .publish, .stale, .pause, .shutdown }) |outcome| {
        var device = Device{};
        var vertices = try GlobalVertexAllocator.init(testing.allocator, .{ .factory = .{ .ptr = &device, .vtable = &factory } }, .{ .ptr = &device, .vtable = &query }, 1);
        defer vertices.deinit();
        var storage = ChunkStorage.init(testing.allocator);
        defer storage.deinit(&vertices);
        var gpu = GpuAccelerationCoordinator.init(null, null);
        var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, &vertices, 2, &gpu);
        var running = true;
        defer if (running) coordinator.deinit();
        const first = try storage.getOrCreate(0, 0);
        const second = try storage.getOrCreate(1, 0);
        for ([_]*world_meshing.ChunkData{ first, second }) |data| {
            data.chunk.state = .mesh_ready;
            data.chunk.dirty = false;
            data.render.mesh.pending_solid = try testing.allocator.alloc(rhi.Vertex, 3);
            @memset(data.render.mesh.pending_solid.?, std.mem.zeroes(rhi.Vertex));
            coordinator.enqueuePendingUpload(data.chunk.chunk_x, data.chunk.chunk_z);
        }
        const previous = try vertices.reserve(6);
        first.render.mesh.solid_allocation = previous;
        first.render.mesh.ready = true;
        coordinator.processChunkStates(0, 0, 2, 1);
        {
            storage.lighting_mutex.lock();
            defer storage.lighting_mutex.unlock();
            coordinator.processUploads();
            // A recovery frame during the same write must neither rebuild
            // the retained transfer nor consume the other chunk's vertices.
            coordinator.processChunkStates(0, 0, 2, RECOVERY_SCAN_PERIOD);
            coordinator.processUploads();
            try testing.expectEqual(@as(usize, 1), device.writes);
            try testing.expectEqual(@as(usize, 2), coordinator.upload_queue.count());
            try testing.expect(first.render.mesh.pending_solid == null);
            try testing.expect(second.render.mesh.pending_solid != null);
            try testing.expectEqual(previous, first.render.mesh.solid_allocation.?);
            try testing.expectEqual(@as(usize, 0), vertices.deferred_frees[1].items.len);
            if (outcome == .stale) {
                storage.chunks_mutex.lock();
                defer storage.chunks_mutex.unlock();
                storage.renewJobTokenLocked(&first.chunk);
            }
        }
        {
            storage.chunks_mutex.lock();
            defer storage.chunks_mutex.unlock();
            coordinator.processUploads();
            try testing.expectEqual(@as(usize, 2), coordinator.upload_queue.count());
        }
        const staged = coordinator.upload_queue.pending_cpu.?.staged.?.solid.?;
        switch (outcome) {
            .publish, .stale => {
                coordinator.processUploads();
                try testing.expectEqual(Chunk.State.renderable, second.chunk.state);
                try testing.expectEqual(@as(usize, 2), device.writes);
                try testing.expectEqual(@as(usize, 0), coordinator.upload_queue.count());
                if (outcome == .publish) {
                    try testing.expectEqual(Chunk.State.renderable, first.chunk.state);
                    try testing.expectEqual(staged, first.render.mesh.solid_allocation.?);
                } else {
                    try testing.expectEqual(Chunk.State.uploading, first.chunk.state);
                }
            },
            .pause => {
                coordinator.resetPausedChunks();
                try testing.expectEqual(Chunk.State.generated, first.chunk.state);
                try testing.expectEqual(Chunk.State.generated, second.chunk.state);
                try testing.expectEqual(@as(usize, 0), coordinator.upload_queue.count());
            },
            .shutdown => {
                coordinator.deinit();
                running = false;
            },
        }
        if (outcome != .publish) try testing.expectEqual(previous, first.render.mesh.solid_allocation.?);
        // Publication retires the old live mesh. Every cancellation retires
        // exactly the staged ranges and preserves the old live mesh.
        try testing.expectEqualSlices(world_meshing.VertexAllocation, &.{if (outcome == .publish) previous else staged}, vertices.deferred_frees[1].items);
    }
}

test "deferred GPU upload preserves a newer remesh transition" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    data.chunk.state = .uploading;
    data.chunk.dirty = true;
    const captured_token = data.chunk.job_token;

    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, undefined, 1, &gpu);
    defer coordinator.deinit();
    coordinator.requestDirtyRemesh(0, 0);
    coordinator.deferGpuUpload(.{ .key = .{ .x = 0, .z = 0 }, .job_token = captured_token }, data);

    try testing.expectEqual(Chunk.State.generated, data.chunk.state);
    try testing.expectEqual(@as(u8, 0), data.chunk.mesh_attempts);
    try testing.expectEqual(@as(usize, 1), coordinator.pending_mesh_incoming.items.len);
    try testing.expectEqual(data.chunk.job_token, coordinator.pending_mesh_incoming.items[0].job_token);
    try testing.expectEqual(@as(usize, 0), coordinator.pending_upload_incoming.items.len);
}

test "GPU deferral retains the selected upload without waiting on a storage writer" {
    const testing = std.testing;
    const rhi = @import("engine-rhi").rhi;
    const Device = struct {
        storage: *ChunkStorage,
        writes: usize = 0,
        fn createBuffer(_: *anyopaque, _: usize, _: rhi.BufferUsage) rhi.RhiError!rhi.BufferHandle {
            return 1;
        }
        fn destroyBuffer(_: *anyopaque, _: rhi.BufferHandle) void {}
        fn updateBuffer(raw: *anyopaque, _: rhi.BufferHandle, _: usize, _: []const u8) rhi.RhiError!void {
            const self: *@This() = @ptrCast(@alignCast(raw));
            // Reproduce a writer acquiring the lock after selection but
            // before queueGpuMesh reports deferral.
            if (self.writes == 0) self.storage.chunks_mutex.lock();
            self.writes += 1;
        }
    };
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var device = Device{ .storage = &storage };
    var factory: rhi.IResourceFactory.VTable = undefined;
    factory.createBuffer = Device.createBuffer;
    factory.destroyBuffer = Device.destroyBuffer;
    factory.updateBuffer = Device.updateBuffer;
    const blocks = try world_meshing.GpuBlockBuffer.init(testing.allocator, .{ .factory = .{ .ptr = &device, .vtable = &factory } }, 1);
    defer blocks.deinit();
    var mesher: @import("gpu_mesher.zig").GpuMesher = undefined;
    mesher.allocator = testing.allocator;
    mesher.mesh_queue = .empty;
    defer mesher.mesh_queue.deinit(testing.allocator);
    mesher.available = false;
    var gpu = GpuAccelerationCoordinator.init(blocks, &mesher);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, undefined, 4, &gpu);
    defer coordinator.deinit();
    const data = try storage.getOrCreate(0, 0);
    data.chunk.state = .mesh_ready;
    coordinator.enqueuePendingUpload(0, 0);
    coordinator.drainPendingUpload();
    coordinator.processUploads();
    try testing.expectEqual(@as(usize, 1), device.writes);
    storage.chunks_mutex.unlock();
    try testing.expectEqual(Chunk.State.uploading, data.chunk.state);
    try testing.expectEqual(@as(u8, 0), data.chunk.mesh_attempts);
    try testing.expectEqual(data.chunk.job_token, coordinator.upload_queue.ready.peek().?.job_token);
    try testing.expectEqual(@as(usize, 0), coordinator.pending_upload_incoming.items.len);

    coordinator.processUploads();
    try testing.expectEqual(Chunk.State.mesh_ready, data.chunk.state);
    try testing.expectEqual(@as(u8, 1), data.chunk.mesh_attempts);
    mesher.available = true;
    coordinator.drainPendingUpload();
    coordinator.processUploads();
    try testing.expectEqual(@as(usize, 3), device.writes);
    try testing.expectEqual(@as(usize, 0), coordinator.upload_queue.count());
    try testing.expectEqual(@as(usize, 1), mesher.mesh_queue.items.len);
    try testing.expectEqual(data.chunk.job_token, mesher.mesh_queue.items[0].job_token);
}

test "pause and upload recovery invalidate submitted GPU results before replacement upload" {
    const testing = std.testing;
    const GpuRequest = @import("gpu_mesher.zig").ChunkMeshRequest;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, undefined, 1, &gpu);
    defer coordinator.deinit();
    for ([_]bool{ true, false }) |pause| {
        data.chunk.state = .uploading;
        const old = GpuRequest{ .cx = 0, .cz = 0, .gpu_slot = 1, .job_token = data.chunk.job_token };
        try testing.expect(old.matchesUpload(&data.chunk));
        if (pause) {
            coordinator.resetPausedChunks();
        } else {
            coordinator.processChunkStates(0, 0, 1, RECOVERY_SCAN_PERIOD);
            try testing.expectEqual(data.chunk.job_token, coordinator.pending_mesh_incoming.items[0].job_token);
        }
        try testing.expectEqual(Chunk.State.generated, data.chunk.state);
        data.chunk.state = .mesh_ready;
        coordinator.enqueuePendingUpload(0, 0);
        coordinator.drainPendingUpload();
        try testing.expectEqual(Chunk.State.uploading, data.chunk.state);
        const replacement = GpuRequest{ .cx = 0, .cz = 0, .gpu_slot = 1, .job_token = data.chunk.job_token };
        try testing.expect(!old.matchesUpload(&data.chunk));
        try testing.expect(replacement.matchesUpload(&data.chunk));
    }
}

test "stale mesh job resets chunk to generated" {
    const testing = std.testing;

    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(64, 0);
    data.chunk.state = .meshing;
    data.chunk.generated = true;
    data.chunk.job_token = 11;

    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = ChunkQueueCoordinator{
        .allocator = testing.allocator,
        .storage = &storage,
        .generator = undefined,
        .atlas = undefined,
        .gen_queue = undefined,
        .mesh_queue = undefined,
        .upload_queue = .{ .ready = try RingBuffer(UploadRef).init(testing.allocator, 16) },
        .vertex_allocator = undefined,
        .gpu = &gpu,
        .max_uploads_per_frame = 8,
        .last_pc_x = std.atomic.Value(i32).init(0),
        .last_pc_z = std.atomic.Value(i32).init(0),
        .effective_render_dist = std.atomic.Value(i32).init(8),
    };
    defer coordinator.deinit();

    ChunkQueueCoordinator.processMeshJob(&coordinator, .{
        .type = .chunk_meshing,
        .dist_sq = 0,
        .data = .{ .chunk = .{ .x = 64, .z = 0, .job_token = 11 } },
    });

    try testing.expectEqual(Chunk.State.generated, data.chunk.state);
}

test "CPU mesh builds allow foreground edits and publish only current inputs" {
    const testing = std.testing;
    const DuringBuild = struct {
        const Change = enum { distant_edit, neighbor_edit, neighbor_light, publish_north, supersede };
        storage: *ChunkStorage,
        change: ?Change = null,
        applied: bool = false,

        // The private mesh makes its first allocation after input capture.
        // Interleave the edit here without timers or a blocked worker thread.
        fn alloc(ctx: *anyopaque, len: usize, alignment: std.mem.Alignment, ret_addr: usize) ?[*]u8 {
            const self: *@This() = @ptrCast(@alignCast(ctx));
            if (self.change) |change| {
                self.change = null;
                self.apply(change);
            }
            return testing.allocator.rawAlloc(len, alignment, ret_addr);
        }

        fn apply(self: *@This(), change: Change) void {
            if (!self.storage.lighting_mutex.tryLock()) return;
            self.storage.lighting_mutex.unlock();
            if (!self.storage.chunks_mutex.tryLock()) return;
            self.storage.chunks_mutex.unlock();
            switch (change) {
                .distant_edit, .neighbor_edit => {
                    var mutation = @import("world_mutation.zig").WorldMutationCoordinator.init(self.storage, testing.allocator, null, false);
                    const cx: i32 = if (change == .distant_edit) 40 else 1;
                    const edit = mutation.applyBlockMutation(cx * world_core.CHUNK_SIZE_X + 3, 4, 3, .dirt) catch unreachable;
                    self.applied = edit != null;
                },
                .neighbor_light, .publish_north, .supersede => {
                    self.storage.lighting_mutex.lock();
                    defer self.storage.lighting_mutex.unlock();
                    self.storage.chunks_mutex.lock();
                    defer self.storage.chunks_mutex.unlock();
                    switch (change) {
                        .neighbor_light => {
                            const east = &self.storage.chunks.get(.{ .x = 1, .z = 0 }).?.chunk;
                            east.setSkyLight(0, 4, 3, 12);
                            east.markLightChanged();
                        },
                        .publish_north => self.storage.chunks.get(.{ .x = 0, .z = -1 }).?.chunk.state = .generated,
                        .supersede => {
                            const center = &self.storage.chunks.get(.{ .x = 0, .z = 0 }).?.chunk;
                            self.storage.renewJobTokenLocked(center);
                            center.state = .queued_for_mesh;
                        },
                        else => unreachable,
                    }
                    self.applied = true;
                },
            }
        }

        fn free(_: *anyopaque, memory: []u8, alignment: std.mem.Alignment, ret_addr: usize) void {
            testing.allocator.rawFree(memory, alignment, ret_addr);
        }
    };
    var during: DuringBuild = .{ .storage = undefined };
    var storage = ChunkStorage.init(.{ .ptr = &during, .vtable = &.{
        .alloc = DuringBuild.alloc,
        .resize = std.mem.Allocator.noResize,
        .remap = std.mem.Allocator.noRemap,
        .free = DuringBuild.free,
    } });
    defer storage.deinitWithoutRHI();
    during.storage = &storage;
    const center = try storage.getOrCreate(0, 0);
    for ([_]i32{ 0, 1, 40 }) |cx| {
        const chunk = &(try storage.getOrCreate(cx, 0)).chunk;
        chunk.generated = true;
        chunk.state = .generated;
        chunk.setBlock(3, 4, 3, .stone);
    }
    const north = &(try storage.getOrCreate(0, -1)).chunk;
    north.generated = true;
    north.state = .generating;
    var atlas: TextureAtlas = undefined;
    atlas.tile_mappings = @splat(TextureAtlas.BlockTiles.uniform(7));
    var gpu = GpuAccelerationCoordinator.init(null, null);
    var queue = JobQueue.init(testing.allocator);
    defer queue.deinit();
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, &atlas, &queue, &queue, undefined, 8, &gpu);
    defer coordinator.deinit();

    for (std.enums.values(DuringBuild.Change)) |change| {
        center.chunk.state = .queued_for_mesh;
        const previous = center.render.mesh.pending_solid;
        const retries = coordinator.pending_mesh_incoming.items.len;
        during.change = change;
        during.applied = false;
        ChunkQueueCoordinator.processMeshJob(&coordinator, .{
            .type = .chunk_meshing,
            .dist_sq = 0,
            .data = .{ .chunk = .{ .x = 0, .z = 0, .job_token = center.chunk.job_token } },
        });
        try testing.expect(during.applied);
        try testing.expectEqual(@as(usize, 1), coordinator.pending_upload_incoming.items.len);
        if (change == .distant_edit) {
            try testing.expectEqual(Chunk.State.mesh_ready, center.chunk.state);
            try testing.expect(center.render.mesh.pending_solid.?.len > 0);
        } else {
            try testing.expectEqual(previous.?.ptr, center.render.mesh.pending_solid.?.ptr);
            const superseded = change == .supersede;
            try testing.expectEqual(if (superseded) Chunk.State.queued_for_mesh else Chunk.State.generated, center.chunk.state);
            try testing.expectEqual(retries + @intFromBool(!superseded), coordinator.pending_mesh_incoming.items.len);
        }
    }
}

test "runtime edits enqueue dirty renderable chunks immediately" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();

    const data = try storage.getOrCreate(0, 0);
    data.chunk.generated = true;
    data.chunk.state = .renderable;
    data.chunk.dirty = true;

    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = ChunkQueueCoordinator{
        .allocator = testing.allocator,
        .storage = &storage,
        .generator = undefined,
        .atlas = undefined,
        .gen_queue = undefined,
        .mesh_queue = undefined,
        .upload_queue = .{ .ready = try RingBuffer(UploadRef).init(testing.allocator, 16) },
        .vertex_allocator = undefined,
        .gpu = &gpu,
        .max_uploads_per_frame = 8,
    };
    defer coordinator.deinit();

    coordinator.requestDirtyRemesh(0, 0);

    try testing.expectEqual(Chunk.State.generated, data.chunk.state);
    try testing.expectEqual(@as(usize, 1), coordinator.pending_mesh_incoming.items.len);
}

test "missing chunk scan cursor covers concentric square rings without duplicates" {
    var coordinator: ChunkQueueCoordinator = undefined;
    coordinator.resetMissingScan(10, -5, 2);

    var coordinates: [25][2]i64 = undefined;
    var count: usize = 0;
    while (coordinator.nextMissingScanCoordinate(10, -5, 2)) |coordinate| {
        try std.testing.expect(count < coordinates.len);
        for (coordinates[0..count]) |previous| {
            try std.testing.expect(previous[0] != coordinate[0] or previous[1] != coordinate[1]);
        }
        coordinates[count] = coordinate;
        count += 1;
    }

    try std.testing.expectEqual(coordinates.len, count);
    try std.testing.expect(MAX_MISSING_SCAN_STEPS < @as(usize, 4096) * 4096);
}
