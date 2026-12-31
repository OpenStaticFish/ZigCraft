//! Join the stream plan to the camera's actual draw list. This opt-in path
//! neither asks the GPU for data nor reruns the frustum tests.

use super::{Backend, ChunkPos, Frame, Layer, MeshId, Renderer, Scene, World};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Missing,
    Pending,
    Empty,
    Disabled,
    Culled,
    Visible,
}

struct Visibility {
    submitted: HashSet<MeshId>,
    visible: HashSet<MeshId>,
}

impl Visibility {
    fn new(renderer: &Renderer<impl Backend>, frame: &Frame) -> Self {
        let submitted = frame
            .draws
            .iter()
            .filter(|d| {
                d.layer == Layer::Opaque || (d.layer == Layer::Water && frame.settings.water)
            })
            .map(|d| d.mesh)
            .collect();
        let visible = renderer
            .camera_draw_indices()
            .iter()
            .filter_map(|&i| frame.draws.get(i))
            .map(|d| d.mesh)
            .collect();
        Self { submitted, visible }
    }

    fn status(&self, scene: &Scene, world: &World, pos: ChunkPos) -> Status {
        if world.chunk(pos).is_none() {
            return Status::Missing;
        }
        let Some(chunk) = scene.chunks.get(&pos) else {
            return Status::Pending;
        };
        let parts = &chunk.parts;
        if parts.is_empty() {
            Status::Empty
        } else if parts.iter().any(|(id, _)| self.visible.contains(id)) {
            Status::Visible
        } else if parts.iter().any(|(id, _)| self.submitted.contains(id)) {
            Status::Culled
        } else {
            Status::Disabled
        }
    }
}

impl Scene {
    /// Log the active streaming plan immediately after a successful render.
    /// Extra chunks retained for eviction or saving are outside the plan.
    pub fn trace_visibility(
        &self,
        world: &World,
        renderer: &Renderer<impl Backend>,
        frame: &Frame,
        frame_number: u64,
    ) {
        let visibility = Visibility::new(renderer, frame);
        let region = world.diagnostic_region();
        let mut missing = 0;
        let mut pending = 0;
        let mut empty = 0;
        let mut disabled = 0;
        let mut culled = 0;
        let mut visible = 0;
        let mut first_gap = None;
        for &pos in world.stream_targets() {
            let status = visibility.status(self, world, pos);
            match status {
                Status::Missing => missing += 1,
                Status::Pending => pending += 1,
                Status::Empty => empty += 1,
                Status::Disabled => disabled += 1,
                Status::Culled => culled += 1,
                Status::Visible => visible += 1,
            }
            if matches!(status, Status::Missing | Status::Pending | Status::Empty) {
                first_gap.get_or_insert(pos);
            }
            if region.is_some_and(|bounds| bounds.contains(pos)) {
                tracing::info!(
                    frame_number,
                    x = pos.x,
                    z = pos.z,
                    ?status,
                    "DIAGNOSE_VISIBILITY"
                );
            }
        }
        let boundary = world.boundary_report();
        tracing::info!(
            frame_number,
            targets = world.stream_targets().len(),
            visible,
            culled,
            disabled,
            empty,
            pending,
            missing,
            ?first_gap,
            boundary_ready = boundary.ready,
            boundary_pending = boundary.pending.len(),
            boundary_missing = boundary.missing.len(),
            "CPU_CULL"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use glam::Vec3;
    use zc_renderer::recording::Recorder;
    use zc_voxel::GeneratorId;
    use zc_world::WorldConfig;

    #[test]
    fn distinguishes_streaming_gaps_from_culling_and_safe_render() -> Result<()> {
        let mut world = World::new(WorldConfig {
            generator: GeneratorId::Flat,
            workers: 2,
            render_distance: 2,
            ..Default::default()
        })?;
        let center = ChunkPos::new(-1, -1);
        world.settle(center)?;
        assert_eq!(world.stream_targets()[0], center);
        let mut scene = Scene::new();
        let mut renderer = Renderer::new(Recorder {
            size: [800, 600],
            ..Default::default()
        });
        let mut frame = Frame::default();
        frame.camera.position = Vec3::new(-8., 68., -8.);
        assert!(renderer.render(&frame)?.rendered);
        let before = Visibility::new(&renderer, &frame);
        assert_eq!(before.status(&scene, &world, center), Status::Pending);
        assert_eq!(
            before.status(&scene, &world, ChunkPos::new(9, 9)),
            Status::Missing
        );

        scene.sync(&mut renderer, &mut world, usize::MAX)?;
        scene.append_terrain(&mut frame);
        let stats = renderer.render(&frame)?.stats;
        let after = Visibility::new(&renderer, &frame);
        assert_eq!(
            after.status(&scene, &world, ChunkPos::new(-1, -2)),
            Status::Visible
        );
        assert_eq!(
            after.status(&scene, &world, ChunkPos::new(-1, 0)),
            Status::Culled
        );
        let in_view = world
            .stream_targets()
            .iter()
            .filter(|&&pos| after.status(&scene, &world, pos) == Status::Visible)
            .count();
        assert_eq!(in_view, stats.chunks_visible as usize);

        frame.draws.clear();
        assert!(renderer.render(&frame)?.rendered);
        let safe = Visibility::new(&renderer, &frame);
        assert!(
            world
                .stream_targets()
                .iter()
                .all(|&pos| safe.status(&scene, &world, pos) == Status::Disabled)
        );
        scene.chunks.get_mut(&center).unwrap().parts.clear();
        assert_eq!(safe.status(&scene, &world, center), Status::Empty);
        Ok(())
    }
}
