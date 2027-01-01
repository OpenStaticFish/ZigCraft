//! Dedicated, uncapped render workload. Sampling includes streaming, uploads,
//! scene extraction, culling, fence waits and actual command submission.
use crate::{Host, options::Options};
use anyhow::{Result, ensure};
use glam::{Vec3, Vec3Swizzles};
use std::time::{Duration, Instant};
use zc_benchmark::{Config, CpuPhaseMs, Pose, Runner, RuntimeMetadata, WorldStats};
use zc_client::{Play, Scene};

pub use zc_benchmark::cli::Workload;

impl Options {
    pub fn prepare_workload(&mut self) -> Result<()> {
        if let Some(crate::options::Mode::Benchmark(w)) = &self.mode {
            w.validate_outputs()?;
            ensure!(
                w.duration.is_finite() && w.duration > 0.,
                "invalid duration"
            );
            ensure!(
                self.replay.is_none()
                    && self.ui_replay.is_none()
                    && self.fixture().is_none()
                    && self.screenshot_path.is_none()
                    && !self.check_assets,
                "benchmark requires an uninterrupted rendering workload"
            );
            self.defaults = true;
            self.skip_present = true;
            self.window = false;
            self.auto_world = Some(w.world.clone());
            self.seed = Some(w.seed.to_string());
            self.auto_preset = Some(w.preset.to_string());
            self.width = Some(w.width);
            self.height = Some(w.height);
            self.render_distance = w.render_distance.filter(|n| *n != 0);
            self.save_dir = None;
            self.no_audio = true;
        }
        Ok(())
    }
}

fn advance_pose(play: &mut Play, scene: &mut Scene, pose: Pose, dt: Duration) -> Result<()> {
    let player = &mut play.game.player;
    if player.eye().distance_squared(pose.pos) > 64. * 64. {
        scene.reset_history = true;
    }
    player.teleport(pose.pos - Vec3::Y * 1.62);
    player.yaw = pose.yaw();
    player.pitch = pose.pitch();
    play.refresh_climate();
    play.game.environment.advance(dt.as_secs_f64());
    let center = play.game.center();
    // A high camera can look entirely beyond the nearest chunks. Include
    // the cost of loading the first view in the teleport frame itself.
    if play.world.chunk(center).is_none() {
        play.world.load_arrival(center, pose.look.xz())?;
    }
    play.world.tick(center)?;
    Ok(())
}

pub fn run(
    host: &mut Host,
    play: &mut Play,
    scene: &mut Scene,
    args: &Options,
    w: &Workload,
) -> Result<()> {
    let mut config = Config::new(
        w.preset.name(),
        w.scenario.name(),
        play.world.render_distance(),
        w.duration,
        &w.world,
        host.renderer.extent(),
    )?;
    config.world_seed = w.seed;
    let options = args.config(&host.settings)?.options;
    config.build.runtime = Some(RuntimeMetadata {
        workers: args.worker_count(),
        mesh_budget_mb: args.mesh_budget(),
        validation: args.validation,
        water: options.water,
        caves: options.caves,
        decorations: options.decorations,
        // The benchmark always starts with stock preferences. Record the
        // resolved preset and all runtime overrides, never the user's file.
        settings: serde_json::to_value(&host.settings)?,
    });
    let caps = host.renderer.capabilities();
    ensure!(
        caps.timestamps,
        "this device cannot record benchmark timestamps"
    );
    if config.provenance.gpu_adapter == "unknown" {
        config.provenance.gpu_adapter.clone_from(&caps.device);
    }
    if config.provenance.gpu_driver == "unknown" {
        config.provenance.gpu_driver.clone_from(&caps.driver);
    }
    config.build.timing_limits_enforced &= !w.report_only_timing;
    config.evidence_mode |= w.evidence;
    tracing::info!(preset=%w.preset,scenario=%w.scenario,seconds=w.duration,"benchmark warmup");
    let mut runner = Runner::new(config);
    let mut boundary = Instant::now();
    let mut previous = boundary;
    let mut peak_world_bytes = 0;
    let mut peak_mesh_vertices = 0;
    let mut peak_plan_bytes = 0;

    while !runner.is_complete() {
        let start = Instant::now();
        let dt = start.duration_since(previous);
        previous = start;
        advance_pose(play, scene, runner.pose(), dt)?;
        scene.sync(&mut host.renderer, &mut play.world, 16 << 20)?;
        let queues = play.world.stats();
        peak_world_bytes = peak_world_bytes.max(queues.bytes);
        peak_mesh_vertices = peak_mesh_vertices.max(queues.vertices);
        peak_plan_bytes = peak_plan_bytes.max(play.world.generator().cache_bytes());
        ensure!(
            !queues.budget_limited,
            "benchmark needs distance {}, memory budget allows {}",
            queues.requested_distance,
            queues.active_distance
        );
        let recording = Instant::now();
        let request = scene.frame(
            &mut host.renderer,
            play,
            &host.materials,
            &host.settings,
            true,
        )?;
        let output = host.renderer.render(&request)?;
        let end = Instant::now();
        let elapsed = end.duration_since(boundary).as_secs_f64();
        boundary = end;
        let c = &output.stats.cpu;
        // Schema 4 includes fence wait in begin_frame. The renderer reports
        // the two phases separately so overlays can stack them directly.
        let begin_frame = c.begin_frame_ms + c.fence_wait_ms;
        let cpu = CpuPhaseMs {
            begin_frame,
            fence_wait_within_begin_frame: c.fence_wait_ms,
            screen_update: recording.duration_since(start).as_secs_f64() * 1000.,
            record_draw: (end.duration_since(recording).as_secs_f64() * 1000.
                - begin_frame
                - c.submit_ms)
                .max(c.record_ms),
            end_frame_submit: c.submit_ms,
        };
        let stats = WorldStats {
            chunks_rendered: output.stats.chunks_visible,
            vertices_rendered: output.stats.terrain_vertices,
            gen_queue: queues.gen_queue,
            mesh_queue: queues.mesh_queue,
            light_queue: queues.light_queue,
            upload_queue: queues.upload_queue,
        };
        runner.record_frame(elapsed, cpu, &output, stats)?;
    }
    for completion in host.renderer.collect_pending_timings()? {
        runner.record_gpu_completion(&completion)?;
    }
    if let Some(trace) = &w.trace {
        runner.write_csv(trace)?;
    }
    if let Some(dir) = &w.profile_dir {
        runner.write_profile(dir)?;
    }
    let result = runner.write_results(&w.output)?;
    tracing::info!(frames=result.frames, fps=result.fps.avg, p1=result.fps.p1,
        frame_p99_ms=result.frame_ms.p99,gpu_samples=result.gpu_ms.completed_samples,
        peak_world_bytes, peak_mesh_vertices, peak_plan_bytes,
        path=%w.output.display(),"benchmark complete");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_benchmark::Scenario;
    use zc_client::{Materials, Presets, Settings};
    use zc_renderer::{Renderer, recording::Recorder};
    use zc_world::WorldConfig;

    #[test]
    fn each_teleport_submits_visible_terrain_on_the_arrival_frame() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut settings = Settings::default();
        Presets::load(&root)?.apply(&mut settings, "low")?;
        let materials = Materials {
            tiles: [[0; 3]; 256],
            pbr: false,
            resolution: 64,
            colors: [[255; 3]; 256],
        };
        let mut play = Play::open(
            WorldConfig {
                seed: 12345,
                render_distance: settings.render_distance,
                workers: 2,
                ..Default::default()
            },
            &settings,
            materials.tiles,
            None,
        )?;
        let mut renderer = Renderer::new(Recorder {
            size: [1920, 1080],
            ..Default::default()
        });
        let mut scene = Scene::new();
        for instant in [4., 8., 12., 16., 20.] {
            let pose = Scenario::TeleportEviction.pose(instant);
            advance_pose(&mut play, &mut scene, pose, Duration::ZERO)?;
            scene.sync(&mut renderer, &mut play.world, 16 << 20)?;
            let frame = scene.frame(&mut renderer, &play, &materials, &settings, true)?;
            let stats = renderer.render(&frame)?.stats;
            assert!(
                stats.chunks_visible > 0 && stats.terrain_vertices > 0,
                "blank arrival at {pose:?}"
            );
            assert!(!play.world.stats().budget_limited);
        }
        Ok(())
    }
}
