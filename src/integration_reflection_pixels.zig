//! Compare a reflection scissored to the projected water surface against a full draw.
const std = @import("std");
const testing = std.testing;
const fs = @import("fs");
const rhi = @import("engine-rhi");
const math = @import("engine-math");
const graphics = @import("engine-graphics");
const projectFluidBounds = @import("world-runtime").world_renderer.projectFluidBounds;

pub fn check(gpu: *rhi.RHI, vk: *graphics.VulkanContext) !void {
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
    for ([_]?rhi.UVRect{ .full, region, null }) |bounds| {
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
        water.beginReflectionRegion(bounds orelse .full);
        render.setModelMatrix(.identity, .one);
        if (bounds != null) render.draw(buffer, 6, .triangles);
        water.endReflectionPass();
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
            try testing.expectEqual(bounds != null, std.mem.eql(u8, reference, png));
        } else full = png;
    }
}
