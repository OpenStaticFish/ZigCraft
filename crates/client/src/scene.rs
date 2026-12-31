//! Extraction of an immutable world frame. The GPU cache belongs to one
//! scene and is discarded at world transition, independently of save data.
mod diagnostics;

use crate::{Materials, Play, Settings, geometry};
use anyhow::Result;
use glam::{Mat4, Quat, Vec3, Vec4};
use std::collections::{BTreeMap, HashMap};
use zc_environment::clouds::{CloudField, CloudSettings};
use zc_meshing::{Mesh, Vertex};
use zc_renderer::{Backend, Camera, Draw, Frame, Layer, Light, MeshId, RenderError, Renderer, Sky};
use zc_voxel::{BlockId, BlockPos, CHUNK_AREA, CHUNK_VOLUME, Chunk, ChunkPos, Face};
use zc_world::{LpvGrid, World};

// Sample the half-block neighbourhood of the eye. Even when the eye is
// dry, the 3 cm near plane can enter a pool across a voxel edge or corner.
fn camera_water(eye: Vec3, wet: impl Fn(BlockPos) -> bool) -> [[f32; 2]; 4] {
    let start = BlockPos::from_point(eye - Vec3::splat(0.5));
    std::array::from_fn(|i| {
        let mut pos = start;
        if i & 1 != 0 {
            pos = pos.neighbor(Face::East);
        }
        if i & 2 != 0 {
            pos = pos.neighbor(Face::South);
        }
        if !wet(pos) {
            pos = pos.neighbor(Face::Top);
            if !wet(pos) {
                return [0.; 2];
            }
        }
        let mut bottom = pos;
        while wet(bottom.neighbor(Face::Bottom)) {
            bottom.y -= 1;
        }
        while wet(pos.neighbor(Face::Top)) {
            pos.y += 1;
        }
        [bottom.y as f32, (pos.y + 1) as f32]
    })
}

// One bit per voxel in wet chunks, no heap allocation for dry chunks.
// Scan downward so only plants connected to water above them count.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WaterMask(Box<[u64]>);

impl WaterMask {
    fn from_chunk(chunk: &Chunk) -> Self {
        if !chunk.blocks.contains(&BlockId::WATER) {
            return Self(Box::default());
        }
        let mut bits = vec![0u64; CHUNK_VOLUME / 64];
        let mut above = [false; CHUNK_AREA];
        for (index, &id) in chunk.blocks.iter().enumerate().rev() {
            let wet = &mut above[index % CHUNK_AREA];
            *wet = id == BlockId::WATER || (*wet && id.is_aquatic_plant());
            if *wet {
                bits[index / 64] |= 1 << (index % 64);
            }
        }
        Self(bits.into_boxed_slice())
    }

    fn contains(&self, pos: BlockPos) -> bool {
        pos.local().is_some_and(|local| {
            let i = local.index();
            !self.0.is_empty() && self.0[i / 64] & (1 << (i % 64)) != 0
        })
    }
}

// Occupancy changes only when the whole seam group has uploaded successfully.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PublishedChunk {
    parts: Vec<(MeshId, Layer)>,
    water: WaterMask,
}

#[derive(Default)]
pub struct Scene {
    chunks: BTreeMap<ChunkPos, PublishedChunk>,
    items: HashMap<BlockId, MeshId>,
    outline: Option<MeshId>,
    clouds: CloudLayer,
    lpv: VoxelLights,
    pub reset_history: bool,
}

#[derive(Default)]
struct VoxelLights {
    key: Option<(u64, Vec3, u32, f32)>,
    grid: LpvGrid,
    scratch: LpvGrid,
    revision: u64,
}

impl VoxelLights {
    fn update(&mut self, world: &World, origin: Vec3, size: u32, cell: f32) -> Result<()> {
        let key = (world.geometry_revision(), origin, size, cell);
        if self.key != Some(key) {
            // Distant arrivals invalidate extraction, but only local changes
            // should bypass the GPU propagation interval.
            world.write_lpv_grid(origin, size, cell, 2048, &mut self.scratch)?;
            if self.scratch != self.grid {
                std::mem::swap(&mut self.grid, &mut self.scratch);
                self.revision = self.revision.wrapping_add(1);
            }
            self.key = Some(key);
        }
        Ok(())
    }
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

fn hand_model(pose: Vec4, fov_y: f32, [width, height]: [u32; 2]) -> Mat4 {
    // Author the anchor in projected coordinates, including on portrait displays.
    let aspect = width.max(1) as f32 / height.max(1) as f32;
    let slope = (fov_y * 0.5).tan();
    let depth = 0.85 + pose.z;
    let offset = Vec3::new(
        (0.66 + pose.x) * aspect * depth * slope,
        (-0.85 + pose.y) * depth * slope,
        -depth,
    );
    let size = 0.40 * slope.min(0.95) * aspect.min(1.);
    let tilt =
        Quat::from_rotation_y(0.4) * Quat::from_rotation_x(0.2) * Quat::from_rotation_z(pose.w);
    Mat4::from_scale_rotation_translation(Vec3::splat(size), tilt, offset)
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
        self.chunks.get(&pos).map_or(&[], |chunk| &chunk.parts)
    }

    fn published_water(&self, eye: Vec3) -> [[f32; 2]; 4] {
        camera_water(eye, |pos| {
            self.chunks
                .get(&pos.chunk())
                .is_some_and(|chunk| chunk.water.contains(pos))
        })
    }

    /// Stage each seam group before replacing any visible handles. A failed
    /// upload retains the entire group and requeues it with the remaining work.
    pub fn sync<B: Backend>(
        &mut self,
        renderer: &mut Renderer<B>,
        world: &mut World,
        budget: usize,
    ) -> zc_renderer::Result<usize> {
        let mut changes = world.drain_meshes_budget(budget);
        changes.sort_by_key(|c| c.mesh.is_some());
        let mut uploaded = 0;
        let mut staged = Vec::new();
        let mut pending = changes.as_slice();
        for group in changes.chunk_by(|a, b| a.upload_group == b.upload_group) {
            let retry = pending;
            pending = &pending[group.len()..];
            if !group.iter().all(|c| world.mesh_is_current(c)) {
                for change in group {
                    world.retry_upload(change);
                }
                continue;
            }
            for change in group {
                let Some(mesh) = &change.mesh else {
                    continue;
                };
                match upload_chunk(renderer, mesh) {
                    Ok(parts) => {
                        uploaded += mesh.bytes();
                        // mesh_is_current verified the resident revision above.
                        let water =
                            WaterMask::from_chunk(world.chunk(change.pos).expect("current mesh"));
                        staged.push((change.pos, PublishedChunk { parts, water }));
                    }
                    Err(err) => {
                        for (id, _) in staged.drain(..).flat_map(|(_, chunk)| chunk.parts) {
                            renderer.remove_mesh(id);
                        }
                        for change in retry {
                            world.retry_upload(change);
                        }
                        return Err(err);
                    }
                }
            }
            for change in group {
                if let Some(old) = self.chunks.remove(&change.pos) {
                    for (id, _) in old.parts {
                        renderer.remove_mesh(id);
                    }
                }
            }
            self.chunks.extend(staged.drain(..));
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
        for (pos, chunk) in &self.chunks {
            let (x, z) = pos.origin();
            let offset = Vec3::new(x as f32, 0., z as f32);
            for &(mesh, layer) in &chunk.parts {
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
            camera_water: self.published_water(eye),
            water_seconds: (game.elapsed_seconds() % 512.) as f32,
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
                fog_end: play
                    .world
                    .stream_edge_distance(glam::Vec2::new(eye.x, eye.z)),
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
            self.lpv.update(&play.world, origin, size, cell)?;
            frame.voxel_light_revision = Some(self.lpv.revision);
            frame.lpv_occlusion.clone_from(&self.lpv.grid.occlusion);
            frame
                .lights
                .extend(self.lpv.grid.lights.iter().map(|l| Light {
                    position: Vec3::from_slice(&l.pos_radius),
                    radius: l.pos_radius[3],
                    color: Vec3::from_slice(&l.color),
                    intensity: l.color[3],
                }));
        }
        for (transform, appearance) in game.visible_actors() {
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
                let model = hand_model(game.hand_pose(), frame.camera.fov_y, renderer.extent());
                let mut draw = Draw::new(id, model.w_axis.truncate(), Layer::Hand);
                draw.model = model;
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
        for (_, chunk) in std::mem::take(&mut self.chunks) {
            for (id, _) in chunk.parts {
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
    fn camera_water_tracks_adjacent_pool_through_plants_at_negative_coordinates() {
        let mut chunk = Chunk::new(ChunkPos::new(-1, -2));
        chunk.set_block(15, 89, 15, BlockId::KELP);
        for y in 90..=92 {
            chunk.set_block(15, y, 15, BlockId::WATER);
        }
        chunk.set_block(14, 89, 15, BlockId::SEAGRASS);
        let water = WaterMask::from_chunk(&chunk);
        assert!(!water.contains(BlockPos::new(-2, 89, -17)));
        let levels = |y| camera_water(Vec3::new(0.01, y, -15.99), |pos| water.contains(pos));
        assert_eq!(levels(89.1), [[89., 93.], [0.; 2], [0.; 2], [0.; 2]]);
        assert_eq!(levels(93.01), [[89., 93.], [0.; 2], [0.; 2], [0.; 2]]);
        assert_eq!(levels(94.), [[0.; 2]; 4]);
        assert_eq!(camera_water(Vec3::ZERO, |_| false), [[0.; 2]; 4]);
    }

    fn check_clearance(pose: Vec4) {
        for extent in [[360, 800], [800, 800], [1920, 1080], [3440, 1440]] {
            let aspect = extent[0] as f32 / extent[1] as f32;
            for fov in [30_f32, 70., 90., 120.] {
                let angle = fov.to_radians();
                // Bound all rotations with the cube's enclosing sphere.
                let model = hand_model(pose, angle, extent);
                let radius = model.x_axis.length() * 3_f32.sqrt() / 2.;
                let center = model.w_axis;
                let left =
                    (center.x - radius) / ((-center.z + radius) * aspect * (angle / 2.).tan());
                assert!(left > 0.015, "{pose:?} on {extent:?} at {fov}: {left}");
            }
        }
    }

    #[test]
    fn hand_stays_right_of_crosshair_even_at_full_extension() -> Result<()> {
        use zc_game::{Command, Event, Input, TICK};
        let mut play = Play::open(
            WorldConfig {
                generator: GeneratorId::Flat,
                render_distance: 1,
                workers: 1,
                ..Default::default()
            },
            &Settings::default(),
            [[0; 3]; 256],
            None,
        )?;
        play.game.player.teleport(Vec3::new(8.5, 65., 8.5));
        play.game.player.yaw = 0.;
        play.game.player.pitch = -32_f32.to_radians();
        let mut edits = 0;
        let mut landed = false;
        for frame in 0..200 {
            let mut input = Input::default();
            match frame {
                0 => input.commands.push(Command::Select(1)),
                20 => input.commands.push(Command::Place),
                52 | 128 => input.commands.push(Command::Break),
                90 => input.commands.push(Command::ToggleFlight),
                _ => {}
            }
            if frame >= 84 {
                input.controls.movement.x = 1.;
            }
            play.advance(TICK / 2., input)?;
            check_clearance(play.game.hand_pose());
            for event in play.game.drain_events() {
                match event {
                    Event::Edited { .. } => edits += 1,
                    Event::Landed(_) => landed = true,
                    Event::Footstep(_) | Event::Water { .. } => {}
                }
            }
        }
        assert_eq!(edits, 3);
        assert!(landed);
        Ok(())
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
    fn lpv_ignores_distant_arrivals_but_tracks_local_lights_and_walls() -> Result<()> {
        let mut world = flat();
        let mut volume = VoxelLights::default();
        let origin = Vec3::new(4., 96., 4.);
        world.load_square(CENTER, 0)?;
        world.set_block(8, 99, 8, BlockId::GLOWSTONE)?;
        volume.update(&world, origin, 8, 1.)?;
        assert_eq!(volume.grid.lights.len(), 1);
        let initial = volume.revision;
        let geometry = world.geometry_revision();
        world.settle(CENTER)?;
        assert_ne!(world.geometry_revision(), geometry);
        volume.update(&world, origin, 8, 1.)?;
        assert_eq!(volume.revision, initial);

        world.set_block(8, 99, 8, BlockId::TORCH)?;
        volume.update(&world, origin, 8, 1.)?;
        assert_eq!(volume.grid.lights.len(), 1);
        assert_ne!(volume.revision, initial);
        let torch = volume.revision;
        world.set_block(9, 99, 8, BlockId::STONE)?;
        volume.update(&world, origin, 8, 1.)?;
        assert_ne!(volume.revision, torch);
        Ok(())
    }

    #[test]
    fn deferred_water_edits_retain_at_most_one_bit_per_published_voxel() -> Result<()> {
        let mut world = flat();
        let mut renderer = Renderer::new(Recorder::default());
        let mut scene = Scene::new();
        world.settle(CENTER)?;
        let columns = [-8, 8, 24];
        for x in columns {
            world.set_block(x, 98, 8, BlockId::WATER)?;
        }
        world.settle(CENTER)?;
        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        for x in columns {
            world.set_block(x, 98, 8, BlockId::AIR)?;
        }
        world.settle(CENTER)?;
        scene.sync(&mut renderer, &mut world, 0)?;
        let retained: usize = scene
            .chunks
            .values()
            .map(|c| size_of_val(&*c.water.0))
            .sum();
        assert_eq!(retained, columns.len() * CHUNK_VOLUME / 8);
        for x in columns {
            assert_eq!(
                scene.published_water(Vec3::new(x as f32, 98.2, 8.))[3],
                [98., 99.]
            );
        }
        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        assert!(scene.chunks.values().all(|c| c.water.0.is_empty()));
        Ok(())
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
        let eye = Vec3::new(0.1, 99.01, 0.1);
        assert_eq!(scene.published_water(eye)[3], [0.; 2]);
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
        assert_eq!(scene.published_water(eye)[3], [0.; 2]);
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
        assert_eq!(scene.published_water(eye)[3], [98., 99.]);
        world.set_block(0, 98, 0, BlockId::AIR)?;
        world.settle(CENTER)?;
        scene.sync(&mut renderer, &mut world, 0)?;
        assert_eq!(scene.published_water(eye)[3], [98., 99.]);
        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        assert_eq!(scene.published_water(eye)[3], [0.; 2]);
        for (mesh, _) in old_center {
            assert!(!renderer.backend().meshes.contains(&mesh));
        }
        scene.clear(&mut renderer);
        assert!(renderer.backend().meshes.is_empty());
        Ok(())
    }

    #[test]
    fn failed_second_seam_upload_rolls_back_both_meshes_and_retries_as_a_pair() -> Result<()> {
        let mut world = flat();
        let mut renderer = Renderer::new(Recorder::default());
        let mut scene = Scene::new();
        world.settle(CENTER)?;
        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        let east = ChunkPos::new(1, 0);
        let old = scene.chunks.clone();
        let previous = renderer.backend().meshes.clone();
        world.set_block(15, 98, 8, BlockId::STONE)?;
        world.settle(CENTER)?;
        assert_eq!(world.stats().upload_queue, 2);
        // Both replacements have a single solid layer. Only the first fits.
        renderer.backend_mut().mesh_limit = Some(previous.len() + 1);
        for _ in 0..2 {
            assert!(matches!(
                scene.sync(&mut renderer, &mut world, usize::MAX),
                Err(RenderError::OutOfMemory)
            ));
            assert_eq!(scene.chunks, old);
            assert_eq!(renderer.backend().meshes, previous);
            assert_eq!(world.stats().upload_queue, 2);
        }
        renderer.backend_mut().mesh_limit = None;
        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        for pos in [CENTER, east] {
            assert_ne!(scene.chunks[&pos], old[&pos]);
        }
        assert_eq!(world.stats().upload_queue, 0);
        assert_eq!(renderer.backend().meshes.len(), previous.len());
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
