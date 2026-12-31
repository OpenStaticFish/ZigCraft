//! Shader-facing layouts. Column-major matrices, RGBA and octahedral normals
//! match the existing GLSL. All offsets below are checked at compile time.
use super::{Frame, Pass};
use bytemuck::{Pod, Zeroable};
use std::mem::{offset_of, size_of};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub color: u32,
    pub normal: u32,
    pub uv: [u16; 2],
    pub packed_meta: u32,
    pub blocklight: u32,
}

pub type Matrix = [[f32; 4]; 4];
#[repr(C, align(16))]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct Globals {
    pub view_proj: Matrix,
    pub view_proj_prev: Matrix,
    /// Eye XYZ. Vulkan sets W to the water ray sample count (negative for
    /// nonstandard positions), even when the water surface is fully clipped.
    pub cam_pos: [f32; 4],
    pub sun_dir: [f32; 4],
    pub sun_color: [f32; 4],
    /// Linear fog RGB and horizontal terrain fade end in blocks.
    pub fog_color: [f32; 4],
    /// Near/far, standard projection, eye height above the current mirror.
    /// Zero disables sampling; the reflected terrain draw negates the height
    /// to clip geometry below the camera-relative plane.
    pub water_projection: [f32; 4],
    pub params: [f32; 4],
    pub lighting: [f32; 4],
    /// Atlas tap limit, water animation seconds, post effects, volume pass.
    pub render_flags: [f32; 4],
    pub shadow_params: [f32; 4],
    pub pbr_params: [f32; 4],
    pub volumetric_params: [f32; 4],
    pub viewport_size: [f32; 4],
    pub lpv_params: [f32; 4],
    pub lpv_origin: [f32; 4],
    /// Linear zenith RGB and clear-sky transmission for directional haze.
    pub sky_color: [f32; 4],
    /// XYZ: world-space correction per clip W. W: moon intensity, negative if sky is off.
    pub sky_ray_offset: [f32; 4],
    /// Horizon RGB, W is the exit depth sample count (zero if unavailable,
    /// negative on devices without standard sample locations).
    pub horizon_color: [f32; 4],
    /// Camera-relative bounds of the four near-plane water columns.
    pub water_bottom: [f32; 4],
    pub water_top: [f32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct Shadows {
    pub matrices: [Matrix; 4],
    pub splits: [f32; 4],
    pub overlap: [f32; 4],
    pub texel_size: [f32; 4],
    pub depth_span: [f32; 4],
    /// Backend rasterization allowance in texels, inverse resolution, reserved, reserved.
    pub params: [f32; 4],
    pub fade: [f32; 4],
}

/// Shared camera basis and sky shader push constants.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub struct SkyPush {
    pub forward: [f32; 4],
    pub right: [f32; 4],
    pub up: [f32; 4],
    pub sun_dir: [f32; 4],
    /// Linear zenith RGB and clear-sky transmission.
    pub sky_color: [f32; 4],
    pub horizon_color: [f32; 4],
    /// Aspect, tan(vertical FOV / 2), sun intensity and moon intensity.
    pub params: [f32; 4],
    pub time_and_position: [f32; 4],
}

const _: () = {
    assert!(size_of::<Vertex>() == 32);
    assert!(offset_of!(Vertex, pos) == 0);
    assert!(offset_of!(Vertex, color) == 12);
    assert!(offset_of!(Vertex, normal) == 16);
    assert!(offset_of!(Vertex, uv) == 20);
    assert!(offset_of!(Vertex, packed_meta) == 24);
    assert!(offset_of!(Vertex, blocklight) == 28);
    assert!(size_of::<Globals>() == 432);
    assert!(offset_of!(Globals, water_bottom) == 400);
    assert!(offset_of!(Globals, water_top) == 416);
    assert!(offset_of!(Globals, horizon_color) == 384);
    assert!(offset_of!(Globals, sky_ray_offset) == 368);
    assert!(offset_of!(Globals, sky_color) == 352);
    assert!(offset_of!(Globals, water_projection) == 192);
    assert!(offset_of!(Globals, params) == 208);
    assert!(offset_of!(Globals, viewport_size) == 304);
    assert!(size_of::<Shadows>() == 352);
    assert!(offset_of!(Shadows, matrices) == 0);
    assert!(offset_of!(Shadows, splits) == 256);
    assert!(offset_of!(Shadows, overlap) == 272);
    assert!(offset_of!(Shadows, texel_size) == 288);
    assert!(offset_of!(Shadows, depth_span) == 304);
    assert!(offset_of!(Shadows, params) == 320);
    assert!(offset_of!(Shadows, fade) == 336);
    assert!(size_of::<SkyPush>() == 128);
    assert!(offset_of!(SkyPush, sun_dir) == 48);
    assert!(offset_of!(SkyPush, params) == 96);
    assert!(offset_of!(SkyPush, time_and_position) == 112);
};

/// Immutable frame-local command stream. The caller owns and reuses the
/// visibility lists after submit returns. Backends copy only GPU-facing data.
#[derive(Clone)]
pub struct Commands<'a> {
    pub frame: &'a Frame,
    pub passes: &'a [Pass],
    pub scene: Globals,
    pub shadows: Shadows,
    pub sky: SkyPush,
    pub reflection: Matrix,
    pub projection: Matrix,
    pub render_extent: [u32; 2],
    pub visible: &'a [usize],
    /// Opaque camera-relative candidate AABBs for optional indirect GPU culling.
    pub candidates: &'a [(usize, [[f32; 4]; 2])],
    pub casters: [&'a [usize]; 4],
    pub reflected: &'a [usize],
    pub reflection_bounds: UvRect,
    pub reset_history: bool,
}

/// Bounds in the reflected texture's UV space, including both extremes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl UvRect {
    pub const FULL: Self = Self {
        min: [0.; 2],
        max: [1.; 2],
    };
    pub fn union(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }
    /// The water shader displaces reflection coordinates by up to 0.004.
    /// Add one texel for linear filtering and round away from the sample area.
    pub fn scissor(self, size: [u32; 2]) -> [u32; 4] {
        let mut rect = [0; 4];
        for (i, n) in size.into_iter().enumerate() {
            let near = ((self.min[i] - 0.004) * n as f32).floor() - 1.;
            let far = ((self.max[i] + 0.004) * n as f32).ceil() + 1.;
            rect[i] = (near as u32).min(n.saturating_sub(1));
            rect[2 + i] = (far as u32).min(n).saturating_sub(rect[i]).max(1);
        }
        rect
    }
}
