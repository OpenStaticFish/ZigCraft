//! Deterministic, tick-based recordings exercise the same rules and renderer as
//! interactive play. Checkpoints settle by default; live steps draw every tick.
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use serde::Deserialize;
use std::path::Path;
use zc_client::{Materials, Play, Scene, Settings};
use zc_environment::weather::WeatherProfile;
use zc_game::{Input, TICK};
use zc_renderer::{Backend, Renderer};
use zc_voxel::{BlockId, BlockPos, ChunkPos};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    steps: Vec<Step>,
    #[serde(default)]
    show_hand: bool,
    lpv: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Step {
    feet: Option<Vec3>,
    /// Yaw and pitch in degrees.
    angles: Option<[f32; 2]>,
    ticks: Option<u32>,
    /// Keep normal streaming budgets and temporal history between frames.
    live: bool,
    input: Input,
    /// Prepare a synthetic edit fixture through the normal resident edit path.
    edits: Vec<([i32; 3], String)>,
    expect_feet: Option<Vec3>,
    expect: Vec<([i32; 3], String)>,
    changed_chunks: Vec<[i32; 2]>,
    expect_chunk: Option<[i32; 2]>,
    actors: Option<zc_game::actors::Snapshot>,
    expect_grounded_actors: Option<usize>,
    weather: Option<WeatherProfile>,
    /// Set the day fraction before advancing, without resetting drift.
    time: Option<f32>,
    draw_clouds: Option<bool>,
    expect_drift: Option<glam::DVec2>,
    expect_time: Option<f32>,
    capture: Option<String>,
    /// Also save the intermediate frames of a live checkpoint.
    capture_ticks: bool,
}

pub fn run<B: Backend>(
    renderer: &mut Renderer<B>,
    play: &mut Play,
    scene: &mut Scene,
    materials: &Materials,
    settings: &Settings,
    src: &Path,
    out: &Path,
) -> Result<()> {
    let data = std::fs::read(src)?;
    let recording: Recording = serde_json::from_slice(&data)?;
    ensure!(!recording.steps.is_empty(), "empty replay");
    let mut settings = settings.clone();
    if let Some(enabled) = recording.lpv {
        settings.lpv_enabled = enabled;
    }
    play.settle()?;
    scene.sync(renderer, &mut play.world, usize::MAX)?;
    for (index, step) in recording.steps.into_iter().enumerate() {
        if let Some(name) = &step.capture {
            ensure!(
                Path::new(name)
                    .file_name()
                    .is_some_and(|s| s == name.as_str()),
                "invalid screenshot name"
            );
        }
        ensure!(
            !step.capture_ticks || (step.live && step.capture.is_some()),
            "step {index} needs a named live capture"
        );
        if let Some(time) = step.time {
            ensure!((0.0..1.0).contains(&time), "invalid time in step {index}");
            play.game.environment.clock.set(time);
        }
        if let Some(checkpoint) = &step.actors {
            play.game
                .actors
                .restore(checkpoint)
                .with_context(|| format!("restore actors in replay step {index}"))?;
            scene.reset_history = true;
        }
        if let Some(profile) = step.weather {
            ensure!(
                profile.wind.is_finite() && (0.0..=1.0).contains(&profile.coverage),
                "invalid weather profile in step {index}"
            );
            play.game.environment.profile = profile;
        }
        if let Some(visible) = step.draw_clouds {
            settings.clouds_enabled = visible;
        }
        if let Some(point) = step.feet {
            ensure!(point.is_finite(), "nonfinite replay position");
            play.game.player.teleport(point);
            play.game.release_input();
            if !step.live {
                play.settle()?;
            }
            scene.reset_history = true;
        }
        if let Some([yaw, pitch]) = step.angles {
            play.game.player.yaw = yaw.to_radians();
            play.game.player.pitch = pitch.to_radians();
        }
        if let Some(expected) = step.expect_feet {
            ensure!(
                play.game.player.position == expected,
                "unexpected feet in step {index}: {:?}",
                play.game.player.position
            );
        }
        for ([x, y, z], name) in step.edits {
            let b = BlockId::parse(&name).with_context(|| format!("unknown block '{name}'"))?;
            ensure!(
                play.world.bounds().contains(y)
                    && play.world.chunk(ChunkPos::from_world(x, z)).is_some(),
                "edit outside resident world in step {index}"
            );
            play.world.set_block(x, y, z, b)?;
        }
        let old: Vec<_> = step
            .changed_chunks
            .into_iter()
            .map(|[x, z]| {
                let pos = ChunkPos::new(x, z);
                (pos, scene.chunk_parts(pos).to_vec())
            })
            .collect();
        let mut input = step.input;
        let ticks = step.ticks.unwrap_or(1);
        ensure!(!step.live || ticks > 0, "live step {index} needs a tick");
        // Let readbacks retire with the normal frames in flight. Keep the
        // receipts in tick order and encode only after the edit window.
        let mut captures = Vec::new();
        if step.capture_ticks {
            let [width, height] = renderer.extent().map(u128::from);
            ensure!(
                width * height * 4 * u128::from(ticks - 1) <= 256 << 20,
                "step {index} exceeds 256 MiB of live captures"
            );
        }
        for tick in 0..ticks {
            play.advance(TICK, input.clone())?;
            input.commands.clear();
            input.controls.look = glam::Vec2::ZERO;
            play.game.drain_events().for_each(drop);
            if step.live {
                scene.stream(
                    renderer,
                    &mut play.world,
                    crate::interactive::FRAME_UPLOAD_BYTES,
                )?;
                // The last tick is drawn by the common checkpoint path.
                if tick + 1 < ticks {
                    let mut frame =
                        scene.frame(renderer, play, materials, &settings, recording.show_hand)?;
                    frame.capture = step.capture_ticks;
                    frame.defer_capture = step.capture_ticks;
                    let rendered = renderer.render(&frame)?;
                    ensure!(rendered.rendered, "skipped live frame in step {index}");
                    if step.capture_ticks {
                        captures.push(rendered.deferred_capture.context("missing live receipt")?);
                    }
                }
            }
        }
        if !step.live {
            play.settle()?;
            scene.sync(renderer, &mut play.world, usize::MAX)?;
        }
        if let Some(expected) = step.expect_grounded_actors {
            let actual = play
                .game
                .actors
                .0
                .query::<&zc_game::actors::Body>()
                .iter()
                .filter(|body| body.grounded)
                .count();
            ensure!(
                actual == expected,
                "step {index} expected {expected} grounded actors, got {actual}"
            );
        }
        for (pos, handles) in old {
            let now = scene.chunk_parts(pos);
            ensure!(
                !handles.is_empty() && !now.is_empty() && handles != now,
                "replay step {index} expected a new mesh at {pos:?}"
            );
        }
        for ([x, y, z], name) in step.expect {
            let expected =
                BlockId::parse(&name).with_context(|| format!("unknown block '{name}'"))?;
            let block = play
                .world
                .resident_block(BlockPos::new(x, y, z))
                .with_context(|| {
                    format!("replay step {index} checked an unloaded column at ({x},{y},{z})")
                })?;
            ensure!(
                block == expected,
                "replay step {index} expected {name} at ({x},{y},{z}), got {}",
                block.def().name
            );
        }
        if let Some([x, z]) = step.expect_chunk {
            ensure!(
                play.game.center() == ChunkPos::new(x, z),
                "replay step {index} missed chunk ({x},{z})"
            );
        }
        if let Some(expected) = step.expect_drift {
            let drift = play.game.environment.snapshot().drift;
            ensure!(
                drift.abs_diff_eq(expected, 1e-7),
                "step {index} expected cloud drift {expected}, got {drift}"
            );
        }
        if let Some(expected) = step.expect_time {
            let time = play.game.environment.clock.fraction();
            ensure!(
                (time - expected).abs() < 1e-6,
                "step {index} expected day fraction {expected}, got {time}"
            );
        }
        let mut frame = scene.frame(renderer, play, materials, &settings, recording.show_hand)?;
        frame.capture = step.capture.is_some();
        let rendered = renderer.render(&frame)?;
        if let Some(gpu) = &rendered.stats.gpu {
            tracing::debug!(?gpu, "replay GPU timings");
        }
        ensure!(rendered.rendered, "replay frame was skipped");
        if let Some(name) = step.capture {
            if !captures.is_empty() {
                renderer.wait_idle()?;
            }
            crate::capture::write(
                &out.join(&name),
                &rendered.capture.context("missing replay capture")?,
            )?;
            for (i, receipt) in captures.into_iter().enumerate() {
                let capture = receipt.try_recv().context("missing retired live frame")?;
                crate::capture::write(&out.join(format!("{name}.{:02}.png", i + 1)), &capture)?;
            }
        }
        tracing::info!(
            step = index,
            feet = ?play.game.player.position,
            scale = rendered.stats.resolution_scale,
            gpu_frame = rendered.stats.gpu.as_ref().map(|t| t.frame),
            gpu_ms = rendered.stats.gpu.as_ref().map(|t| t.total_ms),
            texture_bytes = rendered.stats.texture_bytes,
            ticks = play.game.ticks,
            chunks = scene.chunks(),
            "replay checkpoint passed"
        );
    }
    Ok(())
}
