//! World streamer - handles asynchronous chunk loading and unloading.
//!
//! This module manages the lifecycle of chunks around the player, coordinating
//! generation, meshing, and GPU upload through a multi-threaded job system.
//!
//! ## Chunk State Machine
//!
//! Chunks flow through the following states:
//! ```
//! missing -> generating -> generated -> meshing -> mesh_ready -> uploading -> renderable
//!    ^                                                                    |
//!    |                    (dirty flag triggers remesh)                    |
//!    +--------------------------------------------------------------------+
//! ```
//!
//! - **missing**: Chunk not yet loaded or queued
//! - **generating**: Terrain generation job in progress (worker thread)
//! - **generated**: Terrain data ready, awaiting mesh job
//! - **meshing**: Mesh building job in progress (worker thread)
//! - **mesh_ready**: Mesh data built, awaiting GPU upload
//! - **uploading**: Mesh being uploaded to GPU (main thread)
//! - **renderable**: Ready for drawing
//!
//! ## Dual Queue Architecture
//!
//! The streamer uses two independent job queues with dedicated worker pools:
//! - **gen_queue** (4 workers): Terrain generation via `processGenJob`
//! - **mesh_queue** (3 workers): Mesh building via `processMeshJob`
//!
//! This separation prevents meshing from blocking generation and allows
//! independent prioritization.
//!
//! ## Thread Safety
//!
//! - ChunkStorage is protected by `chunks_mutex` (shared/exclusive locking)
//! - Workers read/write chunk data under lock protection
//! - GPU uploads happen on the main thread via `processUploads()`
//! - Never call RHI or windowing from worker threads
//!
//! ## Predictive Loading
//!
//! PlayerMovement tracking enables priority weighting based on velocity:
//! - Chunks in movement direction get lower distance weight (higher priority)
//! - Chunks behind the player get higher distance weight (lower priority)
//! - This improves perceived loading speed during fast travel

const std = @import("std");
const Vec3 = @import("engine-math").Vec3;
const world_core = @import("world-core");
const Chunk = world_core.Chunk;
const ChunkKey = world_core.ChunkKey;
const worldToChunkFromFloat = world_core.worldToChunkFromFloat;
const CHUNK_UNLOAD_BUFFER = world_core.CHUNK_UNLOAD_BUFFER;
const world_meshing = @import("world-meshing");
const ChunkStorage = world_meshing.ChunkStorage;
const NeighborChunks = world_meshing.NeighborChunks;
const engine_core = @import("engine-core");
const JobQueue = engine_core.JobQueue;
const WorkerPool = engine_core.WorkerPool;
const Generator = @import("world-worldgen").Generator;
const GlobalVertexAllocator = world_meshing.GlobalVertexAllocator;
const TextureAtlas = @import("engine-assets").TextureAtlas;
const log = @import("engine-core").log;
const SaveManager = @import("world-persistence").SaveManager;
const GpuBlockBuffer = world_meshing.GpuBlockBuffer;
const GpuMesher = @import("gpu_mesher.zig").GpuMesher;
const WorldMutationCoordinator = @import("world_mutation.zig").WorldMutationCoordinator;
const Eviction = @import("lighting_engine.zig").Eviction;
const GpuAccelerationCoordinator = @import("gpu_acceleration_coordinator.zig").GpuAccelerationCoordinator;
const ChunkQueueCoordinator = @import("chunk_queue_coordinator.zig").ChunkQueueCoordinator;
const build_options = @import("world_runtime_options");

/// Buffer distance beyond render_distance for chunk unloading.
/// Prevents thrashing when player moves near chunk boundaries.
// const CHUNK_UNLOAD_BUFFER: i32 = 1;

pub const PlayerMovement = struct {
    dir_x: f32 = 0,
    dir_z: f32 = 0,
    speed: f32 = 0,
    last_pos: Vec3 = Vec3.init(0, 0, 0),
    has_velocity: bool = false,

    pub fn update(self: *PlayerMovement, pos: Vec3, dt: f32) bool {
        if (dt <= 0.001) return false;
        const dx = pos.x - self.last_pos.x;
        const dz = pos.z - self.last_pos.z;
        self.last_pos = pos;
        const distance = @sqrt(dx * dx + dz * dz);
        self.speed = distance / dt;
        if (self.speed < 2.0) {
            self.has_velocity = false;
            return false;
        }
        const old_x = self.dir_x;
        const old_z = self.dir_z;
        self.dir_x = dx / distance;
        self.dir_z = dz / distance;
        self.has_velocity = true;
        return old_x * self.dir_x + old_z * self.dir_z < 0.707;
    }

    pub fn priorityWeight(self: PlayerMovement, chunk_dx: i32, chunk_dz: i32) f32 {
        if (!self.has_velocity) return 1.0;
        const dx: f32 = @floatFromInt(chunk_dx);
        const dz: f32 = @floatFromInt(chunk_dz);
        const distance = @sqrt(dx * dx + dz * dz);
        if (distance < 0.001) return 0.5;
        return 1.0 - (dx * self.dir_x + dz * self.dir_z) / distance * 0.5;
    }
};

pub const QueueStats = struct {
    gen_queue: usize,
    mesh_queue: usize,
    upload_queue: usize,
};

pub const WorldStreamer = struct {
    allocator: std.mem.Allocator,
    storage: *ChunkStorage,
    generator: Generator,
    atlas: *const TextureAtlas,

    gen_queue: *JobQueue,
    mesh_queue: *JobQueue,
    gen_pool: *WorkerPool,
    mesh_pool: *WorkerPool,
    queue_coordinator: ChunkQueueCoordinator,
    canceled_lighting: CanceledMutationLighting = .{},
    render_distance: i32,
    active_render_distance: i32,
    startup_stream_radius: i32,
    player_movement: PlayerMovement = .{},
    last_pc: struct { x: i32, z: i32 } = .{ .x = 0, .z = 0 },
    startup_mesh_finalized: bool = false,
    gpu_acceleration: GpuAccelerationCoordinator,

    vertex_allocator: *GlobalVertexAllocator,

    paused: bool = false,
    save_manager: ?*SaveManager = null,

    frame_counter: u64 = 0,
    has_scanned_missing_chunks: bool = false,
    last_missing_scan_pc_x: i32 = 0,
    last_missing_scan_pc_z: i32 = 0,
    last_missing_scan_render_dist: i32 = 0,
    has_processed_unloads: bool = false,
    unload_candidates: std.ArrayListUnmanaged(ChunkKey) = .empty,
    unload_discovery_cursor: ?usize = null,
    unload_job: UnloadJob = .{},
    last_unload_pc_x: i32 = 0,
    last_unload_pc_z: i32 = 0,
    last_unload_render_dist: i32 = 0,
    last_diag_generated: u64 = 0,
    last_diag_meshed: u64 = 0,
    last_diag_uploaded: u64 = 0,

    const MIN_GEN_WORKERS = 2;
    const MAX_GEN_WORKERS = 10;
    const MIN_MESH_WORKERS = 2;
    const MAX_MESH_WORKERS = 8;
    const STARTUP_RADIUS_INITIAL = 3;
    const STARTUP_RADIUS_STEP = 2;
    const STARTUP_PREFETCH_RINGS = 2;
    pub fn init(allocator: std.mem.Allocator, storage: *ChunkStorage, generator: Generator, atlas: *const TextureAtlas, render_distance: i32, vertex_allocator: *GlobalVertexAllocator, max_uploads_per_frame: usize, gpu_block_buffer: ?*GpuBlockBuffer, gpu_mesher: ?*GpuMesher) !*WorldStreamer {
        const streamer = try allocator.create(WorldStreamer);
        errdefer allocator.destroy(streamer);

        const cpu_count = std.Thread.getCpuCount() catch MIN_GEN_WORKERS + MIN_MESH_WORKERS;
        const total_budget = @max(@as(usize, 5), cpu_count -| 1);
        const foreground_budget = total_budget;
        // Generation is the dominant startup stage after coalescing boundary
        // remeshes, so allocate roughly two thirds of the foreground workers
        // to generation and the remainder to meshing.
        const gen_capacity = @max(MIN_GEN_WORKERS, foreground_budget -| MIN_MESH_WORKERS);
        const default_gen = @min(std.math.clamp((foreground_budget * 2 + 2) / 3, MIN_GEN_WORKERS, MAX_GEN_WORKERS), gen_capacity);
        const default_mesh = std.math.clamp(foreground_budget - default_gen, MIN_MESH_WORKERS, MAX_MESH_WORKERS);
        const gen_worker_count = engine_core.envInt("ZIGCRAFT_GEN_WORKERS", default_gen);
        const mesh_worker_count = engine_core.envInt("ZIGCRAFT_MESH_WORKERS", default_mesh);

        const gen_queue = try allocator.create(JobQueue);
        gen_queue.* = JobQueue.init(allocator);
        errdefer {
            gen_queue.deinit();
            allocator.destroy(gen_queue);
        }

        const mesh_queue = try allocator.create(JobQueue);
        mesh_queue.* = JobQueue.init(allocator);
        errdefer {
            mesh_queue.deinit();
            allocator.destroy(mesh_queue);
        }

        streamer.* = .{
            .allocator = allocator,
            .storage = storage,
            .generator = generator,
            .atlas = atlas,
            .gen_queue = gen_queue,
            .mesh_queue = mesh_queue,
            .gen_pool = undefined,
            .mesh_pool = undefined,
            .queue_coordinator = undefined,
            .render_distance = @max(render_distance, 2),
            .active_render_distance = @min(@max(render_distance, 2), STARTUP_RADIUS_INITIAL),
            .startup_stream_radius = @min(@max(render_distance, 2), STARTUP_RADIUS_INITIAL),
            .gpu_acceleration = GpuAccelerationCoordinator.init(gpu_block_buffer, gpu_mesher),
            .vertex_allocator = vertex_allocator,
            .last_diag_generated = 0,
            .last_diag_meshed = 0,
            .last_diag_uploaded = 0,
        };

        streamer.queue_coordinator = try ChunkQueueCoordinator.init(allocator, storage, generator, atlas, gen_queue, mesh_queue, vertex_allocator, max_uploads_per_frame, &streamer.gpu_acceleration);
        errdefer streamer.queue_coordinator.deinit();

        log.log.info("WorldStreamer workers: gen={} mesh={} (cpu={})", .{ gen_worker_count, mesh_worker_count, cpu_count });

        streamer.gen_pool = try WorkerPool.init(allocator, gen_worker_count, gen_queue, &streamer.queue_coordinator, ChunkQueueCoordinator.processGenJob);
        errdefer streamer.gen_pool.deinit();

        streamer.mesh_pool = try WorkerPool.init(allocator, mesh_worker_count, mesh_queue, &streamer.queue_coordinator, ChunkQueueCoordinator.processMeshJob);
        errdefer streamer.mesh_pool.deinit();

        try streamer.warmupInitialChunks();
        if (gpu_mesher) |mesher| mesher.setRemeshCallback(&streamer.queue_coordinator, enqueueGpuRemesh);

        return streamer;
    }

    pub fn deinit(self: *WorldStreamer) void {
        if (self.gpu_acceleration.gpu_mesher) |mesher| mesher.setRemeshCallback(null, null);
        self.gen_queue.stop();
        self.mesh_queue.stop();

        self.gen_pool.deinit();
        self.mesh_pool.deinit();
        // No frame will consume a worker proposal after the pools join. Leave
        // every chunk resident for the final save and release staging storage.
        if (self.unload_job.state.load(.acquire) == .ready) {
            for (self.unload_job.completed[0..self.unload_job.completed_count]) |*plan| {
                self.unload_job.allocator.free(plan.scratch);
                plan.chunk.unpin();
            }
        }
        self.canceled_lighting.drain(false);

        self.gen_queue.deinit();
        self.mesh_queue.deinit();
        self.allocator.destroy(self.gen_queue);
        self.allocator.destroy(self.mesh_queue);

        self.queue_coordinator.deinit();
        self.unload_candidates.deinit(self.allocator);
        self.allocator.destroy(self);
    }

    fn enqueueGpuRemesh(context: *anyopaque, cx: i32, cz: i32, job_token: u32) void {
        const coordinator: *ChunkQueueCoordinator = @ptrCast(@alignCast(context));
        coordinator.enqueuePendingMesh(cx, cz, job_token);
    }

    pub fn setPaused(self: *WorldStreamer, paused: bool) void {
        self.paused = paused;
        self.gen_queue.setPaused(paused);
        self.mesh_queue.setPaused(paused);

        if (paused) {
            self.queue_coordinator.resetPausedChunks();
        } else {
            self.canceled_lighting.drain(true);
            self.has_scanned_missing_chunks = false;
            self.has_processed_unloads = false;
        }
    }

    pub fn setRenderDistance(self: *WorldStreamer, distance: i32) void {
        const previous_active = self.active_render_distance;
        self.render_distance = @max(distance, 2);
        self.startup_stream_radius = @min(self.render_distance, @max(previous_active, STARTUP_RADIUS_INITIAL));
        self.active_render_distance = self.startup_stream_radius;
        self.startup_mesh_finalized = false;
        self.has_scanned_missing_chunks = false;
    }

    pub fn getActiveRenderDistance(self: *const WorldStreamer) i32 {
        return self.active_render_distance;
    }

    pub fn isStartupBusy(self: *WorldStreamer, target_render_dist: i32) bool {
        if (self.active_render_distance < target_render_dist) return true;
        if (self.queue_coordinator.hasInFlightWork()) return true;
        if (!self.has_scanned_missing_chunks) return true;

        const pc_x = self.last_pc.x;
        const pc_z = self.last_pc.z;
        self.storage.chunks_mutex.lockShared();
        defer self.storage.chunks_mutex.unlockShared();

        // Startup finalization only remeshes the camera neighborhood. The
        // bounded missing-chunk scan plus empty queues above proves the wider
        // disk has drained without rescanning millions of coordinates here.
        const radius_i64: i64 = 1;
        var cz = @as(i64, pc_z) - radius_i64;
        while (cz <= @as(i64, pc_z) + radius_i64) : (cz += 1) {
            var cx = @as(i64, pc_x) - radius_i64;
            while (cx <= @as(i64, pc_x) + radius_i64) : (cx += 1) {
                const dx = cx - @as(i64, pc_x);
                const dz = cz - @as(i64, pc_z);
                if (dx * dx + dz * dz > radius_i64 * radius_i64) continue;
                if (cx < std.math.minInt(i32) or cx > std.math.maxInt(i32) or cz < std.math.minInt(i32) or cz > std.math.maxInt(i32)) continue;
                const data = self.storage.chunks.get(.{ .x = @intCast(cx), .z = @intCast(cz) }) orelse return true;
                if (data.chunk.state != .renderable or !data.render.mesh.ready) return true;
            }
        }
        return false;
    }

    fn warmupInitialChunks(self: *WorldStreamer) !void {
        // Keep only the center chunk on the synchronous startup path. The
        // normal prioritized worker pipeline fills the surrounding ring after
        // the first frame instead of serially generating and meshing nine
        // chunks before the world can appear.
        const warmup_radius: i32 = 0;

        var cz: i32 = -warmup_radius;
        while (cz <= warmup_radius) : (cz += 1) {
            var cx: i32 = -warmup_radius;
            while (cx <= warmup_radius) : (cx += 1) {
                const data = try self.storage.getOrCreate(cx, cz);
                if (data.chunk.generated) continue;

                generateWarmupChunk(self.generator, &data.chunk) catch |err| {
                    log.log.warn("STARTUP_WARMUP_GEN_FAILED: ({},{}) {}", .{ cx, cz, err });
                };
            }
        }

        cz = -warmup_radius;
        while (cz <= warmup_radius) : (cz += 1) {
            var cx: i32 = -warmup_radius;
            while (cx <= warmup_radius) : (cx += 1) {
                const data = self.storage.get(cx, cz) orelse continue;
                if (!data.chunk.generated) continue;

                const neighbors = NeighborChunks{
                    .north = if (self.storage.get(cx, cz - 1)) |n| &n.chunk else null,
                    .south = if (self.storage.get(cx, cz + 1)) |s| &s.chunk else null,
                    .east = if (self.storage.get(cx + 1, cz)) |e| &e.chunk else null,
                    .west = if (self.storage.get(cx - 1, cz)) |w| &w.chunk else null,
                };

                data.render.mesh.buildWithNeighbors(&data.chunk, neighbors, self.atlas) catch |err| {
                    log.log.warn("STARTUP_WARMUP_MESH_FAILED: ({},{}) {}", .{ cx, cz, err });
                    data.chunk.state = .generated;
                    continue;
                };

                data.chunk.state = .mesh_ready;
                data.render.mesh.upload(self.vertex_allocator);
                if (data.render.mesh.ready) {
                    data.chunk.state = .renderable;
                    data.chunk.dirty = false;
                    _ = self.queue_coordinator.chunks_uploaded_total.fetchAdd(1, .monotonic);
                } else {
                    data.chunk.state = .generated;
                }
            }
        }
    }

    pub fn setSaveManager(self: *WorldStreamer, sm: ?*SaveManager) void {
        self.save_manager = sm;
        self.queue_coordinator.setSaveManager(sm);
    }

    pub fn requestDirtyRemesh(self: *WorldStreamer, center_cx: i32, center_cz: i32) void {
        self.queue_coordinator.requestDirtyRemesh(center_cx, center_cz);
    }

    pub fn enqueueMutationLighting(self: *WorldStreamer, mutation: *WorldMutationCoordinator, result: WorldMutationCoordinator.MutationResult) !void {
        if (result.lighting_update == .none) {
            self.requestDirtyRemesh(result.chunk_x, result.chunk_z);
            return;
        }

        const queued = try queueMutationLighting(self.mesh_queue, &self.canceled_lighting, &self.queue_coordinator, mutation, result);
        if (!queued) {
            try self.finishMutationLighting(mutation, result);
        }
    }

    pub fn finishMutationLighting(self: *WorldStreamer, mutation: *WorldMutationCoordinator, result: WorldMutationCoordinator.MutationResult) !void {
        try updateAndScheduleMutationLighting(&self.queue_coordinator, mutation, result);
    }

    pub fn updateFrame(self: *WorldStreamer, player_pos: Vec3, dt: f32) !void {
        if (self.paused) return;

        self.frame_counter += 1;
        const pc = worldToChunkFromFloat(player_pos.x, player_pos.z);
        self.updateUnloadView(.{ .x = pc.chunk_x, .z = pc.chunk_z });
        self.finishUnloadJob();
        self.canceled_lighting.drain(true);
        enqueueRelightRetry(self.mesh_queue, &self.canceled_lighting, &self.queue_coordinator);

        self.updateStreaming(player_pos, dt) catch |err| {
            log.log.warn("updateStreaming error (non-fatal): {}", .{err});
        };
        self.queue_coordinator.processUploads();
        const unload_render_dist = self.render_distance;
        const needs_unload_scan = !self.has_processed_unloads or
            self.last_unload_pc_x != pc.chunk_x or
            self.last_unload_pc_z != pc.chunk_z or
            self.last_unload_render_dist != unload_render_dist or
            self.frame_counter % 60 == 0;
        if (needs_unload_scan) {
            self.processUnloads(.{ .x = pc.chunk_x, .z = pc.chunk_z }) catch |err| {
                log.log.warn("processUnloads error (non-fatal): {}", .{err});
                self.has_processed_unloads = false;
            };
        }
        if (self.frame_counter % 300 == 0) {
            self.logChunkStateSummary();
        }
    }

    fn updateUnloadView(self: *WorldStreamer, center: ChunkKey) void {
        self.unload_job.view_mutex.lock();
        defer self.unload_job.view_mutex.unlock();
        self.unload_job.view = UnloadView.init(center, self.render_distance);
    }

    fn logChunkStateSummary(self: *WorldStreamer) void {
        self.storage.chunks_mutex.lockShared();
        defer self.storage.chunks_mutex.unlockShared();

        var counts = [_]u32{0} ** 10;
        var renderable_no_alloc: u32 = 0;
        var renderable_not_ready: u32 = 0;
        var total: u32 = 0;

        var iter = self.storage.iteratorUnsafe();
        while (iter.next()) |entry| {
            const data = entry.value_ptr.*;
            total += 1;
            switch (data.chunk.state) {
                .missing => counts[0] += 1,
                .queued_for_generation => counts[1] += 1,
                .generating => counts[2] += 1,
                .generated => counts[3] += 1,
                .queued_for_mesh => counts[4] += 1,
                .meshing => counts[5] += 1,
                .mesh_ready => counts[6] += 1,
                .uploading => counts[7] += 1,
                .renderable => {
                    counts[8] += 1;
                    if (data.render.mesh.solid_allocation == null and data.render.mesh.cutout_allocation == null and data.render.mesh.fluid_allocation == null) {
                        renderable_no_alloc += 1;
                    }
                    if (!data.render.mesh.ready) {
                        renderable_not_ready += 1;
                    }
                },
                .unloading => counts[9] += 1,
            }
        }

        if (build_options.startup_diagnostic_seconds == 0) {
            log.log.info("CHUNK_STATES [frame={}]: total={} | missing={} qgen={} gen={} gentd={} qmesh={} meshing={} mready={} uploading={} renderable={} unloading={} | no_alloc={} not_ready={}", .{
                self.frame_counter,  total,
                counts[0],           counts[1],
                counts[2],           counts[3],
                counts[4],           counts[5],
                counts[6],           counts[7],
                counts[8],           counts[9],
                renderable_no_alloc, renderable_not_ready,
            });

            if (renderable_no_alloc > 0) {
                log.log.warn("  {} chunks renderable with no allocations (max 3 recovery attempts)", .{renderable_no_alloc});
            }
        }
    }

    fn updateStreaming(self: *WorldStreamer, player_pos: Vec3, dt: f32) !void {
        self.gpu_acceleration.refreshForceCpuMeshing(self.frame_counter, self.storage);

        _ = self.player_movement.update(player_pos, dt);
        const pc = worldToChunkFromFloat(player_pos.x, player_pos.z);
        const moved = pc.chunk_x != self.last_pc.x or pc.chunk_z != self.last_pc.z;
        self.last_pc = .{ .x = pc.chunk_x, .z = pc.chunk_z };
        if (moved) {
            self.gen_queue.updatePlayerPos(pc.chunk_x, pc.chunk_z) catch {};
            self.mesh_queue.updatePlayerPos(pc.chunk_x, pc.chunk_z) catch {};
        }
        if (self.startup_stream_radius < self.render_distance and self.frame_counter % 10 == 0 and !self.queue_coordinator.hasInFlightWork()) {
            self.startup_stream_radius = @min(self.render_distance, self.startup_stream_radius + STARTUP_RADIUS_STEP);
        }
        self.active_render_distance = self.startup_stream_radius;
        const stream_dist = @min(self.render_distance, self.active_render_distance + STARTUP_RADIUS_STEP * STARTUP_PREFETCH_RINGS);
        const frame = .{ .pc_x = pc.chunk_x, .pc_z = pc.chunk_z, .stream_dist = stream_dist, .movement = self.player_movement };
        self.queue_coordinator.setView(frame.pc_x, frame.pc_z, frame.stream_dist);

        if (self.frame_counter % 600 == 0) {
            self.logMissingChunkDiagnostic(frame.pc_x, frame.pc_z);
        }

        // The required chunk set changes only after crossing a chunk boundary or
        // changing view distance. A periodic scan remains as a safety net for a
        // failed queue insertion without taking the storage writer lock every frame.
        const missing_rescan_requested = self.queue_coordinator.takeMissingRescanRequest();
        if (missing_rescan_requested) self.queue_coordinator.restartMissingScan();
        const needs_missing_scan = missing_rescan_requested or
            !self.has_scanned_missing_chunks or
            self.last_missing_scan_pc_x != frame.pc_x or
            self.last_missing_scan_pc_z != frame.pc_z or
            self.last_missing_scan_render_dist != frame.stream_dist or
            self.frame_counter % 60 == 0;
        if (needs_missing_scan) {
            self.has_scanned_missing_chunks = self.queue_coordinator.scanForMissingChunks(frame.pc_x, frame.pc_z, frame.stream_dist, frame.movement) catch |err| result: {
                log.log.warn("scanForMissingChunks error (non-fatal): {}", .{err});
                break :result false;
            };
            self.last_missing_scan_pc_x = frame.pc_x;
            self.last_missing_scan_pc_z = frame.pc_z;
            self.last_missing_scan_render_dist = frame.stream_dist;
        }
        self.queue_coordinator.processChunkStates(frame.pc_x, frame.pc_z, frame.stream_dist, self.frame_counter);
        if (!self.startup_mesh_finalized and !self.isStartupBusy(self.render_distance)) {
            self.finalizeStartupArea(frame.pc_x, frame.pc_z, 1);
            self.startup_mesh_finalized = true;
        }
    }

    fn finalizeStartupArea(self: *WorldStreamer, pc_x: i32, pc_z: i32, radius: i32) void {
        var cz = pc_z - radius;
        while (cz <= pc_z + radius) : (cz += 1) {
            var cx = pc_x - radius;
            while (cx <= pc_x + radius) : (cx += 1) {
                self.finalizeChunkMesh(cx, cz);
            }
        }
    }

    fn finalizeChunkMesh(self: *WorldStreamer, cx: i32, cz: i32) void {
        self.storage.lighting_mutex.lockShared();
        defer self.storage.lighting_mutex.unlockShared();
        self.storage.chunks_mutex.lock();
        const chunk_data = self.storage.chunks.get(.{ .x = cx, .z = cz }) orelse {
            self.storage.chunks_mutex.unlock();
            return;
        };

        // Claim mesh ownership through the same state machine used by workers.
        // Pins prevent eviction, but do not prevent a queued worker from
        // mutating the mesh concurrently.
        const previous_state = chunk_data.chunk.state;
        if (previous_state != .generated and previous_state != .renderable) {
            self.storage.chunks_mutex.unlock();
            return;
        }
        chunk_data.chunk.state = .meshing;

        chunk_data.chunk.pin();
        const neighbors = NeighborChunks{
            .north = self.storage.pinMeshNeighborLocked(.{ .x = cx, .z = cz - 1 }),
            .south = self.storage.pinMeshNeighborLocked(.{ .x = cx, .z = cz + 1 }),
            .east = self.storage.pinMeshNeighborLocked(.{ .x = cx + 1, .z = cz }),
            .west = self.storage.pinMeshNeighborLocked(.{ .x = cx - 1, .z = cz }),
        };
        self.storage.chunks_mutex.unlock();

        defer {
            chunk_data.chunk.unpin();
            if (neighbors.north) |n| @constCast(n).unpin();
            if (neighbors.south) |s| @constCast(s).unpin();
            if (neighbors.east) |e| @constCast(e).unpin();
            if (neighbors.west) |w| @constCast(w).unpin();
        }

        chunk_data.render.mesh.buildWithNeighbors(&chunk_data.chunk, neighbors, self.atlas) catch |err| {
            log.log.warn("STARTUP_FINALIZE_MESH_FAILED: ({},{}) {}", .{ cx, cz, err });
            self.storage.chunks_mutex.lock();
            if (self.storage.chunks.get(.{ .x = cx, .z = cz })) |data| {
                if (data.chunk.state == .meshing) data.chunk.state = previous_state;
            }
            self.storage.chunks_mutex.unlock();
            return;
        };
        chunk_data.render.mesh.upload(self.vertex_allocator);

        self.storage.chunks_mutex.lock();
        if (self.storage.chunks.get(.{ .x = cx, .z = cz })) |data| {
            if (data.chunk.state == .meshing) {
                data.chunk.state = if (data.render.mesh.ready) .renderable else previous_state;
                if (data.render.mesh.ready) {
                    data.chunk.dirty = false;
                    data.chunk.mesh_attempts = 0;
                }
            }
        }
        self.storage.chunks_mutex.unlock();
    }

    fn processUnloads(self: *WorldStreamer, center: ChunkKey) !void {
        const unload_dist_sq = UnloadView.init(center, self.render_distance).distance_squared;

        if (self.unload_candidates.items.len == 0 and self.unload_discovery_cursor == null) {
            self.unload_discovery_cursor = 0;
            self.last_unload_pc_x = center.x;
            self.last_unload_pc_z = center.z;
            self.last_unload_render_dist = self.render_distance;
        }

        try self.discoverUnloadCandidates(center, unload_dist_sq);
        try self.queueUnloadCandidates(center, unload_dist_sq);
        self.has_processed_unloads = self.unload_candidates.items.len == 0 and self.unload_discovery_cursor == null;
    }

    fn discoverUnloadCandidates(self: *WorldStreamer, center: ChunkKey, unload_dist_sq: i128) !void {
        var cursor = self.unload_discovery_cursor orelse return;
        // Drain the bounded backlog before discovering another batch.
        if (self.unload_candidates.items.len != 0 or self.unload_job.state.load(.acquire) != .idle) return;
        const discovery_budget = 64;
        try self.unload_candidates.ensureTotalCapacity(self.allocator, discovery_budget);
        if (!self.storage.chunks_mutex.tryLockShared()) return;
        defer self.storage.chunks_mutex.unlockShared();
        self.unload_job.stale_retries_left = UnloadJob.max_candidates;
        const resident = self.storage.resident.items;
        const end = @min(resident.len, cursor + discovery_budget);
        while (cursor < end) : (cursor += 1) {
            const entry = resident[cursor];
            if (outsideUnloadRange(entry.key, center, unload_dist_sq) and canUnloadChunk(&entry.data.chunk)) {
                self.unload_candidates.appendAssumeCapacity(entry.key);
            }
        }
        self.unload_discovery_cursor = if (cursor < resident.len) cursor else null;
    }

    fn queueUnloadCandidates(self: *WorldStreamer, center: ChunkKey, unload_dist_sq: i128) !void {
        const work = &self.unload_job;
        if (work.state.load(.acquire) != .idle) return;
        work.count = 0;
        const candidates = &self.unload_candidates;
        const count = @min(candidates.items.len, work.keys.len);
        for (candidates.items[0..count]) |key| {
            if (!outsideUnloadRange(key, center, unload_dist_sq)) continue;
            work.keys[work.count] = key;
            work.count += 1;
        }
        if (work.count != 0) {
            work.storage = self.storage;
            work.allocator = self.allocator;
            work.state.store(.queued, .release);
            errdefer work.state.store(.idle, .release);
            if (!try self.mesh_queue.tryPushUncontended(.{ .type = .generic, .data = .{ .generic = .{
                .context = work,
                .process_fn = UnloadJob.process,
                .cleanup_fn = UnloadJob.cancel,
            } } })) {
                work.state.store(.idle, .release);
                return;
            }
        }
        // The backlog is bounded at 64. Keep untried candidates ahead of
        // budget deferrals, even when an entire batch needs to be retried.
        std.mem.copyForwards(ChunkKey, candidates.items[0 .. candidates.items.len - count], candidates.items[count..]);
        candidates.items.len -= count;
    }

    fn finishUnloadJob(self: *WorldStreamer) void {
        const work = &self.unload_job;
        if (work.state.load(.acquire) != .ready) return;
        var detached: [UnloadJob.max_candidates]DetachedUnload = undefined;
        const count = self.tryDetachUnloads(&detached) orelse return;
        self.retireUnloadJob(detached[0..count]);
    }

    /// Make lighting, remesh invalidation and residency visible together.
    /// A busy lock leaves the entire batch untouched for the next frame.
    fn tryDetachUnloads(self: *WorldStreamer, detached: *[UnloadJob.max_candidates]DetachedUnload) ?usize {
        const work = &self.unload_job;
        if (work.completed_count == 0) return 0;
        const view = work.currentView();
        if (!self.storage.lighting_mutex.tryLock()) return null;
        defer self.storage.lighting_mutex.unlock();
        if (!self.storage.chunks_mutex.tryLock()) return null;
        defer self.storage.chunks_mutex.unlock();
        var count: usize = 0;
        const budget_deferrals = work.deferred_count;
        for (work.completed[0..work.completed_count]) |*plan| {
            const key = ChunkKey{ .x = plan.chunk.chunk_x, .z = plan.chunk.chunk_z };
            if (!view.outside(key)) {
                plan.chunk.unpin();
                continue;
            }
            if (!plan.canCommitLocked(self.storage)) {
                plan.chunk.unpin();
                // Detaching a neighbor earlier in this batch can invalidate
                // the snapshot even on the last discovery page. Re-stage an
                // otherwise eligible candidate behind the untried backlog.
                if (canUnloadChunk(plan.chunk)) work.deferCandidate(key);
                continue;
            }
            plan.publishLocked(self.storage);
            const data = self.storage.detachLocked(key).?;
            if (self.unload_discovery_cursor) |cursor| {
                // A resident from the end now occupies the detached slot.
                self.unload_discovery_cursor = @min(cursor, data.resident_index);
            }
            detached[count] = .{ .data = data, .remesh = self.queue_coordinator.takeRelitMeshesLocked(plan.meshes) };
            count += 1;
        }
        // Neighbor removals guarantee forward progress. If *nothing* was
        // removed, allow one extra batch of validation retries for external
        // edits. A continuously edited region must not trap the whole sweep.
        if (count != 0) {
            work.stale_retries_left = UnloadJob.max_candidates;
        } else {
            const retries = @min(work.deferred_count - budget_deferrals, work.stale_retries_left);
            work.stale_retries_left -= retries;
            work.deferred_count = budget_deferrals + retries;
        }
        return count;
    }

    /// Each detached allocation is private to this frame. Saving, retiring
    /// GPU allocations, and dispatching notifications need no residency lock.
    fn retireUnloadJob(self: *WorldStreamer, detached: []const DetachedUnload) void {
        const work = &self.unload_job;
        for (work.deferred[0..work.deferred_count]) |key| {
            self.unload_candidates.appendAssumeCapacity(key);
            self.has_processed_unloads = false;
        }
        for (work.completed[0..work.completed_count]) |*plan| work.allocator.free(plan.scratch);
        for (detached) |*retired| {
            const chunk = &retired.data.chunk;
            if (chunk.modified and chunk.generated) {
                if (self.save_manager) |sm| sm.enqueueSave(chunk);
            }
            self.gpu_acceleration.freeChunk(chunk.chunk_x, chunk.chunk_z);
            chunk.unpin();
            self.storage.releaseDetached(retired.data, self.vertex_allocator);
            retired.remesh.enqueue(&self.queue_coordinator);
        }
        work.state.store(.idle, .release);
    }

    fn logMissingChunkDiagnostic(self: *WorldStreamer, pc_x: i32, pc_z: i32) void {
        const target_render_dist = self.render_distance;
        const render_dist = self.render_distance;

        var counts = [_]u32{0} ** 10;
        var missing_keys = std.ArrayListUnmanaged(ChunkKey).empty;
        defer missing_keys.deinit(self.allocator);

        self.storage.chunks_mutex.lockShared();
        const radius = @as(i64, render_dist);
        const diagnostic_grid_radius: i64 = 8;
        var sample_z = -diagnostic_grid_radius;
        while (sample_z <= diagnostic_grid_radius) : (sample_z += 1) {
            var sample_x = -diagnostic_grid_radius;
            while (sample_x <= diagnostic_grid_radius) : (sample_x += 1) {
                if (sample_x * sample_x + sample_z * sample_z > diagnostic_grid_radius * diagnostic_grid_radius) continue;
                const cx = @as(i64, pc_x) + @divTrunc(sample_x * radius, diagnostic_grid_radius);
                const cz = @as(i64, pc_z) + @divTrunc(sample_z * radius, diagnostic_grid_radius);
                if (cx < std.math.minInt(i32) or cx > std.math.maxInt(i32) or cz < std.math.minInt(i32) or cz > std.math.maxInt(i32)) continue;
                const chunk_x: i32 = @intCast(cx);
                const chunk_z: i32 = @intCast(cz);

                if (self.storage.chunks.get(.{ .x = chunk_x, .z = chunk_z })) |data| {
                    switch (data.chunk.state) {
                        .missing => counts[0] += 1,
                        .queued_for_generation => counts[1] += 1,
                        .generating => counts[2] += 1,
                        .generated => counts[3] += 1,
                        .queued_for_mesh => counts[4] += 1,
                        .meshing => counts[5] += 1,
                        .mesh_ready => counts[6] += 1,
                        .uploading => counts[7] += 1,
                        .renderable => counts[8] += 1,
                        .unloading => counts[9] += 1,
                    }
                } else {
                    counts[0] += 1;
                    missing_keys.append(self.allocator, .{ .x = chunk_x, .z = chunk_z }) catch {};
                }
            }
        }
        self.storage.chunks_mutex.unlockShared();

        const generated_total = self.queue_coordinator.chunks_generated_total.load(.monotonic);
        const meshed_total = self.queue_coordinator.chunks_meshed_total.load(.monotonic);
        const uploaded_total = self.queue_coordinator.chunks_uploaded_total.load(.monotonic);
        const generated_delta = generated_total - self.last_diag_generated;
        const meshed_delta = meshed_total - self.last_diag_meshed;
        const uploaded_delta = uploaded_total - self.last_diag_uploaded;
        self.last_diag_generated = generated_total;
        self.last_diag_meshed = meshed_total;
        self.last_diag_uploaded = uploaded_total;

        log.log.info("CHUNK_DIAG_SAMPLE [frame={}] pc=({},{}) rd={}/{} | missing={} qgen={} gen={} gentd={} qmesh={} mesh={} mready={} upload={} render={} unload={} | not_in_storage={} | throughput gen={}/{} mesh={}/{} upload={}/{}", .{
            self.frame_counter,     pc_x,            pc_z,            render_dist,  target_render_dist,
            counts[0],              counts[1],       counts[2],       counts[3],    counts[4],
            counts[5],              counts[6],       counts[7],       counts[8],    counts[9],
            missing_keys.items.len, generated_delta, generated_total, meshed_delta, meshed_total,
            uploaded_delta,         uploaded_total,
        });

        if (missing_keys.items.len > 0 and missing_keys.items.len <= 20) {
            var buf: [512]u8 = undefined;
            var len: usize = 0;
            const prefix = "  NOT_IN_STORAGE: ";
            @memcpy(buf[0..prefix.len], prefix);
            len = prefix.len;
            for (missing_keys.items) |k| {
                const txt = std.fmt.bufPrint(buf[len..], "({},{}) ", .{ k.x, k.z }) catch break;
                len += txt.len;
            }
            log.log.info("{s}", .{buf[0..len]});
        }

        const pipeline_busy = counts[1] > 0 or counts[2] > 0 or counts[4] > 0 or counts[5] > 0;
        if (!pipeline_busy and (counts[3] > 0 or counts[6] > 0 or counts[7] > 0)) {
            log.log.warn("  stalled chunks: generated={} mesh_ready={} uploading={} (should be 0 at steady state)", .{
                counts[3], counts[6], counts[7],
            });
        }
    }

    pub fn getStats(self: *WorldStreamer) QueueStats {
        self.gen_queue.mutex.lock();
        const gen_count = self.gen_queue.jobs.count();
        self.gen_queue.mutex.unlock();

        self.mesh_queue.mutex.lock();
        const mesh_count = self.mesh_queue.jobs.count();
        self.mesh_queue.mutex.unlock();

        return .{
            .gen_queue = gen_count,
            .mesh_queue = mesh_count,
            .upload_queue = self.queue_coordinator.upload_queue.count(),
        };
    }
};

fn generateWarmupChunk(generator: Generator, chunk: *Chunk) !void {
    chunk.state = .generating;
    errdefer {
        chunk.generated = false;
        chunk.lighting_valid = false;
        chunk.state = .missing;
    }
    try generator.generate(chunk, null);
    chunk.lighting_valid = chunk.generated;
    chunk.state = if (chunk.generated) .generated else .missing;
}

test "startup-generated exterior light survives a runtime relight" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const source = &(try storage.getOrCreate(0, 0)).chunk;
    const generator = try @import("world-worldgen").createGeneratorById("flat", 0, testing.allocator);
    defer generator.deinit(testing.allocator);
    try generateWarmupChunk(generator, source);
    try testing.expect(source.state == .generated and source.lighting_valid);

    const receiver = &(try storage.getOrCreate(1, 0)).chunk;
    const edited = &(try storage.getOrCreate(2, 0)).chunk;
    for ([_]*Chunk{ receiver, edited }) |chunk| {
        chunk.fill(.stone);
        chunk.state = .generated;
        chunk.generated = true;
    }
    const y = world_core.CHUNK_SIZE_Y - 2;
    receiver.setBlock(0, y, 4, .air);
    const revision = source.light_revision.load(.acquire);
    const before = try testing.allocator.dupe(world_core.PackedLight, &source.light);
    defer testing.allocator.free(before);
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    const edit = (try mutation.applyBlockMutation(2 * world_core.CHUNK_SIZE_X + 4, 4, 4, .torch)).?;
    try mutation.updateLighting(edit);
    try testing.expectEqual(@as(u4, world_core.MAX_LIGHT - 1), receiver.getSkyLight(0, y, 4));
    try testing.expectEqual(revision, source.light_revision.load(.acquire));
    try testing.expectEqualSlices(world_core.PackedLight, before, &source.light);
}

const MutationLightingJob = struct {
    allocator: std.mem.Allocator,
    queue_coordinator: *ChunkQueueCoordinator,
    canceled: *CanceledMutationLighting,
    chunk: *Chunk,
    work: union(enum) {
        edit: struct {
            mutation: *WorldMutationCoordinator,
            result: WorldMutationCoordinator.MutationResult,
        },
        retry,
    },
    next_canceled: ?*MutationLightingJob = null,

    fn release(self: *MutationLightingJob) void {
        self.chunk.unpin();
        self.allocator.destroy(self);
    }
};

const UnloadPreparation = union(enum) { skip, deferred, ready: Eviction };

const DetachedUnload = struct { data: *world_meshing.ChunkData, remesh: ChunkQueueCoordinator.RelitMeshRequests };

const UnloadView = struct {
    center: ChunkKey,
    distance_squared: i128,

    fn init(center: ChunkKey, render_distance: i32) UnloadView {
        const distance = @as(i128, render_distance) + CHUNK_UNLOAD_BUFFER;
        return .{ .center = center, .distance_squared = distance * distance };
    }

    fn outside(self: UnloadView, key: ChunkKey) bool {
        return outsideUnloadRange(key, self.center, self.distance_squared);
    }
};

const UnloadJob = struct {
    const State = enum(u8) { idle, queued, ready };
    const max_candidates = 8;
    state: std.atomic.Value(State) = .init(.idle),
    storage: *ChunkStorage = undefined,
    allocator: std.mem.Allocator = undefined,
    view_mutex: engine_core.sync.Mutex = .{},
    view: UnloadView = undefined,
    keys: [max_candidates]ChunkKey = undefined,
    count: usize = 0,
    deferred: [max_candidates]ChunkKey = undefined,
    deferred_count: usize = 0,
    stale_retries_left: usize = max_candidates,
    completed: [max_candidates]Eviction = undefined,
    completed_count: usize = 0,

    fn currentView(work: *UnloadJob) UnloadView {
        work.view_mutex.lock();
        defer work.view_mutex.unlock();
        return work.view;
    }

    fn deferCandidate(work: *UnloadJob, key: ChunkKey) void {
        // Each submitted key can be deferred either by the worker or by the
        // frame when accepting its proposal, never both.
        work.deferred[work.deferred_count] = key;
        work.deferred_count += 1;
    }

    fn process(raw: *anyopaque) void {
        const work: *UnloadJob = @ptrCast(@alignCast(raw));
        work.deferred_count = 0;
        work.completed_count = 0;
        var budget: usize = 1;
        for (work.keys[0..work.count]) |key| {
            if (!work.currentView().outside(key)) continue;
            const result = prepareChunkUnload(work.storage, work.allocator, key, &budget) catch |err| {
                log.log.warn("Chunk ({},{}) eviction relight failed: {}", .{ key.x, key.z, err });
                continue;
            };
            switch (result) {
                .skip => {},
                .deferred => work.deferCandidate(key),
                .ready => |candidate| {
                    work.completed[work.completed_count] = candidate;
                    work.completed_count += 1;
                },
            }
        }
        work.state.store(.ready, .release);
    }

    fn cancel(raw: *anyopaque) void {
        const work: *UnloadJob = @ptrCast(@alignCast(raw));
        @memcpy(work.deferred[0..work.count], work.keys[0..work.count]);
        work.deferred_count = work.count;
        work.completed_count = 0;
        work.state.store(.ready, .release);
    }
};

fn outsideUnloadRange(key: ChunkKey, center: ChunkKey, distance_squared: i128) bool {
    const dx = @as(i128, key.x) - center.x;
    const dz = @as(i128, key.z) - center.z;
    return dx * dx + dz * dz > distance_squared;
}

fn prepareChunkUnload(storage: *ChunkStorage, allocator: std.mem.Allocator, key: ChunkKey, budget: *usize) !UnloadPreparation {
    storage.lighting_mutex.lock();
    defer storage.lighting_mutex.unlock();
    var plan = claim: {
        storage.chunks_mutex.lock();
        defer storage.chunks_mutex.unlock();
        const data = storage.chunks.get(key) orelse return .skip;
        const chunk = &data.chunk;
        if (!canUnloadChunk(chunk)) return .skip;
        chunk.pin();
        var plan = Eviction{ .chunk = chunk };
        plan.inputs = plan.captureInputsLocked(storage);
        break :claim plan;
    };
    var prepared = false;
    defer if (!prepared) plan.chunk.unpin();
    var lighting = @import("lighting_engine.zig").WorldLightingEngine.init(storage, allocator);
    const staged = lighting.stageEvictionLocked(&plan, budget) catch |err| switch (err) {
        // A stale attempt already had its turn; rediscover it after draining
        // this sweep rather than spending each later batch's rebuild budget.
        error.RelightInputsChanged => return .skip,
        else => return err,
    };
    if (!staged) return .deferred;
    prepared = true;
    return .{ .ready = plan };
}

test "eviction clears cached corner light without losing an independent exterior source" {
    const testing = std.testing;
    const Lighting = @import("lighting_engine.zig").WorldLightingEngine;
    const MoveDuringRelight = struct {
        streamer: *WorldStreamer,
        moved: bool = false,

        fn alloc(raw: *anyopaque, len: usize, alignment: std.mem.Alignment, ret_addr: usize) ?[*]u8 {
            const self: *@This() = @ptrCast(@alignCast(raw));
            if (!self.moved and self.streamer.storage.lighting_mutex.tryLockShared()) {
                self.streamer.updateUnloadView(.{ .x = -11, .z = 0 });
                self.streamer.storage.lighting_mutex.unlockShared();
                self.moved = true;
            }
            return testing.allocator.rawAlloc(len, alignment, ret_addr);
        }

        fn free(_: *anyopaque, memory: []u8, alignment: std.mem.Alignment, ret_addr: usize) void {
            testing.allocator.rawFree(memory, alignment, ret_addr);
        }
    };
    const edge_x = world_core.CHUNK_SIZE_X - 1;
    const edge_z = world_core.CHUNK_SIZE_Z - 1;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var reference = ChunkStorage.init(testing.allocator);
    defer reference.deinitWithoutRHI();
    for ([_]*ChunkStorage{ &storage, &reference }) |world| {
        for (0..3) |cx| {
            const chunk = &(try world.getOrCreate(@intCast(cx), 0)).chunk;
            chunk.fill(.stone);
            chunk.state = .generated;
            chunk.generated = true;
        }
        const receiver = &world.get(1, 0).?.chunk;
        const exterior = &world.get(2, 0).?.chunk;
        receiver.setBlock(edge_x, 4, edge_z, .air);
        exterior.setBlock(0, 4, edge_z, .air);
        receiver.setBlock(edge_x, 4, 4, .air);
        exterior.setBlock(0, 4, 4, .torch);
        if (world == &storage) {
            const departing = &(try world.getOrCreate(1, 1)).chunk;
            departing.fill(.stone);
            departing.state = .generated;
            departing.generated = true;
            departing.setBlock(edge_x, 4, 0, .torch);
        }
        var lighting = Lighting.init(world, testing.allocator);
        try lighting.recomputeArea(1, 0, 0, 0);
    }
    const exterior = &storage.get(2, 0).?.chunk;
    try testing.expect(exterior.getLight(0, 4, edge_z).getBlockLightB() > 0);
    const key = ChunkKey{ .x = 1, .z = 1 };
    var failing = testing.FailingAllocator.init(testing.allocator, .{ .fail_index = 0 });
    const unrelated_key = ChunkKey{ .x = 8, .z = 0 };
    _ = try storage.getOrCreate(unrelated_key.x, unrelated_key.z);
    const second_key = ChunkKey{ .x = 12, .z = 0 };
    const second_source = &(try storage.getOrCreate(second_key.x, second_key.z)).chunk;
    const second_receiver = &(try storage.getOrCreate(second_key.x + 1, second_key.z)).chunk;
    for ([_]*Chunk{ second_source, second_receiver }) |chunk| {
        chunk.fill(.stone);
        chunk.state = .generated;
        chunk.generated = true;
    }
    second_source.setBlock(edge_x, 4, 4, .torch);
    second_receiver.setBlock(0, 4, 4, .air);
    var second_lighting = Lighting.init(&storage, testing.allocator);
    try second_lighting.recomputeArea(second_key.x, second_key.z, 0, 0);
    try testing.expect(second_receiver.getBlockLight(0, 4, 4) > 0);
    // No GPU vertices were allocated in this fixture.
    var vertices: GlobalVertexAllocator = undefined;
    var streamer: WorldStreamer = undefined;
    streamer.allocator = failing.allocator();
    streamer.storage = &storage;
    streamer.vertex_allocator = &vertices;
    streamer.save_manager = null;
    streamer.gpu_acceleration = GpuAccelerationCoordinator.init(null, null);
    streamer.unload_candidates = .empty;
    streamer.unload_job = .{};
    streamer.render_distance = 0;
    streamer.has_processed_unloads = false;
    streamer.unload_discovery_cursor = null;
    defer streamer.unload_candidates.deinit(testing.allocator);
    streamer.queue_coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, &vertices, 1, &streamer.gpu_acceleration);
    defer streamer.queue_coordinator.deinit();
    var mesh_queue = JobQueue.init(testing.allocator);
    defer mesh_queue.deinit();
    streamer.mesh_queue = &mesh_queue;
    try streamer.unload_candidates.append(testing.allocator, key);
    try streamer.queueUnloadCandidates(.{ .x = -10, .z = 0 }, 0);
    streamer.updateUnloadView(key);
    const stale_job = mesh_queue.pop().?.data.generic;
    stale_job.process_fn(stale_job.context);
    streamer.finishUnloadJob();
    try testing.expectEqual(Chunk.State.generated, storage.get(key.x, key.z).?.chunk.state);
    try testing.expect(exterior.getLight(0, 4, edge_z).getBlockLightB() > 0);
    streamer.unload_candidates.clearRetainingCapacity();
    try streamer.unload_candidates.appendSlice(testing.allocator, &.{ key, second_key, unrelated_key });
    try drainTestUnloadBatch(&streamer, .{ .x = -10, .z = 0 });
    try testing.expect(storage.get(unrelated_key.x, unrelated_key.z) == null);
    try testing.expect(storage.get(second_key.x, second_key.z) != null);
    streamer.allocator = testing.allocator;
    try drainTestUnloadBatch(&streamer, .{ .x = -10, .z = 0 });
    try testing.expect(storage.get(second_key.x, second_key.z) == null);
    try testing.expectEqual(@as(u4, 0), second_receiver.getBlockLight(0, 4, 4));
    const departing = &storage.get(1, 1).?.chunk;
    try testing.expectEqual(Chunk.State.generated, departing.state);
    try testing.expect(!departing.isPinned());
    try testing.expect(exterior.getLight(0, 4, edge_z).getBlockLightB() > 0);

    var budget: usize = 0;
    try testing.expect((try prepareChunkUnload(&storage, testing.allocator, key, &budget)) == .deferred);
    try testing.expect(!departing.isPinned());
    var move = MoveDuringRelight{ .streamer = &streamer };
    const move_allocator: std.mem.Allocator = .{ .ptr = &move, .vtable = &.{
        .alloc = MoveDuringRelight.alloc,
        .resize = std.mem.Allocator.noResize,
        .remap = std.mem.Allocator.noRemap,
        .free = MoveDuringRelight.free,
    } };
    const away = ChunkKey{ .x = -10, .z = 0 };
    const live_revision = exterior.light_revision.load(.acquire);
    try streamer.unload_candidates.append(testing.allocator, key);
    streamer.allocator = move_allocator;
    try stageTestUnloadBatch(&streamer, away);
    try testing.expect(move.moved);
    try testing.expectEqual(@as(usize, 1), streamer.unload_job.completed_count);
    try testing.expect(departing.isPinned() and departing.state == .generated);
    try testing.expect(exterior.getLight(0, 4, edge_z).getBlockLightB() > 0);
    streamer.updateUnloadView(key);
    streamer.finishUnloadJob();
    streamer.allocator = testing.allocator;
    try testing.expect(&storage.get(key.x, key.z).?.chunk == departing and !departing.isPinned());
    try testing.expectEqual(live_revision, exterior.light_revision.load(.acquire));

    try streamer.unload_candidates.append(testing.allocator, key);
    try stageTestUnloadBatch(&streamer, away);
    // A new edit after staging must survive finalization, even in an unchanged view.
    exterior.setBlock(3, 4, 3, .torch);
    streamer.finishUnloadJob();
    try testing.expect(storage.get(key.x, key.z) != null and !departing.isPinned());
    try testing.expectEqual(live_revision, exterior.light_revision.load(.acquire));
    exterior.setBlock(3, 4, 3, .stone);

    exterior.state = .renderable;
    try testing.expectEqualSlices(ChunkKey, &.{key}, streamer.unload_candidates.items);
    try stageTestUnloadBatch(&streamer, away);
    storage.lighting_mutex.lockShared();
    streamer.finishUnloadJob();
    storage.lighting_mutex.unlockShared();
    try testing.expectEqual(UnloadJob.State.ready, streamer.unload_job.state.load(.acquire));
    var retired: [UnloadJob.max_candidates]DetachedUnload = undefined;
    const count = streamer.tryDetachUnloads(&retired).?;
    try testing.expectEqual(@as(usize, 1), count);
    try testing.expectEqual(Chunk.State.generated, exterior.state);
    try testing.expect(storage.get(key.x, key.z) == null);
    {
        // Another worker wins both locks immediately after acceptance.
        // Cleanup must finish, including remesh notification and pool disposal.
        storage.lighting_mutex.lock();
        defer storage.lighting_mutex.unlock();
        storage.chunks_mutex.lock();
        defer storage.chunks_mutex.unlock();
        streamer.retireUnloadJob(retired[0..count]);
        const pending = streamer.queue_coordinator.pending_mesh_incoming.items;
        try testing.expectEqual(exterior.job_token, pending[pending.len - 1].job_token);
    }
    try testing.expectEqual(@as(u4, 0), exterior.getBlockLight(0, 4, edge_z));
    const exterior_revision = exterior.light_revision.load(.acquire);

    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    try mutation.updateLighting((try mutation.applyBlockMutation(4, 4, 4, .torch)).?);
    reference.get(0, 0).?.chunk.setBlock(4, 4, 4, .torch);
    var clean = Lighting.init(&reference, testing.allocator);
    try clean.recomputeArea(1, 0, 0, 0);
    for (0..3) |cx| {
        const x: i32 = @intCast(cx);
        try testing.expectEqualSlices(world_core.PackedLight, &reference.get(x, 0).?.chunk.light, &storage.get(x, 0).?.chunk.light);
    }
    try testing.expect(storage.get(1, 0).?.chunk.getLight(edge_x, 4, 4).getBlockLightB() > 0);
    try testing.expectEqual(exterior_revision, exterior.light_revision.load(.acquire));

    // Backlogged candidates are probed in bounded batches and checked
    // against the current view, even when they were queued in an old view.
    try streamer.unload_candidates.append(testing.allocator, .{ .x = 0, .z = 0 });
    for (20..37) |x| {
        const cx: i32 = @intCast(x);
        _ = try storage.getOrCreate(cx, 0);
        try streamer.unload_candidates.append(testing.allocator, .{ .x = cx, .z = 0 });
    }
    // Two batches are canceled before running. Deferred keys go behind
    // the untried tail, so (36, 0) is examined on the next submission.
    for (0..2) |_| {
        streamer.updateUnloadView(away);
        try streamer.queueUnloadCandidates(away, 0);
        streamer.updateUnloadView(key);
        mesh_queue.clear();
        streamer.finishUnloadJob();
    }
    const origin = ChunkKey{ .x = 0, .z = 0 };
    try drainTestUnloadBatch(&streamer, origin);
    try testing.expect(storage.get(36, 0) == null);
    try testing.expect(storage.get(0, 0) != null);
    try drainTestUnloadBatch(&streamer, origin);
    try drainTestUnloadBatch(&streamer, origin);
    try testing.expectEqual(@as(usize, 0), streamer.unload_candidates.items.len);

    for (100..170) |x| _ = try storage.getOrCreate(@intCast(x), 0);
    streamer.unload_discovery_cursor = 0;
    streamer.unload_job.stale_retries_left = 0;
    {
        storage.chunks_mutex.lock();
        defer storage.chunks_mutex.unlock();
        try streamer.discoverUnloadCandidates(origin, 0);
        try testing.expectEqual(@as(?usize, 0), streamer.unload_discovery_cursor);
        try testing.expectEqual(@as(usize, 0), streamer.unload_job.stale_retries_left);
        try testing.expectEqual(@as(usize, 0), streamer.unload_candidates.items.len);
    }
    try streamer.discoverUnloadCandidates(.{ .x = 0, .z = 0 }, 0);
    try testing.expectEqual(@as(?usize, 64), streamer.unload_discovery_cursor);
    try testing.expectEqual(@as(usize, 63), streamer.unload_candidates.items.len);
    try drainTestUnloadBatch(&streamer, .{ .x = 0, .z = 0 });
    try testing.expect(streamer.unload_discovery_cursor.? < 64);

    // Move before *every* worker batch. Chunks from both discovery pages
    // stay outside every view and must retire without waiting for a stop.
    var center = origin;
    for (0..32) |i| {
        streamer.updateUnloadView(center);
        try streamer.processUnloads(center);
        if (mesh_queue.count() == 0) break;
        const job = mesh_queue.pop().?;
        center.z = if (i % 2 == 0) 1 else 0;
        streamer.updateUnloadView(center);
        job.data.generic.process_fn(job.data.generic.context);
        streamer.finishUnloadJob();
    }
    for (100..170) |x| try testing.expect(storage.get(@intCast(x), 0) == null);
}

fn drainTestUnloadBatch(streamer: *WorldStreamer, center: ChunkKey) !void {
    try stageTestUnloadBatch(streamer, center);
    streamer.finishUnloadJob();
}

fn initTestUnloadStreamer(streamer: *WorldStreamer, storage: *ChunkStorage, queue: *JobQueue, vertices: *GlobalVertexAllocator) !void {
    const testing = std.testing;
    streamer.* = .{
        .allocator = testing.allocator,
        .storage = storage,
        .generator = undefined,
        .atlas = undefined,
        .gen_queue = queue,
        .mesh_queue = queue,
        .gen_pool = undefined,
        .mesh_pool = undefined,
        .queue_coordinator = undefined,
        .render_distance = 2,
        .active_render_distance = 2,
        .startup_stream_radius = 2,
        .gpu_acceleration = GpuAccelerationCoordinator.init(null, null),
        .vertex_allocator = vertices,
    };
    streamer.queue_coordinator = try ChunkQueueCoordinator.init(testing.allocator, storage, undefined, undefined, queue, queue, vertices, 1, &streamer.gpu_acceleration);
}

test "distant eviction and a neighbor remesh keep a queued tunnel opening incremental" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var queue = JobQueue.init(testing.allocator);
    defer queue.deinit();
    var vertices: GlobalVertexAllocator = undefined; // No GPU allocations.
    var streamer: WorldStreamer = undefined;
    try initTestUnloadStreamer(&streamer, &storage, &queue, &vertices);
    defer streamer.queue_coordinator.deinit();
    defer streamer.unload_candidates.deinit(testing.allocator);
    defer streamer.canceled_lighting.drain(false);
    defer queue.stop();

    const center = &(try storage.getOrCreate(0, 0)).chunk;
    const east = &(try storage.getOrCreate(1, 0)).chunk;
    const distant = &(try storage.getOrCreate(40, 0)).chunk;
    for ([_]*Chunk{ center, east, distant }) |chunk| {
        chunk.fill(.stone);
        chunk.generated = true;
        chunk.state = .generated;
    }
    const opening = world_core.CHUNK_SIZE_X - 2;
    center.setBlock(opening - 2, 4, 4, .torch);
    for (4..world_core.CHUNK_SIZE_Y) |y| center.setBlock(opening - 1, @intCast(y), 4, .air);
    center.setBlock(opening + 1, 4, 4, .air);
    east.setBlock(0, 4, 4, .air);
    var lighting = @import("lighting_engine.zig").WorldLightingEngine.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, opening, 4);

    try streamer.unload_candidates.append(testing.allocator, .{ .x = 40, .z = 0 });
    try stageTestUnloadBatch(&streamer, .{ .x = 0, .z = 0 });
    // Enough for this incremental spread, too small for even one full-rebuild
    // scratch chunk. An accidental fallback would leave an uncompleted retry.
    var buffer: [32 * 1024]u8 = undefined;
    comptime std.debug.assert(buffer.len < @sizeOf(Chunk));
    var fixed = std.heap.FixedBufferAllocator.init(&buffer);
    var mutation = WorldMutationCoordinator.init(&storage, fixed.allocator(), null, false);
    const edit = (try mutation.applyBlockMutation(opening, 4, 4, .air)).?;
    try streamer.enqueueMutationLighting(&mutation, edit);
    try testing.expectEqual(@as(usize, 1), queue.count());
    streamer.finishUnloadJob();
    try testing.expect(storage.get(40, 0) == null);

    // A changed neighboring face can require a new mesh while this chunk's
    // own blocks and light are unchanged. Renew its token via the normal path.
    const old_token = east.job_token;
    east.state = .renderable;
    east.dirty = true;
    var remesh: @import("lighting_engine.zig").RelightMeshes = .{};
    remesh.keys[0] = .{ .x = 1, .z = 0 };
    remesh.count = 1;
    streamer.queue_coordinator.requestRelitMeshes(remesh);
    try testing.expect(old_token != east.job_token);
    const job = queue.pop().?.data.generic;
    job.process_fn(job.context);
    try testing.expect(center.hasCurrentLighting() and east.hasCurrentLighting());
    try testing.expect(east.getSkyLight(0, 4, 4) > 0 and east.getLight(0, 4, 4).getBlockLightB() > 0);
    const center_light = try testing.allocator.dupe(world_core.PackedLight, &center.light);
    defer testing.allocator.free(center_light);
    const east_light = try testing.allocator.dupe(world_core.PackedLight, &east.light);
    defer testing.allocator.free(east_light);
    try lighting.recomputeArea(0, 0, opening, 4);
    try testing.expectEqualSlices(world_core.PackedLight, &center.light, center_light);
    try testing.expectEqualSlices(world_core.PackedLight, &east.light, east_light);
}

test "stationary eviction retries adjacent published chunks on the last discovery page" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var queue = JobQueue.init(testing.allocator);
    defer queue.deinit();
    var vertices: GlobalVertexAllocator = undefined; // Chunks have no GPU allocations.
    var streamer: WorldStreamer = undefined;
    try initTestUnloadStreamer(&streamer, &storage, &queue, &vertices);
    defer streamer.queue_coordinator.deinit();
    defer streamer.unload_candidates.deinit(testing.allocator);
    var batch: [8]ChunkKey = undefined;
    for (&batch, 10..) |*key, x| {
        key.* = .{ .x = @intCast(x), .z = 0 };
        const chunk = &(try storage.getOrCreate(key.x, key.z)).chunk;
        chunk.generated = true;
        chunk.state = .generated;
        chunk.lighting_valid = true;
    }
    const center = ChunkKey{ .x = 0, .z = 0 };
    streamer.updateUnloadView(center);
    {
        // A worker is reprioritizing the queue as the frame discovers the last page.
        queue.mutex.lock();
        defer queue.mutex.unlock();
        try streamer.processUnloads(center);
        try testing.expectEqual(UnloadJob.State.idle, streamer.unload_job.state.load(.acquire));
        try testing.expectEqualSlices(ChunkKey, &batch, streamer.unload_candidates.items);
        try testing.expect(!streamer.has_processed_unloads);
    }
    try testing.expectEqual(@as(usize, 0), queue.count());
    for (0..8) |frame| {
        try streamer.processUnloads(center);
        try testing.expectEqual(@as(?usize, null), streamer.unload_discovery_cursor);
        try testing.expectEqual(@as(usize, 1), queue.count());
        if (frame == 0) try testing.expectEqualSlices(ChunkKey, &batch, streamer.unload_job.keys[0..streamer.unload_job.count]);
        const job = queue.pop().?.data.generic;
        job.process_fn(job.context);
        streamer.finishUnloadJob();
        if (frame == 0) {
            try testing.expect(storage.get(10, 0) == null);
            try testing.expect(!storage.get(11, 0).?.chunk.isPinned());
            try testing.expect(streamer.unload_candidates.items.len > 0);
        }
        if (streamer.has_processed_unloads) break; // No periodic scan in this fixture.
    }
    try testing.expectEqual(@as(usize, 0), storage.count());
    try testing.expect(streamer.has_processed_unloads);

    // An external edit before every commit is different from a neighboring
    // retirement. Retry transient edits but yield discovery after a bounded
    // number of failures, preserving the live chunk in the meantime.
    const hot = &(try storage.getOrCreate(10, 0)).chunk;
    hot.generated = true;
    hot.state = .generated;
    for (0..UnloadJob.max_candidates + 1) |_| {
        try streamer.processUnloads(center);
        try testing.expectEqual(@as(usize, 1), queue.count());
        const job = queue.pop().?.data.generic;
        job.process_fn(job.context);
        hot.markContentChanged();
        streamer.finishUnloadJob();
        try testing.expect(!hot.isPinned());
        if (streamer.has_processed_unloads) break;
    }
    try testing.expect(streamer.has_processed_unloads);
    try testing.expectEqual(@as(usize, 0), streamer.unload_candidates.items.len);
    try testing.expectEqual(@as(usize, 1), storage.count());
}

fn stageTestUnloadBatch(streamer: *WorldStreamer, center: ChunkKey) !void {
    streamer.updateUnloadView(center);
    {
        // Scheduling must not take the lighting lock or run the rebuild.
        streamer.storage.lighting_mutex.lock();
        defer streamer.storage.lighting_mutex.unlock();
        try streamer.queueUnloadCandidates(center, 0);
    }
    try std.testing.expectEqual(@as(usize, 1), streamer.mesh_queue.count());
    const job = streamer.mesh_queue.pop().?.data.generic;
    job.process_fn(job.context);
}

/// Caller holds chunks_mutex. Queued edits pin the chunk; failed and canceled
/// edits keep it resident until the main thread finishes the full retry.
fn canUnloadChunk(chunk: *const Chunk) bool {
    return @import("lighting_engine.zig").canClaimEviction(chunk, 0);
}

fn queueMutationLighting(queue: *JobQueue, canceled: *CanceledMutationLighting, coordinator: *ChunkQueueCoordinator, mutation: *WorldMutationCoordinator, result: WorldMutationCoordinator.MutationResult) !bool {
    const context = try coordinator.allocator.create(MutationLightingJob);
    // The main thread owns eviction and still holds the edit's borrowed
    // chunk pointer. Keep it resident through processing or cancellation.
    result.chunk_data.chunk.pin();
    context.* = .{
        .allocator = coordinator.allocator,
        .queue_coordinator = coordinator,
        .canceled = canceled,
        .chunk = &result.chunk_data.chunk,
        .work = .{ .edit = .{ .mutation = mutation, .result = result } },
    };
    errdefer context.release();
    const queued = try queue.tryPush(mutationLightingJob(context));
    if (!queued) context.release();
    return queued;
}

fn mutationLightingJob(context: *MutationLightingJob) engine_core.Job {
    return .{
        .type = .generic,
        .priority = -1,
        .data = .{ .generic = .{
            .context = context,
            .process_fn = processMutationLighting,
            .cleanup_fn = cleanupMutationLighting,
        } },
    };
}

const CanceledMutationLighting = struct {
    mutex: engine_core.sync.Mutex = .{},
    head: ?*MutationLightingJob = null,

    fn drain(self: *CanceledMutationLighting, retry: bool) void {
        while (self.take(retry)) |job| job.release();
    }

    fn take(self: *CanceledMutationLighting, retry: bool) ?*MutationLightingJob {
        if (retry) {
            if (!self.mutex.tryLock()) return null;
        } else self.mutex.lock();
        defer self.mutex.unlock();
        const job = self.head orelse return null;
        if (retry) {
            const coordinator = job.queue_coordinator;
            // Leave the context and its pin here if a writer is busy.
            if (!coordinator.storage.chunks_mutex.tryLock()) return null;
            defer coordinator.storage.chunks_mutex.unlock();
            coordinator.requestRelightRetryLocked(job.chunk);
        }
        self.head = job.next_canceled;
        return job;
    }
};

fn processMutationLighting(raw_context: *anyopaque) void {
    const context: *MutationLightingJob = @ptrCast(@alignCast(raw_context));
    defer context.release();
    switch (context.work) {
        .edit => |edit| updateAndScheduleMutationLighting(context.queue_coordinator, edit.mutation, edit.result) catch |err| {
            log.log.warn("BLOCK_LIGHTING_ERROR: ({},{}) update failed: {}", .{ edit.result.chunk_x, edit.result.chunk_z, err });
        },
        .retry => retryMutationLighting(context.queue_coordinator, .{ .x = context.chunk.chunk_x, .z = context.chunk.chunk_z }),
    }
}

fn updateAndScheduleMutationLighting(coordinator: *ChunkQueueCoordinator, mutation: *WorldMutationCoordinator, result: WorldMutationCoordinator.MutationResult) !void {
    var meshes: @import("lighting_engine.zig").RelightMeshes = .{};
    defer {
        coordinator.requestDirtyRemesh(result.chunk_x, result.chunk_z);
        coordinator.requestRelitMeshes(meshes);
    }
    mutation.updateLightingWithMeshes(result, &meshes) catch |err| {
        coordinator.requestRelightRetry(.{ .x = result.chunk_x, .z = result.chunk_z });
        return err;
    };
}

fn enqueueRelightRetry(queue: *JobQueue, canceled: *CanceledMutationLighting, coordinator: *ChunkQueueCoordinator) void {
    if (!coordinator.relight_retry_requested.load(.acquire)) return;
    if (!coordinator.storage.chunks_mutex.tryLock()) return;
    defer coordinator.storage.chunks_mutex.unlock();
    const chunk = coordinator.relight_retry_head orelse return;
    const job = coordinator.allocator.create(MutationLightingJob) catch return;
    job.* = .{ .allocator = coordinator.allocator, .queue_coordinator = coordinator, .canceled = canceled, .chunk = chunk, .work = .retry };
    // Only transfer the list's pin once the mesh queue owns the job. Neither
    // lock contention nor allocation failure changes the retry's position.
    if (!(queue.tryPushUncontended(mutationLightingJob(job)) catch false)) {
        coordinator.allocator.destroy(job);
        return;
    }
    _ = coordinator.takeRelightRetryLocked();
}

fn retryMutationLighting(coordinator: *ChunkQueueCoordinator, key: ChunkKey) void {
    var lighting = @import("lighting_engine.zig").WorldLightingEngine.init(coordinator.storage, coordinator.allocator);
    var meshes: @import("lighting_engine.zig").RelightMeshes = .{};
    lighting.recomputeAreaWithMeshes(key.x, key.z, 0, 0, &meshes) catch {
        coordinator.requestRelightRetry(key);
        return;
    };
    coordinator.requestDirtyRemesh(key.x, key.z);
    coordinator.requestRelitMeshes(meshes);
}

fn cleanupMutationLighting(raw_context: *anyopaque) void {
    const context: *MutationLightingJob = @ptrCast(@alignCast(raw_context));
    // JobQueue invokes cleanup under its mutex. Transfer the existing
    // allocation without taking a storage lock or allocating a retry node.
    const canceled = context.canceled;
    canceled.mutex.lock();
    defer canceled.mutex.unlock();
    context.next_canceled = canceled.head;
    canceled.head = context;
}

test "queued edit relight requests an exterior mesh without rewriting its light" {
    const testing = std.testing;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const center = &(try storage.getOrCreate(0, 0)).chunk;
    const rim = &(try storage.getOrCreate(1, 0)).chunk;
    const exterior = &(try storage.getOrCreate(2, 0)).chunk;
    for ([_]*Chunk{ center, rim, exterior }) |chunk| {
        chunk.fill(.stone);
        chunk.generated = true;
        chunk.state = .renderable;
        chunk.lighting_valid = true;
    }
    rim.setBlock(world_core.CHUNK_SIZE_X - 1, 4, 4, .air);
    exterior.setBlock(0, 4, 4, .torch);
    exterior.setBlockLightRGB(0, 4, 4, 15, 11, 6);
    exterior.dirty = false;
    const light = try testing.allocator.dupe(world_core.PackedLight, &exterior.light);
    defer testing.allocator.free(light);
    const revision = exterior.light_revision.load(.acquire);

    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, undefined, 1, &gpu);
    defer coordinator.deinit();
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    const result = (try mutation.applyBlockMutation(4, 4, 4, .torch)).?;
    var queue = JobQueue.init(testing.allocator);
    defer queue.deinit();
    var canceled: CanceledMutationLighting = .{};
    defer canceled.drain(false);
    try testing.expect(try queueMutationLighting(&queue, &canceled, &coordinator, &mutation, result));
    const job = queue.pop().?.data.generic;
    job.process_fn(job.context);

    try testing.expect(rim.getBlockLight(world_core.CHUNK_SIZE_X - 1, 4, 4) > 0);
    try testing.expectEqual(Chunk.State.generated, exterior.state);
    for (coordinator.pending_mesh_incoming.items) |ref| {
        if (ref.x == 2 and ref.z == 0) {
            try testing.expectEqual(exterior.job_token, ref.job_token);
            break;
        }
    } else return error.ExteriorMeshNotQueued;
    try testing.expectEqual(revision, exterior.light_revision.load(.acquire));
    try testing.expectEqualSlices(world_core.PackedLight, light, &exterior.light);
}

test "saving a queued seam edit requires relight until its worker finishes" {
    const testing = std.testing;
    const fs = @import("fs");
    var tmp = testing.tmpDir(.{});
    defer tmp.cleanup();
    var path: [fs.max_path_bytes]u8 = undefined;
    const saves = try SaveManager.init(testing.allocator, try (fs.Dir{ .inner = tmp.dir }).realpath(".", &path), "queued-seam", 0, "flat");
    defer saves.deinit();

    // Drive the normal edit and save paths without starting the mesh pool.
    var world: @import("world.zig").World = undefined;
    world.allocator = testing.allocator;
    world.storage = ChunkStorage.init(testing.allocator);
    defer world.storage.deinitWithoutRHI();
    world.save_manager = saves;
    world.map_mutation_revision = .init(0);
    world.mutation = WorldMutationCoordinator.init(&world.storage, testing.allocator, null, false);
    var queue = JobQueue.init(testing.allocator);
    defer queue.deinit();
    var streamer: WorldStreamer = undefined;
    world.streamer = &streamer;
    streamer.mesh_queue = &queue;
    streamer.canceled_lighting = .{};
    streamer.gpu_acceleration = GpuAccelerationCoordinator.init(null, null);
    streamer.queue_coordinator = try ChunkQueueCoordinator.init(testing.allocator, &world.storage, undefined, undefined, undefined, &queue, undefined, 1, &streamer.gpu_acceleration);
    defer streamer.queue_coordinator.deinit();
    defer streamer.canceled_lighting.drain(false);
    defer queue.stop();

    const seam_x = world_core.CHUNK_SIZE_X - 1;
    const center = &(try world.storage.getOrCreate(0, 0)).chunk;
    const east = &(try world.storage.getOrCreate(1, 0)).chunk;
    for ([_]*Chunk{ center, east }) |chunk| {
        chunk.fill(.stone);
        chunk.generated = true;
        chunk.state = .generated;
    }
    center.setBlock(seam_x - 1, 4, 4, .torch);
    east.setBlock(0, 4, 4, .air);
    var lighting = @import("lighting_engine.zig").WorldLightingEngine.init(&world.storage, testing.allocator);
    try lighting.recomputeArea(0, 0, seam_x, 4);
    world.saveAllModifiedChunks();
    try world.setBlock(seam_x, 4, 4, .air);
    try testing.expectEqual(@as(usize, 1), queue.count());

    saves.last_auto_save_ms = 0;
    world.checkAutoSave();
    var loaded = Chunk.init(0, 0);
    try testing.expectEqual(.success_relight_required, world.loadChunkFromSave(0, 0, &loaded));
    try testing.expectEqual(world_core.BlockType.air, loaded.getBlock(seam_x, 4, 4));
    try testing.expectEqual(.success_relight_required, world.loadChunkFromSave(1, 0, &loaded));

    const job = queue.pop().?.data.generic;
    job.process_fn(job.context);
    world.saveAllModifiedChunks();
    try testing.expectEqual(.success, world.loadChunkFromSave(0, 0, &loaded));
    try testing.expect(loaded.getBlockLight(seam_x, 4, 4) > 0);
    try testing.expectEqual(.success, world.loadChunkFromSave(1, 0, &loaded));
    try testing.expect(loaded.getBlockLight(0, 4, 4) > 0);

    // Shutdown discards a queued job instead of arranging another frame.
    try world.setBlock(seam_x, 4, 4, .stone);
    queue.stop();
    streamer.canceled_lighting.drain(false);
    world.saveAllModifiedChunks();
    try testing.expectEqual(.success_relight_required, world.loadChunkFromSave(0, 0, &loaded));
    try testing.expectEqual(world_core.BlockType.stone, loaded.getBlock(seam_x, 4, 4));
    try testing.expectEqual(.success_relight_required, world.loadChunkFromSave(1, 0, &loaded));
}

test "interrupted incremental lighting rolls back and retries on the mesh queue" {
    const testing = std.testing;
    const Lighting = @import("lighting_engine.zig").WorldLightingEngine;
    const Fixture = struct {
        fn init(storage: *ChunkStorage, opening: world_core.BlockType) !*Chunk {
            const chunk = &(try storage.getOrCreate(0, 0)).chunk;
            chunk.fill(.stone);
            chunk.generated = true;
            chunk.state = .generated;
            chunk.setBlock(4, world_core.CHUNK_SIZE_Y - 1, 4, opening);
            for (0..world_core.CHUNK_SIZE_Y - 1) |y| chunk.setBlock(4, @intCast(y), 4, .air);
            const east = &(try storage.getOrCreate(1, 0)).chunk;
            east.fill(.stone);
            east.generated = true;
            east.state = .generated;
            for (5..world_core.CHUNK_SIZE_X) |x| chunk.setBlock(@intCast(x), 4, 4, .air);
            for (0..8) |x| for (1..8) |y| for (1..8) |z| {
                east.setBlock(@intCast(x), @intCast(y), @intCast(z), .air);
            };
            var lighting = Lighting.init(storage, testing.allocator);
            try lighting.recomputeArea(0, 0, 4, 4);
            return chunk;
        }
    };
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var reference_storage = ChunkStorage.init(testing.allocator);
    defer reference_storage.deinitWithoutRHI();
    const chunk = try Fixture.init(&storage, .stone);
    const reference = try Fixture.init(&reference_storage, .air);
    const east = &storage.get(1, 0).?.chunk;
    const reference_east = &reference_storage.get(1, 0).?.chunk;
    const revision = chunk.light_revision.load(.acquire);
    const east_revision = east.light_revision.load(.acquire);

    // Fail the last allocation of the incremental pass, after propagation
    // has reached the chamber across the seam.
    const top = world_core.CHUNK_SIZE_Y - 1;
    var probe = ChunkStorage.init(testing.allocator);
    defer probe.deinitWithoutRHI();
    _ = try Fixture.init(&probe, .stone);
    var counting = testing.FailingAllocator.init(testing.allocator, .{ .resize_fail_index = 0 });
    var probe_mutation = WorldMutationCoordinator.init(&probe, counting.allocator(), null, false);
    try probe_mutation.updateLighting((try probe_mutation.applyBlockMutation(4, top, 4, .air)).?);
    try testing.expect(probe.get(1, 0).?.chunk.getSkyLight(0, 4, 4) > 0);
    try testing.expect(counting.alloc_index > 3);

    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, undefined, undefined, 1, &gpu);
    defer coordinator.deinit();
    var failing = testing.FailingAllocator.init(testing.allocator, .{ .fail_index = counting.alloc_index - 1, .resize_fail_index = 0 });
    var mutation = WorldMutationCoordinator.init(&storage, failing.allocator(), null, false);
    const result = (try mutation.applyBlockMutation(4, top, 4, .air)).?;
    try testing.expectError(error.OutOfMemory, updateAndScheduleMutationLighting(&coordinator, &mutation, result));
    try testing.expectEqual(@as(u4, 0), chunk.getSkyLight(4, top, 4));
    try testing.expectEqual(@as(u4, 0), chunk.getSkyLight(4, 0, 4));
    try testing.expect(chunk.relight_pending and !chunk.hasCurrentLighting() and !east.hasCurrentLighting());
    try testing.expectEqual(revision, chunk.light_revision.load(.acquire));
    try testing.expectEqual(east_revision, east.light_revision.load(.acquire));
    try testing.expectEqual(@as(u4, 0), east.getSkyLight(0, 4, 4));
    try testing.expectEqualSlices(world_core.PackedLight, &([_]world_core.PackedLight{world_core.PackedLight.init(0, 0)} ** chunk.light.len), &chunk.light);
    try testing.expectEqualSlices(world_core.PackedLight, &([_]world_core.PackedLight{world_core.PackedLight.init(0, 0)} ** east.light.len), &east.light);

    var queue = JobQueue.init(testing.allocator);
    defer queue.deinit();
    var canceled: CanceledMutationLighting = .{};
    defer canceled.drain(false);
    defer queue.stop();
    try runQueuedRelightRetry(&queue, &canceled, &coordinator);
    try testing.expect(!chunk.relight_pending and chunk.hasCurrentLighting() and east.hasCurrentLighting());
    try testing.expectEqualSlices(world_core.PackedLight, &reference.light, &chunk.light);
    try testing.expectEqualSlices(world_core.PackedLight, &reference_east.light, &east.light);
}

test "canceled seam edit retries without waiting for lighting or storage writers" {
    const testing = std.testing;
    const Lighting = @import("lighting_engine.zig").WorldLightingEngine;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    var reference = ChunkStorage.init(testing.allocator);
    defer reference.deinitWithoutRHI();
    const seam_x = world_core.CHUNK_SIZE_X - 1;

    for ([_]*ChunkStorage{ &storage, &reference }) |world| {
        const center = &(try world.getOrCreate(0, 0)).chunk;
        const east = &(try world.getOrCreate(1, 0)).chunk;
        for ([_]*Chunk{ center, east }) |chunk| {
            chunk.fill(.stone);
            chunk.generated = true;
            chunk.state = .generated;
        }
        center.setBlock(seam_x - 1, 4, 4, .torch);
        east.setBlock(0, 4, 4, .air);
        if (world == &reference) center.setBlock(seam_x, 4, 4, .air);
        var lighting = Lighting.init(world, testing.allocator);
        try lighting.recomputeArea(0, 0, seam_x, 4);
    }

    var mesh_queue = JobQueue.init(testing.allocator);
    defer mesh_queue.deinit();
    var canceled: CanceledMutationLighting = .{};
    defer canceled.drain(false);
    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, &mesh_queue, undefined, 1, &gpu);
    defer coordinator.deinit();
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    const result = (try mutation.applyBlockMutation(seam_x, 4, 4, .air)).?;
    try testing.expect(try queueMutationLighting(&mesh_queue, &canceled, &coordinator, &mutation, result));
    mesh_queue.setPaused(true);
    try testing.expectEqual(@as(usize, 0), mesh_queue.count());
    try testing.expectEqual(@as(u4, 0), storage.get(1, 0).?.chunk.getBlockLight(0, 4, 4));

    const chunk = &result.chunk_data.chunk;
    const canceled_job = canceled.head.?;
    {
        storage.lighting_mutex.lock();
        defer storage.lighting_mutex.unlock();
        {
            storage.chunks_mutex.lock();
            defer storage.chunks_mutex.unlock();
            canceled.drain(true);
            try testing.expectEqual(canceled_job, canceled.head.?);
            try testing.expectEqual(@as(u32, 1), chunk.pin_count.load(.acquire));
        }
        // The frame can move the pin from the canceled job to the retry list
        // despite the lighting writer. The paused mesh queue cannot accept it.
        canceled.drain(true);
        try testing.expect(canceled.head == null);
        enqueueRelightRetry(&mesh_queue, &canceled, &coordinator);
        mesh_queue.setPaused(false);
        {
            storage.chunks_mutex.lock();
            defer storage.chunks_mutex.unlock();
            enqueueRelightRetry(&mesh_queue, &canceled, &coordinator);
        }
        {
            mesh_queue.mutex.lock();
            defer mesh_queue.mutex.unlock();
            enqueueRelightRetry(&mesh_queue, &canceled, &coordinator);
        }
        try testing.expectEqual(@as(usize, 0), mesh_queue.count());
        try testing.expect(chunk.relight_pending);
        try testing.expectEqual(@as(u32, 1), chunk.pin_count.load(.acquire));
        enqueueRelightRetry(&mesh_queue, &canceled, &coordinator);
        try testing.expect(!chunk.relight_pending);
        try testing.expectEqual(@as(u32, 1), chunk.pin_count.load(.acquire));
    }
    try testing.expectEqual(@as(usize, 1), mesh_queue.count());
    const job = mesh_queue.pop().?.data.generic;
    job.process_fn(job.context);
    try testing.expect(!chunk.isPinned());
    for ([_]i32{ 0, 1 }) |cx| {
        try testing.expectEqualSlices(world_core.PackedLight, &reference.get(cx, 0).?.chunk.light, &storage.get(cx, 0).?.chunk.light);
    }
    try testing.expect(storage.get(1, 0).?.chunk.getBlockLight(0, 4, 4) > 0);
}

test "two canceled edits stay resident until each seam relight finishes" {
    const testing = std.testing;
    const Lighting = @import("lighting_engine.zig").WorldLightingEngine;
    var storage = ChunkStorage.init(testing.allocator);
    defer storage.deinitWithoutRHI();
    const left = &(try storage.getOrCreate(-1, 0)).chunk;
    const center = &(try storage.getOrCreate(0, 0)).chunk;
    const right = &(try storage.getOrCreate(1, 0)).chunk;
    for ([_]*Chunk{ left, center, right }) |chunk| {
        chunk.fill(.stone);
        chunk.generated = true;
        chunk.state = .generated;
    }
    const seam_x = world_core.CHUNK_SIZE_X - 1;
    left.setBlock(seam_x, 4, 4, .torch);
    center.setBlock(0, 4, 4, .air);
    center.setBlock(seam_x, 4, 4, .air);
    right.setBlock(0, 4, 4, .torch);
    var lighting = Lighting.init(&storage, testing.allocator);
    try lighting.recomputeArea(0, 0, 0, 0);
    try testing.expect(center.getBlockLight(0, 4, 4) > 0);
    try testing.expect(center.getBlockLight(seam_x, 4, 4) > 0);

    var queue = JobQueue.init(testing.allocator);
    defer queue.deinit();
    var canceled: CanceledMutationLighting = .{};
    defer canceled.drain(false);
    defer queue.stop();
    var gpu = GpuAccelerationCoordinator.init(null, null);
    var coordinator = try ChunkQueueCoordinator.init(testing.allocator, &storage, undefined, undefined, undefined, &queue, undefined, 1, &gpu);
    defer coordinator.deinit();
    var mutation = WorldMutationCoordinator.init(&storage, testing.allocator, null, false);
    for ([_]i32{ -1, world_core.CHUNK_SIZE_X }) |x| {
        const result = (try mutation.applyBlockMutation(x, 4, 4, .stone)).?;
        try testing.expect(try queueMutationLighting(&queue, &canceled, &coordinator, &mutation, result));
    }
    queue.setPaused(true);
    try testing.expect(!canUnloadChunk(left) and !canUnloadChunk(right));
    queue.setPaused(false);
    canceled.drain(true);
    try testing.expect(left.isPinned() and right.isPinned());
    const first = coordinator.relight_retry_head.?;
    {
        var failing = testing.FailingAllocator.init(testing.allocator, .{ .fail_index = 0 });
        coordinator.allocator = failing.allocator();
        defer coordinator.allocator = testing.allocator;
        enqueueRelightRetry(&queue, &canceled, &coordinator);
        try testing.expectEqual(@as(usize, 0), queue.count());
        try testing.expectEqual(first, coordinator.relight_retry_head.?);
        try testing.expectEqual(@as(u32, 1), first.pin_count.load(.acquire));
    }
    try runQueuedRelightRetry(&queue, &canceled, &coordinator);

    // An unload boundary can now separate either edited chunk from the
    // center. The one whose retry is still pending must remain resident.
    try testing.expect(canUnloadChunk(left) != canUnloadChunk(right));
    try testing.expect(!center.hasCurrentLighting());
    if (!left.relight_pending) try testing.expectEqual(@as(u4, 0), center.getBlockLight(0, 4, 4));
    if (!right.relight_pending) try testing.expectEqual(@as(u4, 0), center.getBlockLight(seam_x, 4, 4));
    try runQueuedRelightRetry(&queue, &canceled, &coordinator);
    try testing.expect(canUnloadChunk(left) and canUnloadChunk(right));
    try testing.expect(center.hasCurrentLighting());
    try testing.expectEqual(@as(u4, 0), center.getBlockLight(0, 4, 4));
    try testing.expectEqual(@as(u4, 0), center.getBlockLight(seam_x, 4, 4));
}

fn runQueuedRelightRetry(queue: *JobQueue, canceled: *CanceledMutationLighting, coordinator: *ChunkQueueCoordinator) !void {
    enqueueRelightRetry(queue, canceled, coordinator);
    try std.testing.expectEqual(@as(usize, 1), queue.count());
    const job = queue.pop().?.data.generic;
    job.process_fn(job.context);
}
