const std = @import("std");
const c = @import("c").c;
const rhi = @import("engine-rhi").rhi;

const GpuPass = enum {
    frame,
    shadow_0,
    shadow_1,
    shadow_2,
    shadow_3,
    g_pass,
    ssao,
    lpv_compute,
    sky,
    opaque_pass,
    bloom,
    fxaa,
    post_process,
    water_reflection,
    water,
    cloud,
    entity,
    taa,
    mesh_build,
};

pub const PASS_COUNT = std.meta.fields(GpuPass).len;
pub const QUERY_COUNT_PER_FRAME = PASS_COUNT * 2;

fn mapPassName(name: []const u8) ?GpuPass {
    if (std.mem.eql(u8, name, "ShadowPass0")) return .shadow_0;
    if (std.mem.eql(u8, name, "ShadowPass1")) return .shadow_1;
    if (std.mem.eql(u8, name, "ShadowPass2")) return .shadow_2;
    if (std.mem.eql(u8, name, "ShadowPass3")) return .shadow_3;
    if (std.mem.eql(u8, name, "GPass")) return .g_pass;
    if (std.mem.eql(u8, name, "SSAOPass")) return .ssao;
    if (std.mem.eql(u8, name, "LPVPass")) return .lpv_compute;
    if (std.mem.eql(u8, name, "SkyPass")) return .sky;
    if (std.mem.eql(u8, name, "OpaquePass")) return .opaque_pass;
    if (std.mem.eql(u8, name, "BloomPass")) return .bloom;
    if (std.mem.eql(u8, name, "FXAAPass")) return .fxaa;
    if (std.mem.eql(u8, name, "PostProcessPass")) return .post_process;
    if (std.mem.eql(u8, name, "WaterReflectionPass")) return .water_reflection;
    if (std.mem.eql(u8, name, "WaterPass")) return .water;
    if (std.mem.eql(u8, name, "CloudPass")) return .cloud;
    if (std.mem.eql(u8, name, "EntityPass")) return .entity;
    if (std.mem.eql(u8, name, "TAAPass")) return .taa;
    if (std.mem.eql(u8, name, "MeshBuildPass")) return .mesh_build;
    return null;
}

pub fn beginFrameTiming(ctx: anytype) void {
    const frame = ctx.frames.current_frame;
    resetFrameTiming(ctx, frame);
    if (ctx.timing.query_pool == null) return;
    // Latch diagnostic timing for this recording: UI settings can change
    // between beginFrame and submission, including in the middle of a pass.
    ctx.timing.record_passes = ctx.timing.timing_enabled;
    const adaptive = ctx.dynamic_resolution.enabled and ctx.dynamic_resolution.min_scale != ctx.dynamic_resolution.max_scale;
    if (!ctx.timing.record_passes and !adaptive) return;
    const count: u32 = if (ctx.timing.record_passes) QUERY_COUNT_PER_FRAME else 2;
    c.vkCmdResetQueryPool(ctx.frames.command_buffers[frame], ctx.timing.query_pool, @intCast(frame * QUERY_COUNT_PER_FRAME), count);
    beginQuery(ctx, .frame);
}

pub fn beginPassTiming(ctx: anytype, pass_name: []const u8) void {
    if (!ctx.timing.record_passes) return;
    beginQuery(ctx, mapPassName(pass_name) orelse return);
}

fn beginQuery(ctx: anytype, pass: GpuPass) void {
    const cmd = ctx.frames.command_buffers[ctx.frames.current_frame];
    if (cmd == null) return;

    ctx.timing.pass_written[ctx.frames.current_frame][@intFromEnum(pass)] = true;
    const query_index = @as(u32, @intCast(ctx.frames.current_frame * QUERY_COUNT_PER_FRAME)) + @as(u32, @intFromEnum(pass)) * 2;
    c.vkCmdWriteTimestamp(cmd, c.VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, ctx.timing.query_pool, query_index);
}

pub fn endPassTiming(ctx: anytype, pass_name: []const u8) void {
    if (!ctx.timing.record_passes) return;
    endQuery(ctx, mapPassName(pass_name) orelse return);
}

pub fn endFrameTiming(ctx: anytype) void {
    endQuery(ctx, .frame);
}

fn endQuery(ctx: anytype, pass: GpuPass) void {
    if (!ctx.timing.pass_written[ctx.frames.current_frame][@intFromEnum(pass)]) return;
    const cmd = ctx.frames.command_buffers[ctx.frames.current_frame];
    if (cmd == null) return;

    const query_index = @as(u32, @intCast(ctx.frames.current_frame * QUERY_COUNT_PER_FRAME)) + @as(u32, @intFromEnum(pass)) * 2 + 1;
    c.vkCmdWriteTimestamp(cmd, c.VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, ctx.timing.query_pool, query_index);
}

pub fn resetFrameTiming(ctx: anytype, frame: usize) void {
    ctx.timing.record_passes = false;
    ctx.timing.submitted_indices[frame] = null;
    ctx.timing.pass_written[frame] = .{false} ** PASS_COUNT;
}

fn readPassMs(ctx: anytype, frame: usize, pass: GpuPass, period: f32) ?f32 {
    if (!ctx.timing.pass_written[frame][@intFromEnum(pass)]) return 0.0;

    const query_index = frame * QUERY_COUNT_PER_FRAME + @as(usize, @intFromEnum(pass)) * 2;
    var results: [2]u64 = .{ 0, 0 };
    const res = c.vkGetQueryPoolResults(
        ctx.vulkan_device.vk_device,
        ctx.timing.query_pool,
        @intCast(query_index),
        results.len,
        @sizeOf(@TypeOf(results)),
        &results,
        @sizeOf(u64),
        c.VK_QUERY_RESULT_64_BIT,
    );

    if (res != c.VK_SUCCESS) return null;
    const ticks = (results[1] -% results[0]) & ctx.vulkan_device.timestamp_mask;
    return @as(f32, @floatFromInt(ticks)) * period / 1e6;
}

pub fn processTimingResults(ctx: anytype) void {
    const latest = &ctx.timing.timing_results;
    latest.submitted_frame_index = null;
    latest.completed_frame_index = null;
    if (readFrameTiming(ctx, ctx.frames.current_frame)) |completed| {
        const fence_wait_ms = latest.fence_wait_ms;
        latest.* = completed;
        latest.fence_wait_ms = fence_wait_ms;
    }
}

pub fn collectPendingTimings(ctx: anytype) !rhi.IDeviceTiming.PendingResults {
    if (ctx.frames.frame_in_progress) return error.InvalidState;
    if (ctx.frames.retirement_error) |err| return err;
    var results: rhi.IDeviceTiming.PendingResults = .{null} ** rhi.MAX_FRAMES_IN_FLIGHT;
    for (&results, 0..) |*result, frame| {
        if (!hasSubmittedQueries(ctx, frame)) continue;
        try @import("utils.zig").checkVk(c.vkWaitForFences(ctx.vulkan_device.vk_device, 1, &ctx.frames.in_flight_fences[frame], c.VK_TRUE, std.math.maxInt(u64)));
        result.* = readFrameTiming(ctx, frame) orelse return error.TimestampReadbackFailed;
    }
    return results;
}

fn hasSubmittedQueries(ctx: anytype, frame: usize) bool {
    return ctx.timing.query_pool != null and ctx.timing.submitted_indices[frame] != null and ctx.timing.pass_written[frame][@intFromEnum(GpuPass.frame)];
}

fn readFrameTiming(ctx: anytype, frame: usize) ?rhi.GpuTimingResults {
    if (!hasSubmittedQueries(ctx, frame)) return null;
    const period = ctx.vulkan_device.timestamp_period;
    const sky = readPassMs(ctx, frame, .sky, period) orelse return null;
    const opaque_ms = readPassMs(ctx, frame, .opaque_pass, period) orelse return null;
    return .{
        .completed_frame_index = ctx.timing.submitted_indices[frame],
        .shadow_pass_ms = .{
            readPassMs(ctx, frame, .shadow_0, period) orelse return null,
            readPassMs(ctx, frame, .shadow_1, period) orelse return null,
            readPassMs(ctx, frame, .shadow_2, period) orelse return null,
            readPassMs(ctx, frame, .shadow_3, period) orelse return null,
        },
        .sky_pass_ms = sky,
        .opaque_pass_ms = opaque_ms,
        .main_pass_ms = sky + opaque_ms,
        .g_pass_ms = readPassMs(ctx, frame, .g_pass, period) orelse return null,
        .ssao_pass_ms = readPassMs(ctx, frame, .ssao, period) orelse return null,
        .lpv_pass_ms = readPassMs(ctx, frame, .lpv_compute, period) orelse return null,
        .bloom_pass_ms = readPassMs(ctx, frame, .bloom, period) orelse return null,
        .fxaa_pass_ms = readPassMs(ctx, frame, .fxaa, period) orelse return null,
        .post_process_pass_ms = readPassMs(ctx, frame, .post_process, period) orelse return null,
        .water_reflection_pass_ms = readPassMs(ctx, frame, .water_reflection, period) orelse return null,
        .water_pass_ms = readPassMs(ctx, frame, .water, period) orelse return null,
        .cloud_pass_ms = readPassMs(ctx, frame, .cloud, period) orelse return null,
        .entity_pass_ms = readPassMs(ctx, frame, .entity, period) orelse return null,
        .taa_pass_ms = readPassMs(ctx, frame, .taa, period) orelse return null,
        .mesh_build_pass_ms = readPassMs(ctx, frame, .mesh_build, period) orelse return null,
        // Pass intervals overlap; only the enclosing pair measures elapsed time.
        .total_gpu_ms = readPassMs(ctx, frame, .frame, period) orelse return null,
    };
}
