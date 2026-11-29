const std = @import("std");
const testing = std.testing;
const rhi = @import("engine-rhi").rhi;
const c = @import("c").c;
const Mat4 = @import("engine-math").Mat4;
const Vec3 = @import("engine-math").Vec3;

test {
    _ = @import("vulkan/dynamic_resolution.zig");
    _ = @import("vulkan/rhi_frame_orchestration_tests.zig");
}

const MockContext = struct {
    bind_texture_called: bool = false,
    draw_called: bool = false,
    draw_depth_texture_called: bool = false,
    sky_pipeline_requested: bool = false,
    sky_pipeline_ready: bool = false,
    dynamic_resolution_called: bool = false,
    dynamic_resolution_enabled: bool = false,
    dynamic_resolution_min_scale: f32 = 0.0,
    dynamic_resolution_max_scale: f32 = 0.0,
    dynamic_resolution_target_fps: u32 = 0,
    resolution_scale: f32 = 1.0,
    clear_color: Vec3 = Vec3.zero,

    fn bindTexture(ptr: *anyopaque, handle: rhi.TextureHandle, slot: u32) void {
        const self: *MockContext = @ptrCast(@alignCast(ptr));
        _ = handle;
        _ = slot;
        self.bind_texture_called = true;
    }
    fn bindBuffer(ptr: *anyopaque, handle: rhi.BufferHandle, usage: rhi.BufferUsage) void {
        _ = ptr;
        _ = handle;
        _ = usage;
    }
    fn pushConstants(ptr: *anyopaque, stages: rhi.ShaderStageFlags, offset: u32, size: u32, data: *const anyopaque) void {
        _ = ptr;
        _ = stages;
        _ = offset;
        _ = size;
        _ = data;
    }
    fn draw(ptr: *anyopaque, handle: rhi.BufferHandle, count: u32, mode: rhi.DrawMode) void {
        const self: *MockContext = @ptrCast(@alignCast(ptr));
        _ = handle;
        _ = count;
        _ = mode;
        self.draw_called = true;
    }
    fn drawOffset(ptr: *anyopaque, handle: rhi.BufferHandle, count: u32, mode: rhi.DrawMode, offset: usize) void {
        _ = ptr;
        _ = handle;
        _ = count;
        _ = mode;
        _ = offset;
    }
    fn drawIndexed(ptr: *anyopaque, vbo: rhi.BufferHandle, ebo: rhi.BufferHandle, count: u32) void {
        _ = ptr;
        _ = vbo;
        _ = ebo;
        _ = count;
    }
    fn drawIndirect(ptr: *anyopaque, handle: rhi.BufferHandle, command_buffer: rhi.BufferHandle, offset: usize, draw_count: u32, stride: u32) void {
        _ = ptr;
        _ = handle;
        _ = command_buffer;
        _ = offset;
        _ = draw_count;
        _ = stride;
    }
    fn drawIndirectCount(_: *anyopaque, _: rhi.BufferHandle, _: rhi.BufferHandle, _: usize, _: rhi.BufferHandle, _: usize, _: u32, _: u32) bool {
        return false;
    }
    fn drawInstance(ptr: *anyopaque, handle: rhi.BufferHandle, count: u32, instance_index: u32) void {
        _ = ptr;
        _ = handle;
        _ = count;
        _ = instance_index;
    }
    fn setViewport(ptr: *anyopaque, width: u32, height: u32) void {
        _ = ptr;
        _ = width;
        _ = height;
    }

    fn getNativeCommandBuffer(ptr: *anyopaque) u64 {
        _ = ptr;
        return 0;
    }
    fn getNativeSwapchainExtent(ptr: *anyopaque) [2]u32 {
        _ = ptr;
        return .{ 800, 600 };
    }
    fn getNativeDevice(ptr: *anyopaque) u64 {
        _ = ptr;
        return 0;
    }
    fn getNativeInstance(ptr: *anyopaque) u64 {
        _ = ptr;
        return 0;
    }
    fn getNativePhysicalDevice(ptr: *anyopaque) u64 {
        _ = ptr;
        return 0;
    }
    fn getNativeQueue(ptr: *anyopaque) u64 {
        _ = ptr;
        return 0;
    }
    fn getNativeQueueFamily(ptr: *anyopaque) u32 {
        _ = ptr;
        return 0;
    }
    fn getNativeDescriptorPool(ptr: *anyopaque) u64 {
        _ = ptr;
        return 0;
    }
    fn getNativeUiRenderPass(ptr: *anyopaque) u64 {
        _ = ptr;
        return 0;
    }
    fn getNativeSwapchainImageCount(ptr: *anyopaque) u32 {
        _ = ptr;
        return 2;
    }
    fn computeSsao(ptr: *anyopaque, proj: Mat4, inv_proj: Mat4) void {
        _ = ptr;
        _ = proj;
        _ = inv_proj;
    }

    fn drawDebugShadowMap(ptr: *anyopaque, cascade_index: usize, depth_map_handle: rhi.TextureHandle) void {
        _ = ptr;
        _ = cascade_index;
        _ = depth_map_handle;
    }

    fn drawSky(ptr: *anyopaque, params: rhi.SkyParams) rhi.RhiError!void {
        const self: *MockContext = @ptrCast(@alignCast(ptr));
        _ = params;
        self.sky_pipeline_requested = true;
        if (!self.sky_pipeline_ready) return error.SkyPipelineNotReady;
    }

    fn beginWaterDraw(ptr: *anyopaque, reflection: rhi.TextureHandle, scene_depth: rhi.TextureHandle) bool {
        _ = ptr;
        return reflection != 0 and scene_depth != 0;
    }

    fn endWaterDraw(ptr: *anyopaque) void {
        _ = ptr;
    }

    fn getEncoder(ptr: *anyopaque) rhi.IGraphicsCommandEncoder {
        return .{ .ptr = ptr, .vtable = &MOCK_ENCODER_VTABLE };
    }

    fn getStateContext(ptr: *anyopaque) rhi.IRenderStateContext {
        return .{ .ptr = ptr, .vtable = &MOCK_STATE_VTABLE };
    }

    fn setClearColor(ptr: *anyopaque, color: Vec3) void {
        const self: *MockContext = @ptrCast(@alignCast(ptr));
        self.clear_color = color;
    }

    fn isTimingEnabled(ptr: *anyopaque) bool {
        _ = ptr;
        return false;
    }
    fn setTimingEnabled(ptr: *anyopaque, enabled: bool) void {
        _ = ptr;
        _ = enabled;
    }
    fn beginPassTiming(ptr: *anyopaque, name: []const u8) void {
        _ = ptr;
        _ = name;
    }
    fn endPassTiming(ptr: *anyopaque, name: []const u8) void {
        _ = ptr;
        _ = name;
    }
    fn getTimingResults(ptr: *anyopaque) rhi.GpuTimingResults {
        _ = ptr;
        return std.mem.zeroes(rhi.GpuTimingResults);
    }

    fn collectPendingTimings(_: *anyopaque) anyerror!rhi.IDeviceTiming.PendingResults {
        return .{null} ** rhi.MAX_FRAMES_IN_FLIGHT;
    }

    fn setDynamicResolution(ptr: *anyopaque, enabled: bool, min_scale: f32, max_scale: f32, target_fps: u32) void {
        const self: *MockContext = @ptrCast(@alignCast(ptr));
        self.dynamic_resolution_called = true;
        self.dynamic_resolution_enabled = enabled;
        self.dynamic_resolution_min_scale = min_scale;
        self.dynamic_resolution_max_scale = max_scale;
        self.dynamic_resolution_target_fps = target_fps;
    }

    fn getResolutionScale(ptr: *anyopaque) f32 {
        const self: *MockContext = @ptrCast(@alignCast(ptr));
        return self.resolution_scale;
    }

    fn createCullingSystem(ptr: *anyopaque, allocator: std.mem.Allocator, max_chunks: usize) anyerror!?rhi.ICullingSystem {
        _ = ptr;
        _ = allocator;
        _ = max_chunks;
        return null;
    }
    fn getRenderResolution(ptr: *anyopaque) rhi.RenderResolution {
        _ = ptr;
        return .{ .width = 1920, .height = 1080 };
    }

    fn getShadowMapHandle(ptr: *anyopaque, cascade_index: u32) rhi.TextureHandle {
        _ = ptr;
        _ = cascade_index;
        return 0;
    }

    fn getWaterReflectionHandle(ptr: *anyopaque) rhi.TextureHandle {
        _ = ptr;
        return 0;
    }

    fn getWaterSceneDepthHandle(ptr: *anyopaque) rhi.TextureHandle {
        _ = ptr;
        return 0;
    }

    fn computeWaterReflectedViewProj(ptr: *anyopaque, view: Mat4, proj: Mat4, camera_pos: Vec3) Mat4 {
        _ = ptr;
        _ = view;
        _ = proj;
        _ = camera_pos;
        return Mat4.identity;
    }

    fn drawDepthTexture(ptr: *anyopaque, texture: rhi.TextureHandle, rect: rhi.Rect) void {
        const self: *MockContext = @ptrCast(@alignCast(ptr));
        _ = texture;
        _ = rect;
        self.draw_depth_texture_called = true;
    }

    fn bindComputePipeline(ptr: *anyopaque, pipeline: rhi.ComputePipeline) void {
        _ = ptr;
        _ = pipeline;
    }
    fn bindDescriptorSet(ptr: *anyopaque, pipeline: rhi.ComputePipeline, frame_index: usize) void {
        _ = ptr;
        _ = pipeline;
        _ = frame_index;
    }
    fn createComputeBuffer(ptr: *anyopaque, size: usize, host_visible: bool) rhi.RhiError!rhi.ComputeBuffer {
        _ = ptr;
        _ = size;
        _ = host_visible;
        return .{};
    }
    fn destroyComputeBuffer(ptr: *anyopaque, buffer: *rhi.ComputeBuffer) void {
        _ = ptr;
        buffer.* = .{};
    }
    fn createComputePipeline(ptr: *anyopaque, allocator: std.mem.Allocator, shader_path: []const u8, storage_binding_count: u32, push_constant_size: u32) anyerror!rhi.ComputePipeline {
        _ = ptr;
        _ = allocator;
        _ = shader_path;
        _ = storage_binding_count;
        _ = push_constant_size;
        return .{};
    }
    fn updateComputeDescriptors(ptr: *anyopaque, pipeline: rhi.ComputePipeline, frame_index: usize, buffers: []const rhi.ComputeBufferBinding) void {
        _ = ptr;
        _ = pipeline;
        _ = frame_index;
        _ = buffers;
    }
    fn destroyComputePipeline(ptr: *anyopaque, pipeline: *rhi.ComputePipeline) void {
        _ = ptr;
        pipeline.* = .{};
    }
    fn dispatchCompute(ptr: *anyopaque, group_count_x: u32, group_count_y: u32, group_count_z: u32) void {
        _ = ptr;
        _ = group_count_x;
        _ = group_count_y;
        _ = group_count_z;
    }
    fn pushComputeConstants(ptr: *anyopaque, pipeline: rhi.ComputePipeline, offset: u32, size: u32, data: *const anyopaque) void {
        _ = ptr;
        _ = pipeline;
        _ = offset;
        _ = size;
        _ = data;
    }
    fn fillComputeBuffer(ptr: *anyopaque, buffer: rhi.ComputeBuffer, offset: u64, size: u64, data: u32) void {
        _ = ptr;
        _ = buffer;
        _ = offset;
        _ = size;
        _ = data;
    }
    fn copyComputeBuffer(ptr: *anyopaque, src_buffer: rhi.ComputeBufferBinding, dst_buffer: rhi.ComputeBufferBinding, src_offset: u64, dst_offset: u64, size: u64) void {
        _ = ptr;
        _ = src_buffer;
        _ = dst_buffer;
        _ = src_offset;
        _ = dst_offset;
        _ = size;
    }
    fn computePipelineBarrier(ptr: *anyopaque, src_stage: rhi.PipelineStageFlags, dst_stage: rhi.PipelineStageFlags, src_access: rhi.AccessFlags, dst_access: rhi.AccessFlags) void {
        _ = ptr;
        _ = src_stage;
        _ = dst_stage;
        _ = src_access;
        _ = dst_access;
    }
    fn computeBufferBarrier(ptr: *anyopaque, buffer: rhi.ComputeBufferBinding, src_stage: rhi.PipelineStageFlags, dst_stage: rhi.PipelineStageFlags, src_access: rhi.AccessFlags, dst_access: rhi.AccessFlags, offset: u64, size: u64) void {
        _ = ptr;
        _ = buffer;
        _ = src_stage;
        _ = dst_stage;
        _ = src_access;
        _ = dst_access;
        _ = offset;
        _ = size;
    }
    fn waitForFrameFence(ptr: *anyopaque, frame_index: usize) bool {
        _ = ptr;
        _ = frame_index;
        return true;
    }
    fn hasCommandBuffer(ptr: *anyopaque) bool {
        _ = ptr;
        return true;
    }

    const MOCK_RENDER_VTABLE = rhi.IRenderContext.VTable{
        .beginFrame = undefined,
        .endFrame = undefined,
        .abortFrame = undefined,
        .requestSwapchainRecreate = undefined,
        .getEncoder = MockContext.getEncoder,
        .getStateContext = MockContext.getStateContext,
        .setClearColor = setClearColor,
    };

    const MOCK_PASSES_VTABLE = rhi.IPassOrchestrationContext.VTable{
        .beginMainPass = undefined,
        .endMainPass = undefined,
        .beginPostProcessPass = undefined,
        .endPostProcessPass = undefined,
        .beginGPass = undefined,
        .endGPass = undefined,
        .beginFXAAPass = undefined,
        .endFXAAPass = undefined,
    };

    const MOCK_POST_PROCESS_VTABLE = rhi.IPostProcessContext.VTable{
        .computeBloom = undefined,
        .computeTAA = undefined,
        .computeDepthPyramid = undefined,
    };

    const MOCK_EFFECTS_VTABLE = rhi.IRenderEffectsContext.VTable{
        .drawSky = drawSky,
        .beginWaterDraw = beginWaterDraw,
        .endWaterDraw = endWaterDraw,
    };

    const MOCK_NATIVE_VTABLE = rhi.VulkanNativeHandles.VTable{
        .getCommandBuffer = getNativeCommandBuffer,
        .getSwapchainExtent = getNativeSwapchainExtent,
        .getDevice = getNativeDevice,
        .getInstance = getNativeInstance,
        .getPhysicalDevice = getNativePhysicalDevice,
        .getQueue = getNativeQueue,
        .getQueueFamily = getNativeQueueFamily,
        .getDescriptorPool = getNativeDescriptorPool,
        .getUiRenderPass = getNativeUiRenderPass,
        .getSwapchainImageCount = getNativeSwapchainImageCount,
    };

    const MOCK_SSAO_VTABLE = rhi.ISSAOContext.VTable{
        .compute = computeSsao,
    };

    const MOCK_DEBUG_OVERLAY_VTABLE = rhi.IDebugOverlayContext.VTable{
        .drawDebugShadowMap = drawDebugShadowMap,
    };

    const MOCK_WATER_VTABLE = rhi.IWaterContext.VTable{
        .beginReflectionPass = undefined,
        .endReflectionPass = undefined,
        .getReflectionTextureHandle = getWaterReflectionHandle,
        .getSceneDepthTextureHandle = getWaterSceneDepthHandle,
        .computeReflectedViewProj = computeWaterReflectedViewProj,
    };

    const MOCK_RESOURCES_VTABLE = rhi.IResourceFactory.VTable{
        .createBuffer = createBuffer,
        .uploadBuffer = uploadBuffer,
        .updateBuffer = updateBuffer,
        .destroyBuffer = destroyBuffer,
        .createTexture = createTexture,
        .createTexture3D = createTexture3D,
        .destroyTexture = destroyTexture,
        .updateTexture = updateTexture,
        .createShader = createShader,
        .destroyShader = destroyShader,
        .mapBuffer = mapBuffer,
        .unmapBuffer = unmapBuffer,
    };

    fn createBuffer(ptr: *anyopaque, size: usize, usage: rhi.BufferUsage) rhi.RhiError!rhi.BufferHandle {
        _ = ptr;
        _ = size;
        _ = usage;
        return 1;
    }
    fn uploadBuffer(ptr: *anyopaque, handle: rhi.BufferHandle, data: []const u8) rhi.RhiError!void {
        _ = ptr;
        _ = handle;
        _ = data;
    }
    fn updateBuffer(ptr: *anyopaque, handle: rhi.BufferHandle, offset: usize, data: []const u8) rhi.RhiError!void {
        _ = ptr;
        _ = handle;
        _ = offset;
        _ = data;
    }
    fn destroyBuffer(ptr: *anyopaque, handle: rhi.BufferHandle) void {
        _ = ptr;
        _ = handle;
    }
    fn createTexture(ptr: *anyopaque, width: u32, height: u32, format: rhi.TextureFormat, config: rhi.TextureConfig, data: ?[]const u8) rhi.RhiError!rhi.TextureHandle {
        _ = ptr;
        _ = width;
        _ = height;
        _ = format;
        _ = config;
        _ = data;
        return 1;
    }
    fn createTexture3D(ptr: *anyopaque, width: u32, height: u32, depth: u32, format: rhi.TextureFormat, config: rhi.TextureConfig, data: ?[]const u8) rhi.RhiError!rhi.TextureHandle {
        _ = ptr;
        _ = width;
        _ = height;
        _ = depth;
        _ = format;
        _ = config;
        _ = data;
        return 1;
    }
    fn destroyTexture(ptr: *anyopaque, handle: rhi.TextureHandle) void {
        _ = ptr;
        _ = handle;
    }
    fn updateTexture(ptr: *anyopaque, handle: rhi.TextureHandle, data: []const u8) rhi.RhiError!void {
        _ = ptr;
        _ = handle;
        _ = data;
    }
    fn createShader(ptr: *anyopaque, vertex_src: [*c]const u8, fragment_src: [*c]const u8) rhi.RhiError!rhi.ShaderHandle {
        _ = ptr;
        _ = vertex_src;
        _ = fragment_src;
        return 1;
    }
    fn destroyShader(ptr: *anyopaque, handle: rhi.ShaderHandle) void {
        _ = ptr;
        _ = handle;
    }
    fn mapBuffer(ptr: *anyopaque, handle: rhi.BufferHandle) rhi.RhiError!?*anyopaque {
        _ = ptr;
        _ = handle;
        return null;
    }
    fn unmapBuffer(ptr: *anyopaque, handle: rhi.BufferHandle) void {
        _ = ptr;
        _ = handle;
    }

    const MOCK_QUERY_VTABLE = rhi.IDeviceQuery.VTable{
        .getFrameIndex = undefined,
        .supportsIndirectFirstInstance = undefined,
        .supportsIndirectCount = undefined,
        .getMaxAnisotropy = undefined,
        .getMaxMSAASamples = undefined,
        .getFaultCount = undefined,
        .getValidationErrorCount = undefined,
        .getDrawCallCount = undefined,
        .getDeviceLocalVramBytes = undefined,
        .getRenderResolution = getRenderResolution,
        .waitIdle = undefined,
    };

    const MOCK_COMPUTE_VTABLE = rhi.IComputeContext.VTable{
        .bindComputePipeline = bindComputePipeline,
        .bindDescriptorSet = bindDescriptorSet,
        .createComputeBuffer = createComputeBuffer,
        .destroyComputeBuffer = destroyComputeBuffer,
        .createComputePipeline = createComputePipeline,
        .updateComputeDescriptors = updateComputeDescriptors,
        .destroyComputePipeline = destroyComputePipeline,
        .dispatch = dispatchCompute,
        .pushConstants = pushComputeConstants,
        .fillBuffer = fillComputeBuffer,
        .copyBuffer = copyComputeBuffer,
        .pipelineBarrier = computePipelineBarrier,
        .bufferBarrier = computeBufferBarrier,
        .waitForFrameFence = waitForFrameFence,
        .hasCommandBuffer = hasCommandBuffer,
    };

    const MOCK_SHADOW_VTABLE = rhi.IShadowContext.VTable{
        .beginPass = undefined,
        .endPass = undefined,
        .updateUniforms = undefined,
        .getShadowMapHandle = getShadowMapHandle,
    };

    const MOCK_UI_VTABLE = rhi.IUIContext.VTable{
        .beginPass = undefined,
        .endPass = undefined,
        .drawRect = undefined,
        .drawTexture = undefined,
        .drawTextureRegion = undefined,
        .drawDepthTexture = drawDepthTexture,
        .bindPipeline = undefined,
        .drawIndexedGeometry = undefined,
        .setScissorRegion = undefined,
    };

    const MOCK_TIMING_VTABLE = rhi.IDeviceTiming.VTable{
        .beginPassTiming = beginPassTiming,
        .endPassTiming = endPassTiming,
        .getTimingResults = getTimingResults,
        .collectPendingTimings = collectPendingTimings,
        .isTimingEnabled = isTimingEnabled,
        .setTimingEnabled = setTimingEnabled,
    };

    const MOCK_QUALITY_VTABLE = rhi.IRenderQualityOptions.VTable{
        .setWireframe = undefined,
        .setTexturesEnabled = undefined,
        .setDebugShadowView = undefined,
        .setShadowDebugChannel = undefined,
        .getTerrainDebugChannel = undefined,
        .setVSync = undefined,
        .setAnisotropicFiltering = undefined,
        .setVolumetricDensity = undefined,
        .setShadowResolution = undefined,
        .setMSAA = undefined,
        .setFXAA = undefined,
        .setBloom = undefined,
        .setBloomIntensity = undefined,
        .setVignetteEnabled = undefined,
        .setVignetteIntensity = undefined,
        .setFilmGrainEnabled = undefined,
        .setFilmGrainIntensity = undefined,
        .setColorGradingEnabled = undefined,
        .setColorGradingIntensity = undefined,
        .setTAABlendFactor = undefined,
        .setTAAVelocityRejection = undefined,
        .setDynamicResolution = setDynamicResolution,
        .getResolutionScale = getResolutionScale,
    };

    const MOCK_RECOVERY_VTABLE = rhi.IDeviceRecovery.VTable{
        .recover = undefined,
    };

    const MOCK_CULLING_FACTORY_VTABLE = rhi.ICullingSystemFactory.VTable{
        .createCullingSystem = createCullingSystem,
    };

    const MOCK_SCREENSHOT_VTABLE = rhi.IScreenshotContext.VTable{
        .captureFrame = undefined,
    };

    const MOCK_VULKAN_RHI_VTABLE = rhi.RHI.VTable{
        .init = undefined,
        .deinit = undefined,
        .resources = &MOCK_RESOURCES_VTABLE,
        .render = &MOCK_RENDER_VTABLE,
        .passes = &MOCK_PASSES_VTABLE,
        .post_process = &MOCK_POST_PROCESS_VTABLE,
        .effects = &MOCK_EFFECTS_VTABLE,
        .vulkan = &MOCK_NATIVE_VTABLE,
        .ssao = &MOCK_SSAO_VTABLE,
        .debug_overlay = &MOCK_DEBUG_OVERLAY_VTABLE,
        .shadow = &MOCK_SHADOW_VTABLE,
        .water = &MOCK_WATER_VTABLE,
        .compute = &MOCK_COMPUTE_VTABLE,
        .ui = &MOCK_UI_VTABLE,
        .query = &MOCK_QUERY_VTABLE,
        .timing = &MOCK_TIMING_VTABLE,
        .quality = &MOCK_QUALITY_VTABLE,
        .recovery = &MOCK_RECOVERY_VTABLE,
        .culling_factory = &MOCK_CULLING_FACTORY_VTABLE,
        .screenshot = &MOCK_SCREENSHOT_VTABLE,
    };

    const MOCK_ENCODER_VTABLE = rhi.IGraphicsCommandEncoder.VTable{
        .bindTexture = bindTexture,
        .bindBuffer = bindBuffer,
        .pushConstants = pushConstants,
        .draw = draw,
        .drawOffset = drawOffset,
        .drawIndexed = drawIndexed,
        .drawIndirect = drawIndirect,
        .drawIndirectCount = drawIndirectCount,
        .drawInstance = drawInstance,
        .setViewport = setViewport,
    };

    const MOCK_STATE_VTABLE = rhi.IRenderStateContext.VTable{
        .setModelMatrix = undefined,
        .setInstanceBuffer = undefined,
        .setTerrainPipelineBound = undefined,
        .setSelectionMode = undefined,
        .updateGlobalUniforms = undefined,
        .setTextureUniforms = undefined,
    };
};

test "IGraphicsCommandEncoder delegation" {
    var mock = MockContext{};
    const encoder = MockContext.getEncoder(&mock);

    encoder.bindTexture(2, 0);
    try testing.expect(mock.bind_texture_called);

    encoder.draw(3, 3, .triangles);
    try testing.expect(mock.draw_called);
}

test "IRenderContext getEncoder" {
    var mock = MockContext{};
    const ctx = rhi.IRenderContext{ .ptr = &mock, .vtable = &MockContext.MOCK_RENDER_VTABLE };
    const encoder = ctx.getEncoder();

    try testing.expectEqual(@as(?*anyopaque, &mock), encoder.ptr);
    try testing.expectEqual(&MockContext.MOCK_ENCODER_VTABLE, encoder.vtable);

    const state = ctx.getState();
    try testing.expectEqual(@as(?*anyopaque, &mock), state.ptr);
    try testing.expectEqual(&MockContext.MOCK_STATE_VTABLE, state.vtable);
}

test "indirect model uniforms use the instance-data alpha sentinel" {
    const uniforms = @import("vulkan/rhi_draw_submission.zig").indirectModelUniforms();

    try testing.expect(uniforms.color[3] < 0.0);
}

test "AtmosphereSystem.renderSky with null handles" {
    var mock = MockContext{};
    const rhi_instance = rhi.RHI{ .ptr = &mock, .vtable = &MockContext.MOCK_VULKAN_RHI_VTABLE, .device = null };

    const AtmosphereSystem = @import("engine-atmosphere").AtmosphereSystem;
    var system = try AtmosphereSystem.init(testing.allocator);
    defer system.deinit();

    try testing.expectError(error.SkyPipelineNotReady, system.renderSky(rhi_instance.renderContext(), .{
        .cam_pos = Vec3.zero,
        .cam_forward = Vec3.init(0, 0, 1),
        .cam_right = Vec3.init(1, 0, 0),
        .cam_up = Vec3.init(0, 1, 0),
        .sun_dir = Vec3.init(0, -1, 0),
        .sky_color = Vec3.init(0.5, 0.7, 1.0),
        .horizon_color = Vec3.init(0.8, 0.9, 1.0),
        .aspect = 1.77,
        .tan_half_fov = 1.0,
        .sun_intensity = 1.0,
        .moon_intensity = 0.1,
        .time = 0.0,
    }));

    try testing.expect(mock.sky_pipeline_requested);
}

test "SSAOSystem params defaults" {
    const SSAOParams = @import("vulkan/ssao_system.zig").SSAOParams;
    const KERNEL_SIZE = @import("vulkan/ssao_system.zig").KERNEL_SIZE;
    const DEFAULT_RADIUS = @import("vulkan/ssao_system.zig").DEFAULT_RADIUS;
    const DEFAULT_BIAS = @import("vulkan/ssao_system.zig").DEFAULT_BIAS;

    const params = std.mem.zeroes(SSAOParams);
    _ = params;
    // Note: std.mem.zeroes might not use struct defaults if defined with = DEFAULT_RADIUS
    // but in SSAOSystem.init we manually set them.
    // Let's test that the struct layout and constants are accessible.
    try testing.expectEqual(@as(usize, 64), KERNEL_SIZE);
    try testing.expectEqual(@as(f32, 0.5), DEFAULT_RADIUS);
    try testing.expectEqual(@as(f32, 0.025), DEFAULT_BIAS);
}

test "ResourceManager.registerExternalTexture validation" {
    const ResourceManager = @import("vulkan/resource_manager.zig").ResourceManager;
    const VulkanDevice = @import("vulkan_device.zig").VulkanDevice;

    // We don't need a real Vulkan device for this specific test as it only tests map insertion and validation logic
    var dummy_device = VulkanDevice{
        .allocator = testing.allocator,
        .vk_device = null,
        .queue = null,
    };

    var manager = ResourceManager{
        .allocator = testing.allocator,
        .vulkan_device = &dummy_device,
        .buffers = std.AutoHashMap(rhi.BufferHandle, @import("vulkan/resource_manager.zig").VulkanBuffer).init(testing.allocator),
        .next_buffer_handle = 1,
        .textures = std.AutoHashMap(rhi.TextureHandle, @import("vulkan/resource_manager.zig").TextureResource).init(testing.allocator),
        .next_texture_handle = 1,
        .buffer_deletion_queue = undefined,
        .image_deletion_queue = undefined,
        .staging_ring = undefined,
        .transfer = undefined,
    };
    defer manager.textures.deinit();
    defer manager.buffers.deinit();

    const dummy_view: c.VkImageView = @ptrFromInt(0x1234);
    const dummy_sampler: c.VkSampler = @ptrFromInt(0x5678);

    // Test successful registration
    const handle = try manager.registerExternalTexture(128, 128, .rgba, dummy_view, dummy_sampler);
    try testing.expect(handle != 0);
    try testing.expectEqual(@as(usize, 1), manager.textures.count());

    // Test null view validation
    try testing.expectError(error.InvalidImageView, manager.registerExternalTexture(128, 128, .rgba, null, dummy_sampler));

    // Test null sampler validation
    try testing.expectError(error.InvalidImageView, manager.registerExternalTexture(128, 128, .rgba, dummy_view, null));
}

test "RHI render options dynamic resolution" {
    var mock = MockContext{};
    mock.resolution_scale = 0.75;
    const rhi_instance = rhi.RHI{ .ptr = &mock, .vtable = &MockContext.MOCK_VULKAN_RHI_VTABLE, .device = null };

    rhi_instance.options().setDynamicResolution(true, 0.5, 0.9, 120);
    try testing.expect(mock.dynamic_resolution_called);
    try testing.expect(mock.dynamic_resolution_enabled);
    try testing.expectEqual(@as(f32, 0.5), mock.dynamic_resolution_min_scale);
    try testing.expectEqual(@as(f32, 0.9), mock.dynamic_resolution_max_scale);
    try testing.expectEqual(@as(u32, 120), mock.dynamic_resolution_target_fps);
    try testing.expectEqual(@as(f32, 0.75), rhi_instance.options().getResolutionScale());
}
