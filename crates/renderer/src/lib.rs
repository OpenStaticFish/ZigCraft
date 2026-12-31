//! Backend-independent renderer. Prepares tightly packed frame data, performs
//! visibility tests, and owns mesh generations and submitted camera history.
#![forbid(unsafe_code)]
pub mod camera;
pub mod recording;
mod resolution;
use camera::{Bounds, Frustum, View};
use glam::{Mat4, Vec3};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};
pub use zc_render_api::*;

static NEXT_MESH: AtomicU64 = AtomicU64::new(1);

pub struct Renderer<B> {
    backend: B,
    meshes: HashMap<MeshId, MeshInfo>,
    lists: DrawLists,
    history: Option<History>,
    resolution: resolution::Resolution,
}

struct MeshInfo {
    bounds: Bounds,
    vertices: u32,
}

/// Host lists outlive a submission so moving through dense areas does not
/// repeatedly allocate the same visibility and cascade buffers.
#[derive(Default)]
struct DrawLists {
    chunk_visibility: HashMap<[u32; 3], bool>,
    water_order: Vec<(usize, f32)>,
    visible: Vec<usize>,
    reflected: Vec<usize>,
    candidates: Vec<(usize, [[f32; 4]; 2])>,
    casters: [Vec<usize>; 4],
    passes: Vec<Pass>,
}

impl DrawLists {
    fn clear(&mut self) {
        self.chunk_visibility.clear();
        self.water_order.clear();
        self.visible.clear();
        self.reflected.clear();
        self.candidates.clear();
        self.casters.iter_mut().for_each(Vec::clear);
        self.passes.clear();
    }
}

#[derive(Clone, Copy)]
struct History {
    view_proj: Mat4,
    origin: Vec3,
    forward: Vec3,
    fov_y: f32,
    size: [u32; 2],
    samples: u8,
    mode: ProjectionMode,
    jitter: usize,
}

impl<B: Backend> Renderer<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            meshes: HashMap::new(),
            lists: DrawLists::default(),
            history: None,
            resolution: resolution::Resolution::default(),
        }
    }
    pub fn backend(&self) -> &B {
        &self.backend
    }
    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }
    pub fn capabilities(&self) -> &Capabilities {
        self.backend.capabilities()
    }
    pub fn extent(&self) -> [u32; 2] {
        self.backend.extent()
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.history = None;
        self.backend.resize(width, height)
    }
    pub fn set_vsync(&mut self, enabled: bool) -> Result<()> {
        self.backend.set_vsync(enabled)
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        self.backend.wait_idle()
    }
    pub fn update_textures(&mut self, changes: &[TextureUpdate<'_>]) -> Result<()> {
        for (index, change) in changes.iter().enumerate() {
            change.validate()?;
            if changes[..index]
                .iter()
                .any(|other| other.id() == change.id())
            {
                return Err(RenderError::Invalid("duplicate texture update"));
            }
        }
        self.backend.update_textures(changes)
    }
    pub fn set_texture(&mut self, id: TextureId, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
        self.update_textures(&[TextureUpdate::Rgba(id, [w, h], rgba)])
    }
    pub fn collect_pending_timings(&mut self) -> Result<Vec<Timings>> {
        self.backend.collect_pending_timings()
    }
    pub fn set_environment(&mut self, w: u32, h: u32, rgba: &[[f32; 4]]) -> Result<()> {
        self.update_textures(&[TextureUpdate::Environment([w, h], rgba)])
    }
    pub fn remove_texture(&mut self, id: TextureId) {
        if id.replaceable() {
            self.backend.remove_texture(id);
        }
    }
    pub fn upload_mesh(&mut self, vertices: &[Vertex]) -> Result<MeshId> {
        if vertices.is_empty() || vertices.len() > u32::MAX as usize {
            return Err(RenderError::Invalid("invalid vertex count"));
        }
        let bounds = Bounds::from_vertices(vertices)?;
        let id = MeshId(NEXT_MESH.fetch_add(1, Ordering::Relaxed));
        self.backend.upload_mesh(id, vertices)?;
        self.meshes.insert(
            id,
            MeshInfo {
                bounds,
                vertices: vertices.len() as u32,
            },
        );
        Ok(id)
    }
    pub fn remove_mesh(&mut self, id: MeshId) {
        if self.meshes.remove(&id).is_some() {
            self.backend.remove_mesh(id);
        }
    }
    pub fn clear_meshes(&mut self) {
        for (id, _) in self.meshes.drain() {
            self.backend.remove_mesh(id);
        }
        self.history = None;
    }

    /// Indices into the submitted frame's draws that passed CPU main-camera
    /// culling. Read only after a successful, rendered frame and before the
    /// next render call. Shadow-only and reflection-only draws are excluded.
    pub fn camera_draw_indices(&self) -> &[usize] {
        &self.lists.visible
    }

    pub fn render(&mut self, frame: &Frame) -> Result<FrameOutput> {
        let [w, h] = self.backend.extent();
        if w == 0 || h == 0 {
            return Ok(FrameOutput::default());
        }
        let s = frame.settings;
        if !(0.1..=2.).contains(&s.resolution_scale)
            || !s.shadow_distance.is_finite()
            || !s.shadow_caster_distance.is_finite()
            || s.shadow_resolution == 0
        {
            return Err(RenderError::Invalid(
                "invalid resolution scale or shadow configuration",
            ));
        }
        let scale = self.resolution.scale(&s)?;
        let size = [w, h].map(|v| ((v as f32 * scale).round() as u32).max(1));
        let mut c = frame.camera;
        // The original camera normalized when changing yaw/pitch, before
        // normalizing the direction again in the look-at matrix.
        if s.projection_mode == ProjectionMode::Reference {
            c.forward = c.forward.normalize_or_zero();
        }
        let mut view = View::new(c, w as f32 / h as f32, s.water_level)?;
        let prev = self.history.filter(|p| {
            !frame.reset_history
                && s.taa_active()
                && p.size == size
                && p.samples == s.msaa_samples
                && p.mode == s.projection_mode
                && p.forward.dot(view.forward) > 0.
                && p.fov_y == c.fov_y
                && c.position.distance_squared(p.origin) < 64. * 64.
        });
        let jitter = prev.map_or(0, |p| (p.jitter + 1) % 4);
        if s.taa_active() {
            // A Halton offset describes a fraction of one scene texel.
            // Historical captures expressed it in display pixels.
            let extent = if s.projection_mode == ProjectionMode::Reference {
                [w, h]
            } else {
                size
            };
            view.jitter(jitter, extent);
        }
        let sun = frame.sky.sun_dir.try_normalize().unwrap_or(Vec3::Y);
        let shadows = camera::cascades(&view, c, &s, sun);
        let caster_volume = camera::caster_bounds(&view, &shadows, sun, s.shadow_caster_distance);
        let reference_columns = (s.projection_mode == ProjectionMode::Reference).then(|| {
            camera::reference_columns(&view, c.position, &shadows, sun, s.shadow_caster_distance)
        });
        let camera_frustum = Frustum::new(view.view_proj);
        let water_frustum = Frustum::new(view.reflection);
        let shadow_frusta = shadows
            .matrices
            .map(|m| Frustum::new(Mat4::from_cols_array_2d(&m)));
        self.lists.clear();
        let DrawLists {
            chunk_visibility,
            water_order,
            visible,
            reflected,
            candidates,
            casters,
            passes,
        } = &mut self.lists;
        visible.reserve(frame.draws.len());
        let mut reflection_bounds: Option<UvRect> = None;
        let mut terrain_vertices = 0u64;
        let mut chunks_visible = 0;
        let needs_shadows = s.needs_shadow_maps();
        for (i, draw) in frame.draws.iter().enumerate() {
            let mesh = self
                .meshes
                .get(&draw.mesh)
                .ok_or(RenderError::StaleMesh(draw.mesh))?;
            if (draw.layer == Layer::Cloud && !s.clouds) || (draw.layer == Layer::Water && !s.water)
            {
                continue;
            }
            let bounds = mesh.bounds.transform(draw.model, c.position);
            let in_view = draw.layer == Layer::Hand || camera_frustum.intersects(bounds);
            if matches!(draw.layer, Layer::Opaque | Layer::Water) {
                // Parts of one chunk have different bounds. One visible part
                // is enough, even when earlier parts were outside the frustum.
                let origin = draw.model.w_axis.truncate().to_array();
                let key = origin.map(|x| if x == 0. { 0 } else { x.to_bits() });
                let seen = chunk_visibility.entry(key).or_default();
                if in_view {
                    terrain_vertices += u64::from(mesh.vertices);
                    chunks_visible += u32::from(!*seen);
                    *seen = true;
                }
            }
            if in_view {
                visible.push(i);
                if draw.layer == Layer::Water {
                    water_order.push((i, view.forward.dot(bounds.center)));
                }
                if s.reflection_scissor && s.reflections && draw.layer == Layer::Water {
                    let rect = camera::project_water(view.view_proj, bounds, s.projection_mode);
                    reflection_bounds = Some(reflection_bounds.map_or(rect, |r| r.union(rect)));
                }
            }
            if s.gpu_culling && s.indirect && draw.layer == Layer::Opaque && draw.tint == Vec3::ONE
            {
                candidates.push((
                    i,
                    [
                        (bounds.center - bounds.half).extend(0.).to_array(),
                        (bounds.center + bounds.half).extend(0.).to_array(),
                    ],
                ));
            }
            if s.water
                && s.reflections
                && draw.layer == Layer::Opaque
                && water_frustum.intersects(bounds)
            {
                reflected.push(i);
            }
            // Cascade depth has no transmittance. A fading cloud cell must
            // not cast a solid shadow as soon as its mesh appears.
            if needs_shadows && matches!(draw.layer, Layer::Opaque | Layer::Entity) {
                for (j, f) in shadow_frusta.iter().enumerate() {
                    let in_volume = match (draw.layer, &reference_columns) {
                        (Layer::Opaque, Some(columns)) => columns[j].overlaps(Bounds {
                            center: draw.model.w_axis.truncate(),
                            half: Vec3::ZERO,
                        }),
                        _ => caster_volume[j].overlaps(bounds),
                    };
                    if in_volume && f.intersects(bounds) {
                        casters[j].push(i);
                    }
                }
            }
        }
        // Alpha blending requires the nearest water last. Preserve submission
        // order for opaque geometry and non-water overlays.
        if water_order.len() > 1 {
            water_order.sort_by(|a, b| b.1.total_cmp(&a.1));
            let slots = visible
                .iter_mut()
                .filter(|i| frame.draws[**i].layer == Layer::Water);
            for (slot, &(index, _)) in slots.zip(water_order.iter()) {
                *slot = index;
            }
        }
        passes.extend(graph::schedule(frame, visible));
        debug_assert!(graph::validate(passes).is_ok());
        let sky = frame.sky;
        let mut scene = globals(frame, &view, prev, sun, size);
        // A retained target isn't evidence of a current reflection. The
        // reference pass draws an unmirrored view, unsuitable for this lookup.
        if passes.contains(&Pass::Reflection)
            && !reflected.is_empty()
            && s.projection_mode == ProjectionMode::Standard
        {
            scene.water_projection[3] = (c.position.y - s.water_level).max(0.);
        }
        let cmd = Commands {
            frame,
            passes,
            scene,
            shadows,
            visible,
            reflected,
            reflection_bounds: reflection_bounds.unwrap_or(UvRect::FULL),
            casters: casters.each_ref().map(Vec::as_slice),
            candidates,
            sky: SkyPush {
                forward: view.forward.extend(0.).to_array(),
                right: view.right.extend(0.).to_array(),
                up: view.up.extend(0.).to_array(),
                sun_dir: sun.extend(0.).to_array(),
                sky_color: sky.sky_color.extend(1. - sky.overcast).to_array(),
                horizon_color: sky.horizon_color.extend(1.).to_array(),
                params: [
                    view.aspect,
                    (c.fov_y * 0.5).tan(),
                    sky.sun_intensity,
                    sky.moon_intensity,
                ],
                time_and_position: [sky.time, c.position.x, c.position.y, c.position.z],
            },
            reflection: view.reflection.to_cols_array_2d(),
            projection: view.projection.to_cols_array_2d(),
            render_extent: size,
            reset_history: prev.is_none(),
        };
        let mut out = self.backend.submit(&cmd)?;
        out.stats.resolution_scale = scale;
        out.stats.chunks_total = chunk_visibility.len() as u32;
        out.stats.chunks_visible = chunks_visible;
        out.stats.terrain_vertices = terrain_vertices;
        if out.rendered {
            if let Some(t) = &out.stats.gpu {
                self.resolution.observe(t.total_ms);
            }
            self.history = s.taa_active().then_some(History {
                view_proj: view.view_proj,
                origin: c.position,
                forward: view.forward,
                fov_y: c.fov_y,
                size,
                samples: s.msaa_samples,
                mode: s.projection_mode,
                jitter,
            });
        }
        Ok(out)
    }
}

/// Quantized origin shared with the world lighting extractor.
pub fn lpv_origin(camera_position: Vec3, grid_size: u32, cell_size: f32) -> Vec3 {
    let cell = cell_size.max(0.01);
    ((camera_position - (cell * grid_size as f32 * 0.5)) / cell).floor() * cell
}

fn globals(
    frame: &Frame,
    view: &View,
    prev: Option<History>,
    sun: Vec3,
    size: [u32; 2],
) -> Globals {
    let sky = frame.sky;
    let s = frame.settings;
    let origin = frame.camera.position;
    let previous = prev.map_or(view.view_proj, |p| {
        p.view_proj * Mat4::from_translation(origin - p.origin)
    });
    let cell = s.lpv_cell_size.max(0.01);
    let grid = s.lpv_grid_size as f32;
    let lpv_origin = lpv_origin(origin, s.lpv_grid_size, cell);
    let flag = |v: bool| f32::from(v);
    let water = if s.water {
        frame.camera_water
    } else {
        [[0.; 2]; 4]
    };
    Globals {
        view_proj: view.view_proj.to_cols_array_2d(),
        view_proj_prev: previous.to_cols_array_2d(),
        cam_pos: origin.extend(1.).to_array(),
        water_bottom: water.map(|[bottom, _]| bottom - origin.y),
        water_top: water.map(|[_, top]| top - origin.y),
        sun_dir: sun.extend(0.).to_array(),
        sun_color: sky.sun_color.extend(1.).to_array(),
        fog_color: sky.fog_color.extend(sky.fog_end).to_array(),
        water_projection: [
            frame.camera.near,
            frame.camera.far,
            flag(s.projection_mode == ProjectionMode::Standard),
            0.,
        ],
        params: [sky.time, sky.fog_density, flag(s.fog), sky.sun_intensity],
        lighting: [
            sky.ambient,
            flag(s.textures),
            flag(s.pbr),
            flag(frame.voxel_light_revision.is_some()),
        ],
        // Post effects are independent of the material atlas. In particular,
        // explicit grain and grading work with a non-PBR texture pack.
        render_flags: [
            if s.atlas_mipmaps {
                f32::from(s.anisotropic_filtering.clamp(1, 16))
            } else {
                0.
            },
            frame.water_seconds,
            flag(s.vignette > 0. || s.film_grain > 0. || s.color_grading > 0.),
            0.,
        ],
        shadow_params: [
            s.shadow_pcf_samples.clamp(1, 16) as f32,
            flag(s.shadow_cascade_blend),
            s.shadow_strength * flag(s.shadows),
            flag(s.shadows),
        ],
        pbr_params: [
            s.pbr_quality as f32,
            s.exposure,
            s.saturation,
            s.ssao_strength * flag(s.ssao_active()),
        ],
        volumetric_params: [
            flag(s.volumetric),
            s.volumetric_density,
            s.volumetric_steps.clamp(1, 128) as f32,
            s.volumetric_scattering,
        ],
        viewport_size: [
            size[0] as f32,
            size[1] as f32,
            flag(s.debug_channel != 0),
            s.debug_channel as f32,
        ],
        lpv_params: [flag(s.lpv), s.lpv_intensity, cell, grid],
        lpv_origin: lpv_origin.extend(0.).to_array(),
        horizon_color: sky.horizon_color.extend(0.).to_array(),
        sky_color: sky.sky_color.extend(1. - sky.overcast).to_array(),
        // Projection column Z holds the negated NDC jitter. Undo it in
        // camera space and rotate back to the unjittered world ray.
        sky_ray_offset: (-view.right * (view.projection.z_axis.x / view.projection.x_axis.x)
            - view.up * (view.projection.z_axis.y / view.projection.y_axis.y))
            .extend(if s.sky { sky.moon_intensity } else { -1. })
            .to_array(),
    }
}
