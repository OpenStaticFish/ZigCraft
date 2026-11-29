//! Composed-pixel regression using the real G-pass, TAA, and post-process pipelines.
const std = @import("std");
const testing = std.testing;
const c = @import("c").c;
const fs = @import("fs");
const rhi = @import("engine-rhi");
const VulkanContext = @import("engine-graphics").VulkanContext;

const Frame = enum { native, reduced_reset, reduced_motion, reduced_flat, zero_threshold };

fn clearRect(cmd: c.VkCommandBuffer, attachment: u32, x: u32, y: u32, width: u32, height: u32, value: f32) void {
    const clear = c.VkClearAttachment{
        .aspectMask = c.VK_IMAGE_ASPECT_COLOR_BIT,
        .colorAttachment = attachment,
        .clearValue = .{ .color = .{ .float32 = .{ value, value, value, 1 } } },
    };
    const rect = c.VkClearRect{
        .rect = .{ .offset = .{ .x = @intCast(x), .y = @intCast(y) }, .extent = .{ .width = width, .height = height } },
        .layerCount = 1,
    };
    c.vkCmdClearAttachments(cmd, 1, &clear, 1, &rect);
}

fn drawPattern(cmd: c.VkCommandBuffer, extent: c.VkExtent2D, frame: Frame) void {
    const w = extent.width;
    const h = extent.height;
    clearRect(cmd, 0, 0, 0, w, h, 2);
    clearRect(cmd, 0, 0, 0, w / 2, h / 2, 0);
    // One source texel per stripe. At 75% scale the last display pixel
    // needs edge clamping, and the penultimate one needs bilinear filtering.
    const edge: f32 = if (frame == .native or frame == .reduced_motion or frame == .zero_threshold) 2 else 0;
    const neighbor: f32 = if (frame == .reduced_flat) 0 else 2 - edge;
    clearRect(cmd, 0, w - 2, 0, 1, h, neighbor);
    clearRect(cmd, 0, w - 1, 0, 1, h, edge);
    clearRect(cmd, 0, 0, h - 2, w, 1, neighbor);
    clearRect(cmd, 0, 0, h - 1, w, 1, edge);
    // A one-texel history stripe six active texels left of the right edge.
    // At 75% scale, incorrectly using native width moves eight texels.
    if (frame == .reduced_reset) {
        clearRect(cmd, 0, w - 12, h / 2, 12, h / 4, 0);
        clearRect(cmd, 0, w - 7, h / 2, 1, h / 4, 2);
    } else if (frame == .reduced_motion) {
        clearRect(cmd, 0, w - 2, h / 2, 1, h / 4, 2);
        clearRect(cmd, 0, w - 1, h / 2, 1, h / 4, 0);
    }
}

fn expectPixels(path: []const u8, display: c.VkExtent2D, frame: Frame, stationary_reference: *?u8) !void {
    const png = try fs.cwd().readFileAlloc(path, testing.allocator, 4 * @as(usize, display.width) * display.height + 4096);
    defer testing.allocator.free(png);
    var width: c_int = 0;
    var height: c_int = 0;
    var channels: c_int = 0;
    const pixels = c.stbi_load_from_memory(png.ptr, @intCast(png.len), &width, &height, &channels, 1) orelse return error.InvalidCapture;
    defer c.stbi_image_free(pixels);
    try testing.expectEqual(display.width, @as(u32, @intCast(width)));
    try testing.expectEqual(display.height, @as(u32, @intCast(height)));

    const w: usize = display.width;
    const h: usize = display.height;
    const row = (h / 4) * w;
    const col = w / 4;
    // References from large flat regions account for the display transform
    // and byte encoding while requiring strong contrast from the known input.
    const dark = pixels[row + col];
    const bright = pixels[row + 3 * w / 4];
    try testing.expect(dark < 8 and bright > 180);
    const right = pixels[row + w - 1];
    const bottom = pixels[(h - 1) * w + col];
    const corner = pixels[h * w - 1];
    switch (frame) {
        .native => {
            try testing.expectEqual(bright, right);
            try testing.expectEqual(bright, bottom);
            try testing.expectEqual(dark, pixels[row + w - 2]);
            try testing.expectEqual(dark, pixels[(h - 2) * w + col]);
        },
        .reduced_reset => {
            // The full-size history was bright here. Current neighbors still
            // include white, so a stale history blend would remain observable.
            try testing.expectEqual(dark, right);
            try testing.expectEqual(dark, bottom);
            try testing.expectEqual(dark, corner);
            const near_right = pixels[row + w - 2];
            const near_bottom = pixels[(h - 2) * w + col];
            try testing.expect(near_right > dark + 8 and near_right < bright - 2);
            try testing.expect(near_bottom > dark + 8 and near_bottom < bright - 2);
        },
        .reduced_motion => {
            // The right edge blends the previous black with current white.
            // The bottom row has nonzero velocity and must reject that history.
            try testing.expect(right > dark + 8 and right < bright - 8);
            stationary_reference.* = right;
            try testing.expectEqual(bright, bottom);
            try testing.expectEqual(bright, corner);
            const displaced = pixels[(h * 5 / 8) * w + w - 1];
            try testing.expect(displaced > dark + 8 and displaced < bright - 2);
        },
        .reduced_flat => {
            // The previous bottom edge was bright; every active neighbor is
            // now black. Out-of-rectangle neighborhood taps must not widen
            // the clamp or leak stale white into either outer edge.
            try testing.expectEqual(dark, right);
            try testing.expectEqual(dark, bottom);
            try testing.expectEqual(dark, corner);
        },
        .zero_threshold => {
            // The same black-to-white transition as reduced_motion: exactly
            // zero velocity keeps the full blend, one moving texel rejects it.
            try testing.expectEqual(stationary_reference.*.?, right);
            try testing.expectEqual(bright, bottom);
        },
    }
}

pub fn check(gpu: *rhi.RHI, vk: *VulkanContext) !void {
    var capture_dir = testing.tmpDir(.{});
    defer capture_dir.cleanup();
    const dir = fs.Dir{ .inner = capture_dir.dir };
    var path_buf: [fs.max_path_bytes]u8 = undefined;
    const path = try std.fmt.allocPrint(testing.allocator, "{s}/taa.png", .{try dir.realpath(".", &path_buf)});
    defer testing.allocator.free(path);
    const options = gpu.options();
    const original_fxaa = vk.fxaa.enabled;
    const original_blend = vk.taa.blend_factor;
    const original_rejection = vk.taa.velocity_rejection;
    defer options.setFXAA(original_fxaa);
    defer options.setTAABlendFactor(original_blend);
    defer options.setTAAVelocityRejection(original_rejection);
    options.setFXAA(false);
    options.setTAABlendFactor(0.9);
    options.setTAAVelocityRejection(0.02);
    options.setDynamicResolution(false, 1, 1, 60);
    const render = gpu.renderContext();
    const display = vk.swapchain.getExtent();

    var stationary_reference: ?u8 = null;
    for ([_]Frame{ .native, .reduced_reset, .reduced_motion, .reduced_flat, .zero_threshold }) |frame| {
        try testing.expect(try render.beginFrame());
        errdefer render.abortFrame();
        const extent = vk.dynamic_resolution.getRenderExtent();
        const scale: f32 = if (frame == .native) 1 else 0.75;
        try testing.expectEqual(@round(@as(f32, @floatFromInt(display.width)) * scale), @as(f32, @floatFromInt(extent.width)));
        try testing.expectEqual(@round(@as(f32, @floatFromInt(display.height)) * scale), @as(f32, @floatFromInt(extent.height)));
        try render.updateGlobalUniforms(std.mem.zeroes(rhi.GlobalUniforms), .{});
        const cmd = vk.frames.getCurrentCommandBuffer();
        render.beginGPass();
        if (frame == .reduced_motion) {
            clearRect(cmd, 1, 0, extent.height - 1, extent.width, 1, 0.5);
            const velocity = 6.0 / @as(f32, @floatFromInt(extent.width));
            clearRect(cmd, 1, extent.width - 1, extent.height / 2, 1, extent.height / 4, velocity);
        } else if (frame == .zero_threshold) {
            options.setTAAVelocityRejection(0);
            clearRect(cmd, 1, 0, extent.height - 1, extent.width, 1, 1.0 / @as(f32, @floatFromInt(extent.width)));
        }
        render.endGPass();
        if (frame == .native) options.setDynamicResolution(true, 0.75, 0.75, 60);
        render.beginMainPass();
        drawPattern(cmd, extent, frame);
        render.endMainPass();
        render.computeTAA();
        try testing.expect(vk.taa.ran_this_frame);
        try testing.expect(gpu.screenshot().captureFrame(path));
        try render.endFrame();
        try expectPixels(path, display, frame, &stationary_reference);
    }
}
