//! Compare a reflection scissored to the projected water surface against a full draw.
const std = @import("std");
const testing = std.testing;
const fs = @import("fs");
const rhi = @import("engine-rhi");
const math = @import("engine-math");
const graphics = @import("engine-graphics");
const projectFluidBounds = @import("world-runtime").world_renderer.projectFluidBounds;

const ReflectionScene = struct {
    const Mode = enum { full, scissored, clear_only };
    mode: Mode,
    box: math.AABB,
    render: rhi.RenderContext,
    vertices: rhi.BufferHandle,
    bounds_matrix: ?math.Mat4 = null,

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

    fn bounds(ptr: *anyopaque, vp: math.Mat4, _: math.Vec3) ?rhi.UVRect {
        const self: *ReflectionScene = @ptrCast(@alignCast(ptr));
        self.bounds_matrix = vp;
        return switch (self.mode) {
            .full => .full,
            .clear_only => null,
            .scissored => projectFluidBounds(vp, math.Frustum.fromViewProj(vp), self.box),
        };
    }
};

pub fn check(system: *graphics.RenderSystem, vk: *graphics.VulkanContext) !void {
    const gpu = system.getRHI();
    const display = vk.swapchain.getExtent();
    const width: f32 = @floatFromInt(display.width);
    const height: f32 = @floatFromInt(display.height);
    var camera = graphics.Camera.init(.{ .fov = std.math.pi / 2.0 });
    camera.advanceJitter();
    const aspect = width / height;
    const vp = camera.getJitteredProjectionMatrixReverseZ(aspect, width, height, true);
    const frustum = math.Frustum.fromViewProj(vp);

    // The negative X jitter moves a thin box across the left clip plane.
    // Reapplying the same jitter at the smaller extent incorrectly culls it.
    const sliver = math.AABB.init(.init(aspect * (-1.0 + 0.45 / width), -0.5, -1), .init(aspect * (-1.0 + 0.60 / width), 0.5, -1));
    try testing.expect(projectFluidBounds(vp, frustum, sliver) != null);
    const wrong = camera.getJitteredProjectionMatrixReverseZ(aspect, width * 0.75, height * 0.75, true);
    try testing.expect(projectFluidBounds(wrong, math.Frustum.fromViewProj(wrong), sliver) == null);

    // A larger water rectangle crosses the same edge and covers pixel centers.
    const box = math.AABB.init(.init(-aspect - 0.1, -0.5, -1), .init(-aspect + 0.15, 0.5, -1));
    const region = projectFluidBounds(vp, frustum, box).?;
    try testing.expect(region.u0 == 0 and region.u1 < 0.25);
    const quad = [_][2]f32{ .{ 0, 0 }, .{ 1, 0 }, .{ 0, 1 }, .{ 0, 1 }, .{ 1, 0 }, .{ 1, 1 } };
    var vertices: [12]rhi.Vertex = undefined;
    for (quad, 0..) |p, i| {
        vertices[i] = rhi.Vertex.init(.{ (2 * p[0] - 1) * aspect * 1.1, (2 * p[1] - 1) * 1.1, -1 }, .{ 1, 1, 1 }, .{ 0, 1, 0 }, .{ 0, 0 }, 0, 1, .{ 1, 1, 1 }, 1);
        vertices[i + 6] = rhi.Vertex.init(.{ box.min.x + p[0] * (box.max.x - box.min.x), box.min.y + p[1], -1 }, .{ 1, 1, 1 }, .{ 0, 1, 0 }, .{ 0, 0 }, 0, 1, .{ 0, 0, 0 }, 1);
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
    defer if (full) |bytes| testing.allocator.free(bytes);
    var reflection = graphics.render_graph.WaterReflectionPass.init(system.getRenderGraph().materials());
    for ([_]ReflectionScene.Mode{ .full, .scissored, .clear_only }) |mode| {
        try testing.expect(try render.beginFrame());
        errdefer render.abortFrame();
        try testing.expectEqual(@round(width * 0.75), @as(f32, @floatFromInt(vk.dynamic_resolution.getRenderExtent().width)));
        var uniforms = std.mem.zeroes(rhi.GlobalUniforms);
        uniforms.view_proj = vp;
        uniforms.sun_dir = .up;
        uniforms.ambient = 1;
        try render.updateGlobalUniforms(uniforms, .{ .view_proj = vp });
        render.beginGPass();
        render.endGPass();
        var fixture = ReflectionScene{ .mode = mode, .box = box, .render = render, .vertices = buffer };
        // Populate only the dependencies consumed by the reflection graph pass.
        var scene: graphics.SceneContext = undefined;
        scene.camera = &camera;
        scene.aspect = aspect;
        scene.taa_enabled = true;
        scene.projection = vp;
        scene.view_proj = vp;
        scene.world = .{ .ptr = &fixture, .vtable = &ReflectionScene.vtable };
        scene.water_ctx = water;
        scene.render_ctx = render;
        scene.timing = gpu.timing();
        scene.env_map_handle = if (system.env_map) |env| env.handle else 0;
        scene.lpv_textures = .{};
        try reflection.pass().execute(scene);
        const uploaded: *const math.Mat4 = @ptrCast(@alignCast(vk.descriptors.global_ubos_mapped[vk.frames.current_frame].?));
        try testing.expectEqual(uploaded.*, fixture.bounds_matrix.?);
        render.setModelMatrix(.identity, .one);
        render.beginMainPass();
        try testing.expect(render.beginWaterDraw(water.getReflectionTextureHandle(), water.getSceneDepthTextureHandle()));
        render.drawOffset(buffer, 6, .triangles, 6 * @sizeOf(rhi.Vertex));
        render.endWaterDraw();
        render.endMainPass();
        try testing.expect(gpu.screenshot().captureFrame(path));
        try render.endFrame();
        const png = try fs.cwd().readFileAlloc(path, testing.allocator, 4 * @as(usize, display.width) * display.height + 4096);
        if (full) |reference| {
            defer testing.allocator.free(png);
            // The clear-only control must differ, so this cannot pass on blank water.
            try testing.expectEqual(mode == .scissored, std.mem.eql(u8, reference, png));
        } else full = png;
    }
}
