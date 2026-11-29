//! Compare a reflection scissored to the projected water surface against a full draw.
const std = @import("std");
const testing = std.testing;
const c = @import("c").c;
const fs = @import("fs");
const rhi = @import("engine-rhi");
const math = @import("engine-math");
const graphics = @import("engine-graphics");
const World = @import("world-runtime").World;
const world_core = @import("world-core");
const projectFluidBounds = @import("world-runtime").world_renderer.projectFluidBounds;

const ReflectionScene = struct {
    const Mode = enum { full, scissored, clear_only };
    mode: Mode,
    world: rhi.IWorldRenderView,
    render: rhi.RenderContext,
    vertices: rhi.BufferHandle,
    bounds_matrix: ?math.Mat4 = null,
    region: ?rhi.UVRect = null,

    const vtable = rhi.IWorldRenderView.VTable{
        .render = unreachableDraw,
        .renderFluid = unreachableDraw,
        .renderOpaque = drawReflection,
        .fluidReflectionBounds = bounds,
    };

    fn unreachableDraw(_: *anyopaque, _: math.Mat4, _: math.Vec3) void {
        unreachable;
    }

    fn drawReflection(ptr: *anyopaque, _: math.Mat4, _: math.Vec3) void {
        const self: *ReflectionScene = @ptrCast(@alignCast(ptr));
        self.render.setModelMatrix(.identity, .one);
        self.render.draw(self.vertices, 6, .triangles);
    }

    fn bounds(ptr: *anyopaque, vp: math.Mat4, camera_pos: math.Vec3) ?rhi.UVRect {
        const self: *ReflectionScene = @ptrCast(@alignCast(ptr));
        self.bounds_matrix = vp;
        self.region = switch (self.mode) {
            .full => .full,
            .clear_only => null,
            .scissored => self.world.fluidReflectionBounds(vp, camera_pos),
        };
        return self.region;
    }
};

fn capturePixels(path: []const u8, display: c.VkExtent2D) ![]u8 {
    const size = @as(usize, display.width) * display.height;
    const png = try fs.cwd().readFileAlloc(path, testing.allocator, 4 * size + 4096);
    defer testing.allocator.free(png);
    var width: c_int = 0;
    var height: c_int = 0;
    var channels: c_int = 0;
    const pixels = c.stbi_load_from_memory(png.ptr, @intCast(png.len), &width, &height, &channels, 3) orelse return error.InvalidCapture;
    errdefer c.stbi_image_free(pixels);
    try testing.expectEqual(@as(c_int, @intCast(display.width)), width);
    try testing.expectEqual(@as(c_int, @intCast(display.height)), height);
    return pixels[0 .. size * 3];
}

pub fn check(system: *graphics.RenderSystem, vk: *graphics.VulkanContext, world: *World) !void {
    const gpu = system.getRHI();
    const quality = gpu.options();
    const previous_resolution = vk.dynamic_resolution;
    defer quality.setDynamicResolution(previous_resolution.enabled, previous_resolution.min_scale, previous_resolution.max_scale, previous_resolution.target_fps);
    quality.setDynamicResolution(true, 0.75, 0.75, 60);
    const display = vk.swapchain.getExtent();
    const width: f32 = @floatFromInt(display.width);
    const height: f32 = @floatFromInt(display.height);
    const aspect = width / height;
    // Isolate one water block from the smoke world's streamed spawn chunks.
    const cx = -73;
    const cz = -101;
    try testing.expect(world.getChunk(cx, cz) == null);
    const data = try world.storage.getOrCreate(cx, cz);
    defer _ = world.storage.remove(cx, cz, world.renderer.vertex_allocator);
    data.chunk.setBlock(4, 64, 7, .water);
    try data.render.mesh.buildWithNeighbors(&data.chunk, .empty, &system.atlas);
    data.render.mesh.upload(world.renderer.vertex_allocator);
    try testing.expect(data.render.mesh.fluid_allocation != null);

    // The block straddles the left clip plane, below the camera and off-center.
    var camera = graphics.Camera.init(.{
        .position = .init(cx * world_core.CHUNK_SIZE_X + 5.0 + 2.5 * aspect, 65.25, cz * world_core.CHUNK_SIZE_Z + 10),
        .fov = std.math.pi / 2.0,
    });
    camera.advanceJitter();
    const proj = camera.getJitteredProjectionMatrixReverseZ(aspect, width, height, true);
    const vp = proj.multiply(camera.getViewMatrixOriginCentered());
    const frustum = math.Frustum.fromViewProj(vp);

    // The negative X jitter moves a thin box across the left clip plane.
    // Reapplying the same jitter at the smaller extent incorrectly culls it.
    const sliver = math.AABB.init(.init(aspect * (-1.0 + 0.45 / width), -0.5, -1), .init(aspect * (-1.0 + 0.60 / width), 0.5, -1));
    try testing.expect(projectFluidBounds(vp, frustum, sliver) != null);
    const wrong = camera.getJitteredProjectionMatrixReverseZ(aspect, width * 0.75, height * 0.75, true).multiply(camera.getViewMatrixOriginCentered());
    try testing.expect(projectFluidBounds(wrong, math.Frustum.fromViewProj(wrong), sliver) == null);

    const view = world.renderView();
    const quad = [_][2]f32{ .{ 0, 0 }, .{ 1, 0 }, .{ 0, 1 }, .{ 0, 1 }, .{ 1, 0 }, .{ 1, 1 } };
    var vertices: [6]rhi.Vertex = undefined;
    for (quad, 0..) |p, i| {
        vertices[i] = rhi.Vertex.init(.{ (2 * p[0] - 1) * aspect * 1.1, (2 * p[1] - 1) * 1.1, -1 }, .{ 1, 1, 1 }, .{ 0, 1, 0 }, .{ 0, 0 }, 0, 1, .{ 1, 1, 1 }, 1);
    }
    const resources = gpu.resourceManager();
    const buffer = try resources.createBuffer(@sizeOf(@TypeOf(vertices)), .vertex);
    defer resources.destroyBuffer(buffer);
    try resources.updateBuffer(buffer, 0, std.mem.asBytes(&vertices));
    const water = gpu.waterSystem();
    const render = gpu.renderContext();
    var tmp = testing.tmpDir(.{});
    defer tmp.cleanup();
    const dir = fs.Dir{ .inner = tmp.dir };
    var path_buf: [fs.max_path_bytes]u8 = undefined;
    const path = try std.fmt.allocPrint(testing.allocator, "{s}/water.png", .{try dir.realpath(".", &path_buf)});
    defer testing.allocator.free(path);
    var full: ?[]u8 = null;
    defer if (full) |bytes| c.stbi_image_free(bytes.ptr);
    var reflection = graphics.render_graph.WaterReflectionPass{};
    for ([_]ReflectionScene.Mode{ .full, .scissored, .clear_only }) |mode| {
        try testing.expect(try render.beginFrame());
        errdefer render.abortFrame();
        world.renderer.beginFrame();
        try testing.expectEqual(@round(width * 0.75), @as(f32, @floatFromInt(vk.dynamic_resolution.getRenderExtent().width)));
        var uniforms = std.mem.zeroes(rhi.GlobalUniforms);
        uniforms.view_proj = vp;
        uniforms.cam_pos = camera.position;
        uniforms.sun_dir = .up;
        uniforms.ambient = 1;
        try render.updateGlobalUniforms(uniforms, .{ .view_proj = vp });
        var fixture = ReflectionScene{ .mode = mode, .world = view, .render = render, .vertices = buffer };
        // Populate only the dependencies consumed by the reflection graph pass.
        var scene: graphics.SceneContext = undefined;
        scene.camera = &camera;
        scene.aspect = aspect;
        scene.taa_enabled = true;
        scene.projection = proj;
        scene.view_proj = vp;
        scene.world = .{ .ptr = &fixture, .vtable = &ReflectionScene.vtable };
        scene.water_ctx = water;
        scene.render_ctx = render;
        scene.timing = gpu.timing();
        scene.env_map_handle = if (system.env_map) |env| env.handle else 0;
        scene.lpv_textures = .{};
        system.getRenderGraph().bindSceneTextures(scene);
        render.beginGPass();
        render.endGPass();
        try reflection.pass().execute(scene);
        const uploaded: *const math.Mat4 = @ptrCast(@alignCast(vk.descriptors.global_ubos_mapped[vk.frames.current_frame].?));
        try testing.expectEqual(uploaded.*, fixture.bounds_matrix.?);
        if (mode == .scissored) {
            const region = fixture.region orelse return error.MissingWaterBounds;
            try testing.expect(region.u0 == 0 and region.u1 > 0 and region.u1 < 0.125);
            try testing.expect(region.v0 > 0 and region.v0 < region.v1 and region.v1 < 0.5);
        }
        render.beginMainPass();
        try testing.expect(render.beginWaterDraw(water.getReflectionTextureHandle(), water.getSceneDepthTextureHandle()));
        view.renderFluid(vp, camera.position);
        render.endWaterDraw();
        render.endMainPass();
        try testing.expect(gpu.screenshot().captureFrame(path));
        try render.endFrame();
        const pixels = try capturePixels(path, display);
        if (full) |reference| {
            defer c.stbi_image_free(pixels.ptr);
            if (mode == .scissored) {
                try testing.expectEqualSlices(u8, reference, pixels);
            } else {
                // This scanline cuts through the block's right face. Clearing
                // the reflection must change the water but not the background.
                const row = 3 * @as(usize, display.height * 3 / 5) * display.width;
                const water_end = row + 3 * (display.width / 8);
                const row_end = row + 3 * display.width;
                try testing.expect(!std.mem.eql(u8, reference[row..water_end], pixels[row..water_end]));
                try testing.expectEqualSlices(u8, reference[water_end..row_end], pixels[water_end..row_end]);
            }
        } else full = pixels;
    }
}
