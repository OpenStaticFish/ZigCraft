const Mat4 = @import("engine-math").Mat4;
const Vec3 = @import("engine-math").Vec3;
const ShadowConfig = @import("rhi_types.zig").ShadowConfig;
const UVRect = @import("rhi_types.zig").UVRect;

pub const GpuLight = extern struct {
    pos_radius: [4]f32,
    color: [4]f32,
};

pub const IShadowScene = struct {
    ptr: *anyopaque,
    vtable: *const VTable,

    pub const VTable = struct {
        renderShadowPass: *const fn (ptr: *anyopaque, light_space_matrix: Mat4, camera_pos: Vec3, caster_min: Vec3, caster_max: Vec3, shadow_config: ShadowConfig) void,
    };

    pub fn renderShadowPass(self: IShadowScene, light_space_matrix: Mat4, camera_pos: Vec3, caster_min: Vec3, caster_max: Vec3, shadow_config: ShadowConfig) void {
        self.vtable.renderShadowPass(self.ptr, light_space_matrix, camera_pos, caster_min, caster_max, shadow_config);
    }
};

pub const IWorldRenderView = struct {
    ptr: *anyopaque,
    vtable: *const VTable,

    pub const VTable = struct {
        render: *const fn (ptr: *anyopaque, view_proj: Mat4, camera_pos: Vec3) void,
        renderOpaque: *const fn (ptr: *anyopaque, view_proj: Mat4, camera_pos: Vec3) void,
        renderFluid: *const fn (ptr: *anyopaque, view_proj: Mat4, camera_pos: Vec3) void,
        fluidReflectionBounds: *const fn (ptr: *anyopaque, view_proj: Mat4, camera_pos: Vec3) ?UVRect,
    };

    pub fn render(self: IWorldRenderView, view_proj: Mat4, camera_pos: Vec3) void {
        self.vtable.render(self.ptr, view_proj, camera_pos);
    }

    pub fn renderOpaque(self: IWorldRenderView, view_proj: Mat4, camera_pos: Vec3) void {
        self.vtable.renderOpaque(self.ptr, view_proj, camera_pos);
    }

    pub fn renderFluid(self: IWorldRenderView, view_proj: Mat4, camera_pos: Vec3) void {
        self.vtable.renderFluid(self.ptr, view_proj, camera_pos);
    }

    /// Undistorted reflection UV bounds of all drawable water, or null if none is visible.
    pub fn fluidReflectionBounds(self: IWorldRenderView, view_proj: Mat4, camera_pos: Vec3) ?UVRect {
        return self.vtable.fluidReflectionBounds(self.ptr, view_proj, camera_pos);
    }
};

pub const ILPVWorld = struct {
    ptr: *anyopaque,
    vtable: *const VTable,

    pub const VTable = struct {
        collectLights: *const fn (ptr: *anyopaque, origin: Vec3, grid_size: u32, cell_size: f32, out: []GpuLight) usize,
        buildOcclusionGrid: *const fn (ptr: *anyopaque, origin: Vec3, grid_size: u32, cell_size: f32, out: []u32) void,
    };

    pub fn collectLights(self: ILPVWorld, origin: Vec3, grid_size: u32, cell_size: f32, out: []GpuLight) usize {
        return self.vtable.collectLights(self.ptr, origin, grid_size, cell_size, out);
    }

    pub fn buildOcclusionGrid(self: ILPVWorld, origin: Vec3, grid_size: u32, cell_size: f32, out: []u32) void {
        self.vtable.buildOcclusionGrid(self.ptr, origin, grid_size, cell_size, out);
    }
};
