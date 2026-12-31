//! Extraction of an immutable world frame. The GPU cache belongs to one
//! scene and is discarded at world transition, independently of save data.
mod diagnostics;

use crate::{Materials, Play, Settings, geometry};
use anyhow::Result;
use glam::{Mat4, Quat, Vec3};
use std::collections::{BTreeMap, HashMap};
use zc_environment::clouds::{CloudField, CloudSettings};
use zc_meshing::{Mesh, Vertex};
use zc_renderer::{Backend, Camera, Draw, Frame, Layer, Light, MeshId, RenderError, Renderer, Sky};
use zc_voxel::{BlockId, ChunkPos};
use zc_world::{LpvGrid, World};

#[derive(Default)]
pub struct Scene {
    chunks: BTreeMap<ChunkPos, Vec<(MeshId, Layer)>>,
    items: HashMap<BlockId, MeshId>,
    outline: Option<MeshId>,
    clouds: CloudLayer,
    lpv: LpvGrid,
    lpv_key: Option<(u64, Vec3, u32, f32)>,
    pub reset_history: bool,
}

/// A cached field and its device mesh have different lifetimes. If the device
/// cannot accept a replacement, the next frame must still upload the geometry
/// even if the player and weather haven't moved.
#[derive(Default)]
struct CloudLayer {
    field: CloudField,
    mesh: Option<MeshId>,
    pending_upload: bool,
}

impl CloudLayer {
    fn draw<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        settings: CloudSettings,
        eye: Vec3,
        snapshot: zc_environment::Snapshot,
    ) -> zc_renderer::Result<Option<Draw>> {
        self.pending_upload |= self.field.update(settings, eye, snapshot);
        if self.pending_upload {
            let vertices = geometry::clouds(&self.field);
            let replacement = if vertices.is_empty() {
                None
            } else {
                Some(upload(renderer, &vertices)?)
            };
            if let Some(old) = self.mesh.take() {
                renderer.remove_mesh(old);
            }
            self.mesh = replacement;
            self.pending_upload = false;
        }
        Ok(self.mesh.map(|id| {
            let mut draw = Draw::new(id, self.field.origin(), Layer::Cloud);
            draw.tint = Vec3::new(snapshot.weather.coverage, self.field.fade_end().recip(), 1.);
            draw
        }))
    }
}

// Nearest missing chunk in the streaming disk. Reflect the eye into the
// positive quadrant and check the first excluded Z for each included X.
fn fog_end(eye: Vec3, center: ChunkPos, radius: i32) -> f32 {
    // Streaming follows the simulation, while the eye may still be in
    // the previous chunk for part of the interpolation interval.
    let (x, z) = center.origin();
    let ox = (eye.x - x as f32 - 8.).abs();
    let oz = (eye.z - z as f32 - 8.).abs();
    let mut closest = (radius as f32 * 16. + 8. - ox).max(0.).powi(2);
    for x in 0..=radius {
        let z = (i64::from(radius).pow(2) - i64::from(x).pow(2)).isqrt() + 1;
        let dx = (x as f32 * 16. - 8. - ox).max(0.);
        let dz = (z as f32 * 16. - 8. - oz).max(0.);
        closest = closest.min(dx * dx + dz * dz);
    }
    closest.sqrt().max(1.)
}

fn upload<B: Backend>(
    renderer: &mut Renderer<B>,
    vertices: &[Vertex],
) -> zc_renderer::Result<MeshId> {
    renderer.upload_mesh(bytemuck::cast_slice(vertices))
}

fn upload_chunk<B: Backend>(
    renderer: &mut Renderer<B>,
    mesh: &Mesh,
) -> zc_renderer::Result<Vec<(MeshId, Layer)>> {
    let mut uploaded = Vec::with_capacity(3);
    for (part, layer) in [
        (&mesh.solid, Layer::Opaque),
        (&mesh.cutout, Layer::Opaque),
        (&mesh.fluid, Layer::Water),
    ] {
        if part.is_empty() {
            continue;
        }
        match upload(renderer, part) {
            Ok(id) => uploaded.push((id, layer)),
            Err(err) => {
                for (id, _) in uploaded {
                    renderer.remove_mesh(id);
                }
                return Err(err);
            }
        }
    }
    Ok(uploaded)
}

impl Scene {
    pub fn new() -> Self {
        Self {
            reset_history: true,
            ..Default::default()
        }
    }
    pub fn chunks(&self) -> usize {
        self.chunks.len()
    }
    pub fn chunk_parts(&self, pos: ChunkPos) -> &[(MeshId, Layer)] {
        self.chunks.get(&pos).map_or(&[], Vec::as_slice)
    }

    /// Publish only complete chunk replacements. A failed upload retains the
    /// last good mesh and requeues every change we have yet to consume.
    pub fn sync<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        world: &mut World,
        budget: usize,
    ) -> zc_renderer::Result<usize> {
        let mut changes = world.drain_meshes_budget(budget);
        changes.sort_by_key(|c| c.mesh.is_some());
        let mut uploaded = 0;
        for (i, change) in changes.iter().enumerate() {
            if !world.mesh_is_current(change) {
                continue;
            }
            let new = if let Some(mesh) = &change.mesh {
                match upload_chunk(renderer, mesh) {
                    Ok(handles) => {
                        uploaded += mesh.bytes();
                        Some(handles)
                    }
                    Err(err) => {
                        for pending in &changes[i..] {
                            world.retry_upload(pending);
                        }
                        return Err(err);
                    }
                }
            } else {
                None
            };
            if let Some(old) = self.chunks.remove(&change.pos) {
                for (id, _) in old {
                    renderer.remove_mesh(id);
                }
            }
            if let Some(new) = new {
                self.chunks.insert(change.pos, new);
            }
        }
        Ok(uploaded)
    }

    /// The live client can reduce its radius if retiring old GPU allocations
    /// isn't enough. Keep benchmarks, exports and fixture captures strict.
    pub fn stream<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        world: &mut World,
        budget: usize,
    ) -> Result<()> {
        match self.sync(renderer, world, budget) {
            Ok(_) => return Ok(()),
            Err(RenderError::OutOfMemory) => renderer.wait_idle()?,
            Err(error) => return Err(error.into()),
        }
        match self.sync(renderer, world, budget) {
            Ok(_) => Ok(()),
            Err(RenderError::OutOfMemory) => {
                world.relieve_memory_pressure()?;
                // Publish removals immediately. Retry the retained edits on
                // subsequent ticks once the seam meshes have been rebuilt.
                self.sync(renderer, world, 0)?;
                self.reset_history = true;
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn item<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        materials: &Materials,
        block: BlockId,
    ) -> Result<MeshId> {
        if let Some(&handle) = self.items.get(&block) {
            return Ok(handle);
        }
        let id = upload(renderer, &geometry::block(block, &materials.tiles))?;
        self.items.insert(block, id);
        Ok(id)
    }

    fn append_terrain(&self, frame: &mut Frame) {
        for (pos, parts) in &self.chunks {
            let (x, z) = pos.origin();
            let offset = Vec3::new(x as f32, 0., z as f32);
            for &(mesh, layer) in parts {
                if layer != Layer::Water || frame.settings.water {
                    frame.draws.push(Draw::new(mesh, offset, layer));
                }
            }
        }
    }

    pub fn frame<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        play: &Play,
        materials: &Materials,
        settings: &Settings,
        show_hand: bool,
    ) -> Result<Frame> {
        let game = &play.game;
        let eye = game.eye();
        let snapshot = game.environment.snapshot();
        let sky = snapshot.sky;
        let mut frame = Frame {
            camera: Camera {
                position: eye,
                forward: game.player.forward(),
                up: Vec3::Y,
                fov_y: settings.fov.to_radians(),
                near: 0.03,
                far: (play.world.active_render_distance() as f32 * 16. + 256.).max(10000.),
            },
            sky: Sky {
                time: sky.time,
                sun_dir: sky.sun_dir,
                sun_color: sky.sun_color,
                sun_intensity: sky.sun_intensity,
                moon_intensity: sky.moon_intensity,
                overcast: sky.overcast,
                fog_end: fog_end(eye, game.center(), play.world.active_render_distance()),
                ambient: sky.ambient,
                sky_color: sky.sky_color,
                horizon_color: sky.horizon_color,
                fog_color: sky.horizon_color,
                fog_density: sky.fog_density,
            },
            settings: settings.render(materials.pbr),
            draws: Vec::with_capacity(self.chunks.len() * 2 + 5),
            ..Default::default()
        };
        self.append_terrain(&mut frame);
        if frame.settings.clouds {
            let cloud_settings = CloudSettings {
                radius: settings.cloud_radius,
                height: settings.cloud_height,
                thickness: settings.cloud_thickness,
                volumetric: settings.clouds_3d_enabled,
                ..Default::default()
            };
            if let Some(draw) = self.clouds.draw(renderer, cloud_settings, eye, snapshot)? {
                frame.draws.push(draw);
            }
        }
        if frame.settings.lpv {
            let size = frame.settings.lpv_grid_size;
            let cell = frame.settings.lpv_cell_size;
            let origin = zc_renderer::lpv_origin(eye, size, cell);
            let key = (play.world.geometry_revision(), origin, size, cell);
            if self.lpv_key != Some(key) {
                play.world
                    .write_lpv_grid(origin, size, cell, 2048, &mut self.lpv)?;
                self.lpv_key = Some(key);
            }
            frame.lpv_occlusion.clone_from(&self.lpv.occlusion);
            frame.lights.extend(self.lpv.lights.iter().map(|l| Light {
                position: Vec3::from_slice(&l.pos_radius),
                radius: l.pos_radius[3],
                color: Vec3::from_slice(&l.color),
                intensity: l.color[3],
            }));
        }
        for (transform, appearance) in game.actors.visible() {
            let id = self.item(renderer, materials, appearance.block)?;
            let mut draw = Draw::new(id, transform.center, Layer::Entity);
            draw.tint = appearance.tint;
            draw.model = Mat4::from_scale_rotation_translation(
                transform.scale,
                transform.rotation,
                transform.center,
            );
            frame.draws.push(draw);
        }
        if show_hand {
            if let Some(hit) = game.target {
                let mesh = match self.outline {
                    Some(id) => id,
                    None => {
                        let id = upload(renderer, &geometry::outline())?;
                        self.outline = Some(id);
                        id
                    }
                };
                let mut draw =
                    Draw::new(mesh, hit.pos.as_vec3() - Vec3::splat(0.002), Layer::Outline);
                draw.model *= Mat4::from_scale(Vec3::splat(1.004));
                frame.draws.push(draw);
            }
            let held = game.inventory.held();
            if !held.is_empty() {
                let id = self.item(renderer, materials, held.block)?;
                let swing = (game.swing * std::f32::consts::PI).sin();
                // Keep the item anchored on wide and narrow displays. The
                // projection scales the model by the inverse half-angle tangent.
                let [width, height] = renderer.extent();
                let aspect = width as f32 / height.max(1) as f32;
                let slope = (frame.camera.fov_y * 0.5).tan();
                let depth = 0.85 + 0.20 * swing;
                let offset = Vec3::new(
                    (0.66 - 0.17 * swing) * aspect * depth * slope,
                    (-0.85 + 0.19 * swing) * depth * slope,
                    -depth,
                );
                let size = 0.40 * slope.min(0.95) * aspect.clamp(0.65, 1.);
                let mut draw = Draw::new(id, offset, Layer::Hand);
                let tilt = Quat::from_rotation_y(0.4)
                    * Quat::from_rotation_x(0.2)
                    * Quat::from_rotation_z(0.45 * swing);
                draw.model = Mat4::from_scale_rotation_translation(Vec3::splat(size), tilt, offset);
                frame.draws.push(draw);
            }
        }
        frame.reset_history = std::mem::take(&mut self.reset_history);
        Ok(frame)
    }

    pub fn clear_items<B: Backend>(&mut self, renderer: &mut Renderer<B>) {
        for (_, id) in self.items.drain() {
            renderer.remove_mesh(id);
        }
    }
    pub fn clear<B: Backend>(&mut self, renderer: &mut Renderer<B>) {
        for (_, parts) in std::mem::take(&mut self.chunks) {
            for (id, _) in parts {
                renderer.remove_mesh(id);
            }
        }
        self.clear_items(renderer);
        if let Some(id) = self.outline.take() {
            renderer.remove_mesh(id);
        }
        if let Some(id) = self.clouds.mesh.take() {
            renderer.remove_mesh(id);
        }
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_renderer::recording::Recorder;
    use zc_voxel::GeneratorId;
    use zc_world::WorldConfig;

    const CENTER: ChunkPos = ChunkPos::new(0, 0);
    #[test]
    fn small_disk_fades_before_the_missing_diagonal_in_flight() {
        for x in [-0.01f32, 0.01, 15.99, 16.01] {
            let center = ChunkPos::from_world(x.floor() as i32, -1);
            let end = fog_end(Vec3::new(x, 340., -0.01), center, 2);
            assert!((16.0..16.02).contains(&end));
        }
        assert!(fog_end(Vec3::splat(8.), CENTER, 2) > 24.);
        let eye = Vec3::new(14., 340., 0.);
        assert_eq!(fog_end(eye, ChunkPos::new(1, 0), 2), 14.);
    }
    #[test]
    fn unchanged_cloud_field_retries_a_failed_upload_and_retires_old_mesh() -> Result<()> {
        let mut layer = CloudLayer::default();
        let mut renderer = Renderer::new(Recorder::default());
        let env = zc_environment::Environment::new(7, Default::default());
        let mut snapshot = env.snapshot();
        let settings = CloudSettings::default();
        let first = layer
            .draw(&mut renderer, settings, Vec3::ZERO, snapshot)?
            .unwrap();
        renderer.backend_mut().mesh_limit = Some(1);
        let next_eye = Vec3::X * 40.;
        assert!(matches!(
            layer.draw(&mut renderer, settings, next_eye, snapshot),
            Err(RenderError::OutOfMemory)
        ));
        assert!(renderer.backend().meshes.contains(&first.mesh));
        renderer.backend_mut().mesh_limit = None;
        let current = layer
            .draw(&mut renderer, settings, next_eye, snapshot)?
            .unwrap();
        assert_ne!(first.mesh, current.mesh);
        assert!(!renderer.backend().meshes.contains(&first.mesh));
        assert_eq!(
            layer
                .draw(&mut renderer, settings, next_eye, snapshot)?
                .unwrap()
                .mesh,
            current.mesh
        );
        snapshot.weather.coverage = 0.;
        assert!(
            layer
                .draw(&mut renderer, settings, next_eye, snapshot)?
                .is_none()
        );
        assert!(renderer.backend().meshes.is_empty());
        Ok(())
    }
    fn flat() -> World {
        World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 2,
            render_distance: 2,
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn incomplete_chunk_upload_retains_previous_generation_and_requeues_the_rest() -> Result<()> {
        let mut world = flat();
        let mut renderer = Renderer::new(Recorder::default());
        let mut scene = Scene::new();
        world.settle(CENTER)?;
        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        let previous = renderer.backend().meshes.clone();
        let old_center = scene.chunk_parts(CENTER).to_vec();
        assert!(!old_center.is_empty());
        world.set_block(0, 98, 0, BlockId::WATER)?;
        world.set_block(5, 99, 5, BlockId::LEAVES)?;
        world.settle(CENTER)?;
        let pending = world.stats().upload_queue;
        assert!(pending > 1);
        renderer.backend_mut().mesh_limit = Some(previous.len() + 1);
        assert!(matches!(
            scene.sync(&mut renderer, &mut world, usize::MAX),
            Err(RenderError::OutOfMemory)
        ));
        assert_eq!(renderer.backend().meshes, previous);
        assert_eq!(scene.chunk_parts(CENTER), old_center);
        assert_eq!(world.stats().upload_queue, pending);
        renderer.backend_mut().mesh_limit = None;
        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        assert!(
            scene
                .chunk_parts(CENTER)
                .iter()
                .any(|(_, layer)| *layer == Layer::Water)
        );
        assert_eq!(world.stats().upload_queue, 0);
        for (mesh, _) in old_center {
            assert!(!renderer.backend().meshes.contains(&mesh));
        }
        scene.clear(&mut renderer);
        assert!(renderer.backend().meshes.is_empty());
        Ok(())
    }

    #[test]
    fn mesh_pressure_reduces_live_radius_without_changing_preferences() -> Result<()> {
        let mut world = flat();
        world.settle(CENTER)?;
        let mut renderer = Renderer::new(Recorder {
            mesh_limit: Some(10),
            ..Default::default()
        });
        let mut scene = Scene::new();
        scene.stream(&mut renderer, &mut world, usize::MAX)?;
        assert_eq!(renderer.backend().idle_waits, 1);
        assert_eq!(world.render_distance(), 2);
        assert_eq!(world.active_render_distance(), 1);
        world.settle(CENTER)?;
        scene.stream(&mut renderer, &mut world, usize::MAX)?;
        assert_eq!(scene.chunks(), 5);
        assert_eq!(world.stats().upload_queue, 0);
        assert!(world.stats().budget_limited);
        Ok(())
    }
}
