//! Safe, backend-independent scene, graphics commands and resource contract.
#![forbid(unsafe_code)]

pub mod experimental;
mod gpu;
pub mod graph;
mod ui;
pub use gpu::*;
pub use ui::*;

use glam::{Mat4, Vec3};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("invalid graphics input: {0}")]
    Invalid(&'static str),
    #[error("stale or unknown mesh {0:?}")]
    StaleMesh(MeshId),
    #[error("device does not support {0}")]
    Unsupported(&'static str),
    #[error("graphics memory budget exceeded")]
    OutOfMemory,
    /// A lost logical device cannot be made usable by recreating a swapchain.
    #[error("GPU device lost during {0}. Restart the renderer to create a new device")]
    DeviceLost(&'static str),
    #[error("render device error: {0}")]
    Device(String),
}

pub type Result<T> = std::result::Result<T, RenderError>;

/// A logical texture name. Replacements take effect together on the next frame.
/// UI clients may use any key >= 16.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct TextureId(pub u32);

impl TextureId {
    pub const WHITE: Self = Self(0);
    pub const ATLAS: Self = Self(1);
    pub const NORMAL: Self = Self(2);
    pub const ROUGHNESS: Self = Self(3);
    pub const DISPLACEMENT: Self = Self(4);
    pub const ENVIRONMENT: Self = Self(5);
    pub const MAP: Self = Self(6);
    pub const FONT: Self = Self(7);
    pub const COLOR_LUT: Self = Self(8);

    /// All non-white built-ins below 9 are replaceable by the asset system.
    /// Keys 9 through 15 are private fallback images.
    pub const fn replaceable(self) -> bool {
        matches!(self.0, 1..=8 | 16..)
    }

    /// The UI shader requires a public two-dimensional image. Color grading
    /// uses a three-dimensional image even when the user supplied a flat LUT.
    pub const fn ui_sampleable(self) -> bool {
        matches!(self.0, 0..=7 | 16..)
    }
}

/// Borrowed pixels are copied into backend-owned storage before returning.
/// A group of updates is published together or discarded on failure.
#[derive(Clone, Copy, Debug)]
pub enum TextureUpdate<'a> {
    Rgba(TextureId, [u32; 2], &'a [u8]),
    Environment([u32; 2], &'a [[f32; 4]]),
    Remove(TextureId),
}

impl TextureUpdate<'_> {
    pub fn id(&self) -> TextureId {
        match self {
            Self::Rgba(id, ..) | Self::Remove(id) => *id,
            Self::Environment(..) => TextureId::ENVIRONMENT,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if !self.id().replaceable() {
            return Err(RenderError::Invalid("reserved texture id"));
        }
        let ([w, h], stride, len) = match *self {
            Self::Rgba(_, size, pixels) => (size, 4, pixels.len()),
            Self::Environment(size, pixels) => (size, 1, pixels.len()),
            Self::Remove(_) => return Ok(()),
        };
        if w == 0
            || h == 0
            || (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(stride))
                != Some(len)
        {
            return Err(RenderError::Invalid(
                "invalid texture dimensions or pixel count",
            ));
        }
        Ok(())
    }
}

/// Unique for each mesh generation. Replacing a mesh always gets a new id.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct MeshId(pub u64);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    #[default]
    Opaque,
    Water,
    Cloud,
    Entity,
    /// Line list for selection bounds and world diagnostics.
    Outline,
    /// Camera-space triangle list, looking down -Z, drawn over world geometry.
    Hand,
}

#[derive(Debug, Clone, Copy)]
pub struct Draw {
    pub mesh: MeshId,
    /// Model to absolute world space, or model to camera space for the hand.
    pub model: Mat4,
    pub layer: Layer,
    pub tint: Vec3,
}

impl Draw {
    pub fn new(mesh: MeshId, origin: Vec3, layer: Layer) -> Self {
        Self {
            mesh,
            model: Mat4::from_translation(origin),
            layer,
            tint: Vec3::ONE,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub position: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            forward: Vec3::NEG_Z,
            up: Vec3::Y,
            fov_y: 70f32.to_radians(),
            near: 0.03,
            far: 10000.,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Sky {
    /// Time of day in [0,1).
    pub time: f32,
    pub sun_dir: Vec3,
    pub sun_color: Vec3,
    pub sun_intensity: f32,
    pub moon_intensity: f32,
    pub overcast: f32,
    /// Horizontal distance in blocks to the streamed terrain edge; zero disables edge haze.
    pub fog_end: f32,
    pub ambient: f32,
    pub sky_color: Vec3,
    pub horizon_color: Vec3,
    pub fog_color: Vec3,
    pub fog_density: f32,
}

impl Default for Sky {
    fn default() -> Self {
        let horizon_color = Vec3::new(0.7, 0.8, 0.95);
        Self {
            time: 0.5,
            sun_dir: Vec3::new(0.3, 1., 0.2).normalize(),
            sun_color: Vec3::ONE,
            sun_intensity: 1.,
            moon_intensity: 0.,
            overcast: 0.,
            fog_end: 0.,
            ambient: 0.65,
            sky_color: Vec3::new(0.35, 0.56, 0.97),
            horizon_color,
            fog_color: horizon_color,
            fog_density: 0.002,
        }
    }
}

/// How the engine projects shadow receivers, water and screen-space lighting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProjectionMode {
    /// Fit cascades to the camera frustum. Mirror water geometry once and
    /// reconstruct distances from the current camera's reverse-Z depth image.
    /// Rotate surface normals into the view-space hemisphere used for SSAO.
    #[default]
    Standard,
    /// Reproduce the old camera cofactor transform, unmirrored reflection
    /// pass and white scene-depth fallback. Water uses the reflected sky
    /// because this pass does not project geometry onto the water plane.
    /// Preserve the old world-space normal inputs for SSAO.
    /// This is solely for comparisons with archived engine captures.
    Reference,
}

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub projection_mode: ProjectionMode,
    pub sky: bool,
    pub fog: bool,
    pub clouds: bool,
    pub water: bool,
    pub water_level: f32,
    pub reflections: bool,
    pub reflection_scissor: bool,
    pub textures: bool,
    pub wireframe: bool,
    pub shadows: bool,
    /// Optional on-screen depth preview of cascade 0..=3, behind UI widgets.
    pub shadow_map_preview: Option<u8>,
    pub shadow_resolution: u32,
    pub shadow_distance: f32,
    pub shadow_caster_distance: f32,
    /// Practical split interpolation, from uniform (0) to logarithmic (1).
    pub csm_split_lambda: f32,
    /// Fraction of each receiver interval overlapping the previous cascade.
    pub csm_overlap: f32,
    /// Additional light-space depth for casters beyond the receiver sphere.
    pub csm_max_caster_reach: f32,
    pub shadow_strength: f32,
    pub shadow_pcf_samples: u8,
    pub shadow_cascade_blend: bool,
    /// F7 diagnostic. Disabling also suspends consumers of the prepass and
    /// replaces water's scene depth with a neutral, fully initialized texture.
    pub geometry_prepass: bool,
    pub ssao: bool,
    pub ssao_strength: f32,
    pub ssao_radius: f32,
    pub ssao_bias: f32,
    pub ssao_samples: u32,
    pub pbr: bool,
    pub pbr_quality: u8,
    pub exposure: f32,
    pub saturation: f32,
    pub volumetric: bool,
    pub volumetric_density: f32,
    pub volumetric_steps: u32,
    pub volumetric_scattering: f32,
    pub lpv: bool,
    pub lpv_grid_size: u32,
    pub lpv_cell_size: f32,
    pub lpv_intensity: f32,
    pub lpv_iterations: u32,
    pub lpv_update_interval_frames: u32,
    pub msaa_samples: u8,
    /// 1.0 is native resolution. UI is always native.
    pub resolution_scale: f32,
    pub dynamic_resolution_enabled: bool,
    pub dynamic_resolution_min_scale: f32,
    pub dynamic_resolution_max_scale: f32,
    pub target_fps: u32,
    pub taa: bool,
    pub taa_blend_factor: f32,
    pub taa_velocity_rejection: f32,
    pub anisotropic_filtering: u8,
    pub atlas_mipmaps: bool,
    pub fxaa: bool,
    pub bloom: bool,
    pub bloom_intensity: f32,
    pub vignette: f32,
    pub film_grain: f32,
    pub color_grading: f32,
    pub debug_channel: u8,
    pub indirect: bool,
    pub gpu_culling: bool,
    pub shadow_indirect: bool,
}

impl Settings {
    pub fn needs_shadow_maps(&self) -> bool {
        self.shadows
            || self.volumetric
            || (1..=4).contains(&self.debug_channel)
            || self.shadow_map_preview.is_some()
    }
    pub fn taa_active(&self) -> bool {
        self.geometry_prepass && self.taa
    }
    pub fn ssao_active(&self) -> bool {
        self.geometry_prepass && self.ssao
    }
    pub fn water_uses_depth(&self) -> bool {
        self.geometry_prepass && self.projection_mode == ProjectionMode::Standard
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            projection_mode: ProjectionMode::Standard,
            sky: true,
            fog: true,
            clouds: true,
            water: true,
            // Sea voxels include Y=64; the mirror lies on their top faces.
            water_level: 65.,
            reflections: true,
            reflection_scissor: true,
            textures: true,
            wireframe: false,
            shadows: true,
            shadow_map_preview: None,
            shadow_resolution: 1024,
            shadow_distance: 120.,
            shadow_caster_distance: 120.,
            csm_split_lambda: 0.75,
            csm_overlap: 0.1,
            csm_max_caster_reach: 500.,
            shadow_strength: 0.94,
            shadow_pcf_samples: 4,
            shadow_cascade_blend: true,
            geometry_prepass: true,
            ssao: false,
            ssao_strength: 1.,
            ssao_radius: 0.5,
            ssao_bias: 0.025,
            ssao_samples: 16,
            pbr: false,
            pbr_quality: 1,
            exposure: 1.,
            saturation: 1.,
            volumetric: false,
            volumetric_density: 0.05,
            volumetric_steps: 16,
            volumetric_scattering: 0.8,
            lpv: false,
            lpv_grid_size: 32,
            lpv_cell_size: 2.,
            lpv_intensity: 0.5,
            lpv_iterations: 4,
            lpv_update_interval_frames: 6,
            msaa_samples: 1,
            resolution_scale: 1.,
            dynamic_resolution_enabled: false,
            dynamic_resolution_min_scale: 0.5,
            dynamic_resolution_max_scale: 1.,
            target_fps: 60,
            taa: false,
            taa_blend_factor: 0.9,
            taa_velocity_rejection: 0.02,
            anisotropic_filtering: 4,
            atlas_mipmaps: false,
            fxaa: false,
            bloom: false,
            bloom_intensity: 0.05,
            vignette: 0.,
            film_grain: 0.,
            color_grading: 0.,
            debug_channel: 0,
            indirect: false,
            gpu_culling: false,
            shadow_indirect: true,
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Light {
    pub position: Vec3,
    pub color: Vec3,
    pub radius: f32,
    pub intensity: f32,
}

#[derive(Debug, Default, Clone)]
pub struct Frame {
    pub camera: Camera,
    /// World-space water Y intervals around the nearest XZ grid corner.
    /// Order: (-X,-Z), (+X,-Z), (-X,+Z), (+X,+Z); empty intervals are dry.
    pub camera_water: [[f32; 2]; 4],
    pub sky: Sky,
    /// Simulation seconds modulo 512, independent of sky time and camera history.
    pub water_seconds: f32,
    pub settings: Settings,
    pub draws: Vec<Draw>,
    pub lights: Vec<Light>,
    /// Voxel-backed LPV inputs change on edits, even when the light count
    /// stays constant. Other light producers need no voxel visibility mask.
    pub voxel_light_revision: Option<u64>,
    /// Optional LPV occupancy in x + size * (y + size*z) order.
    pub lpv_occlusion: Vec<u32>,
    pub ui: Ui,
    pub capture: bool,
    /// With capture enabled, return a receipt instead of waiting on this submission.
    pub defer_capture: bool,
    /// Explicit discontinuity, e.g. teleport or changing worlds.
    pub reset_history: bool,
}

#[derive(Debug)]
pub struct Capture {
    pub width: u32,
    pub height: u32,
    /// sRGB RGBA8 pixels in top-left row order.
    pub rgba: Vec<u8>,
}

/// Disjoint CPU wall-clock intervals inside backend submission. Extraction,
/// culling and optional synchronous capture are timed by the caller.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuTimings {
    /// Acquisition and preparation time excluding the separately measured fence.
    pub begin_frame_ms: f64,
    pub fence_wait_ms: f64,
    pub record_ms: f64,
    pub submit_ms: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub cpu: CpuTimings,
    /// Unique terrain origins in enabled layers before camera culling.
    pub chunks_total: u32,
    /// Unique visible terrain origins, shared by solid, cutout and fluid layers.
    pub chunks_visible: u32,
    /// Main camera terrain including water. Count each part just once even
    /// with a depth prepass, shadows or a reflected view.
    pub terrain_vertices: u64,
    pub lpv_updated: bool,
    pub draw_calls: u32,
    /// Submitted vertices across passes. Indirect draws count candidates.
    pub vertices: u64,
    pub meshes_visible: u32,
    pub meshes_culled: u32,
    pub buffer_count: u32,
    pub texture_count: u32,
    /// Distinct shader binaries linked into cached pipelines.
    pub shader_count: u32,
    pub buffer_bytes: u64,
    pub texture_bytes: u64,
    pub uploaded_bytes: u64,
    pub resolution_scale: f32,
    /// Completed submission timings. Absent until a measured frame retires.
    pub gpu: Option<Timings>,
}

#[derive(Clone, Debug, Default)]
pub struct Timings {
    pub frame: u64,
    pub total_ms: f64,
    /// Interval from the preceding submission's last GPU timestamp to
    /// this one's first. Zero for overlap, absent without a valid pair.
    /// Kept separate from the work measured in `total_ms`.
    pub gap_ms: Option<f64>,
    pub passes: Vec<(Pass, f64)>,
}

#[derive(Debug, Default)]
pub struct FrameOutput {
    pub rendered: bool,
    pub frame: u64,
    pub capture: Option<Capture>,
    /// Filled on the rendering thread as the slot retires. Use `try_recv`
    /// after subsequent renders or `wait_idle`, never block the owning thread.
    pub deferred_capture: Option<std::sync::mpsc::Receiver<Capture>>,
    pub stats: Stats,
}

#[derive(Debug, Clone, Default)]
pub struct Capabilities {
    pub device: String,
    pub driver: String,
    pub max_texture_size: u32,
    pub msaa_samples: u8,
    pub wireframe: bool,
    pub indirect: bool,
    pub compute: bool,
    pub timestamps: bool,
    pub device_fault: bool,
    pub vram_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pass {
    Culling,
    Lpv,
    Shadow(u8),
    Geometry,
    Ssao,
    Reflection,
    WaterExit,
    CloudLayer,
    Sky,
    Cloud,
    Opaque,
    Water,
    CloudBehindWater,
    Entity,
    Outline,
    Hand,
    Taa,
    Bloom,
    Compose,
    Fxaa,
    Ui,
    Readback,
}

pub trait Backend {
    fn capabilities(&self) -> &Capabilities;
    fn extent(&self) -> [u32; 2];
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;
    fn set_vsync(&mut self, enabled: bool) -> Result<()>;
    /// Leave every existing binding intact if any element fails to stage.
    fn update_textures(&mut self, changes: &[TextureUpdate<'_>]) -> Result<()>;
    fn collect_pending_timings(&mut self) -> Result<Vec<Timings>> {
        Ok(Vec::new())
    }
    fn remove_texture(&mut self, id: TextureId);
    fn upload_mesh(&mut self, id: MeshId, vertices: &[Vertex]) -> Result<()>;
    fn remove_mesh(&mut self, id: MeshId);
    fn submit(&mut self, commands: &Commands<'_>) -> Result<FrameOutput>;
    fn wait_idle(&mut self) -> Result<()>;
}
