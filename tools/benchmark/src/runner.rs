//! The CPU interval starts at the previous sample boundary. Warmup, skipped
//! frames and GPU timestamps from another submission cannot inflate FPS.
mod trace;

use crate::{
    BENCHMARK_SCHEMA_VERSION, BenchmarkResults, CompletionEvidence, Config, CpuPhaseMs,
    FRAME_METHOD, GPU_METHOD, GpuPassMs, GpuSummary, Pose, QueuePeaks, Summary, WorstFrame,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::Instant,
};
use zc_render_api::{FrameOutput, Timings};

const WARMUP_S: f64 = 1.;
const WARMUP_TIMEOUT_S: f64 = 90.;

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct WorldStats {
    pub chunks_rendered: u32,
    pub vertices_rendered: u64,
    pub gen_queue: usize,
    pub mesh_queue: usize,
    /// Lighting works in voxels. Other queues count chunks.
    pub light_queue: usize,
    pub upload_queue: usize,
}

impl WorldStats {
    fn settled(self) -> bool {
        self.chunks_rendered > 0
            && self.vertices_rendered > 0
            && self.gen_queue == 0
            && self.mesh_queue == 0
            && self.light_queue == 0
            && self.upload_queue == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
struct Completion {
    total_ms: f64,
    gap_ms: Option<f64>,
    passes: GpuPassMs,
}

#[derive(serde::Serialize)]
struct Sample {
    submission: u64,
    /// The earlier submission whose timestamps were returned on this tick.
    /// Its GPU duration is attached to its own row, even after a late drain.
    retired_submission: Option<u64>,
    uploaded_bytes: u64,
    frame_ms: f64,
    fps: f64,
    cpu: CpuPhaseMs,
    gpu: Option<Completion>,
    world: WorldStats,
    draws: u32,
    submitted_vertices: u64,
    memory_mb: f64,
}

pub struct Runner {
    config: Config,
    started: Instant,
    settled_s: f64,
    ready: bool,
    timeout: bool,
    // High frame rates produce hundreds of thousands of small intervals.
    // Round only when extracting a path pose for the f32 camera.
    sampled_s: f64,
    samples: Vec<Sample>,
}

impl Runner {
    pub fn new(config: Config) -> Self {
        // Reserve a typical window. Longer or faster runs grow on demand.
        let initial = (config.duration_s * 120.).ceil().clamp(64., 65_536.) as usize;
        Self {
            config,
            started: Instant::now(),
            settled_s: 0.,
            ready: false,
            timeout: false,
            sampled_s: 0.,
            samples: Vec::with_capacity(initial),
        }
    }

    pub fn pose(&self) -> Pose {
        self.config.scenario.pose(self.sampled_s as f32)
    }
    pub fn warmup_ready(&self) -> bool {
        self.ready
    }
    pub fn sampled_s(&self) -> f64 {
        self.sampled_s
    }
    pub fn frames(&self) -> usize {
        self.samples.len()
    }

    pub fn is_complete(&self) -> bool {
        self.timeout
            || self.sampled_s >= f64::from(self.config.duration_s)
            || self.started.elapsed().as_secs_f64()
                >= f64::from(self.config.duration_s) + WARMUP_S + WARMUP_TIMEOUT_S
    }

    pub fn skip_frame(&mut self) -> Result<()> {
        ensure!(
            !self.ready,
            "benchmark frame skipped during consecutive wall-clock sampling"
        );
        self.settled_s = 0.;
        self.timeout = self.started.elapsed().as_secs_f64() > WARMUP_TIMEOUT_S;
        ensure!(!self.timeout, "benchmark warmup timed out");
        Ok(())
    }

    /// Record a consecutive uncapped frame interval in seconds. Include
    /// bookkeeping and stalls between frames. The GPU completion in `output`
    /// may correspond to any earlier measured submission.
    pub fn record_frame(
        &mut self,
        dt: f64,
        cpu: CpuPhaseMs,
        output: &FrameOutput,
        world: WorldStats,
    ) -> Result<()> {
        ensure!(
            dt > 0. && (dt * 1000.).is_finite() && dt.recip().is_finite(),
            "invalid benchmark frame time"
        );
        if !output.rendered {
            return self.skip_frame();
        }
        cpu.validate()?;
        if !self.ready {
            self.timeout = self.started.elapsed().as_secs_f64() > WARMUP_TIMEOUT_S;
            self.settled_s = if world.settled() {
                self.settled_s + dt
            } else {
                0.
            };
            self.ready = self.settled_s >= WARMUP_S && !self.timeout;
            return Ok(());
        }
        let id = output.frame;
        ensure!(
            world.chunks_rendered > 0 && world.vertices_rendered > 0,
            "no visible world geometry in measured submission {id}"
        );
        ensure!(
            self.samples.last().is_none_or(|s| s.submission < id),
            "benchmark submission IDs must strictly increase, got {id}"
        );
        let stats = &output.stats;
        let bytes = stats
            .buffer_bytes
            .checked_add(stats.texture_bytes)
            .context("GPU memory counter overflow")?;
        self.samples.push(Sample {
            submission: id,
            retired_submission: stats.gpu.as_ref().map(|t| t.frame),
            uploaded_bytes: stats.uploaded_bytes,
            frame_ms: dt * 1000.,
            fps: dt.recip(),
            cpu,
            gpu: None,
            world,
            draws: stats.draw_calls,
            submitted_vertices: stats.vertices,
            memory_mb: f64::from(bytes as f32 / (1024. * 1024.)),
        });
        if let Some(t) = &stats.gpu {
            self.record_gpu_completion(t)?;
        }
        self.sampled_s += dt;
        Ok(())
    }

    /// After sampling, also feed every completion from collect_pending_timings.
    /// Repeating the same completion is harmless. Reject conflicting
    /// measurements for one submission to preserve the original trace.
    pub fn record_gpu_completion(&mut self, timings: &Timings) -> Result<()> {
        let Ok(index) = self
            .samples
            .binary_search_by_key(&timings.frame, |s| s.submission)
        else {
            // E.g. a warmup submission retiring during measurement.
            return Ok(());
        };
        ensure!(
            timings.total_ms.is_finite()
                && timings.total_ms > 0.
                && timings
                    .gap_ms
                    .is_none_or(|gap| gap.is_finite() && gap >= 0.),
            "invalid GPU measurement for submission {}",
            timings.frame
        );
        let measured = Completion {
            total_ms: timings.total_ms,
            gap_ms: timings.gap_ms,
            passes: GpuPassMs::collect(timings)?,
        };
        let slot = &mut self.samples[index].gpu;
        ensure!(
            slot.is_none_or(|previous| previous == measured),
            "conflicting GPU measurements for submission {}",
            timings.frame
        );
        *slot = Some(measured);
        Ok(())
    }

    pub fn make_results(&self) -> Result<BenchmarkResults> {
        ensure!(
            !self.timeout,
            "benchmark warmup timed out after {WARMUP_TIMEOUT_S} seconds"
        );
        ensure!(
            self.ready && !self.samples.is_empty(),
            "no benchmark samples after warmup"
        );
        ensure!(
            self.sampled_s >= f64::from(self.config.duration_s),
            "benchmark ended early at {:.3}/{:.3} seconds",
            self.sampled_s,
            self.config.duration_s
        );
        let frames = u32::try_from(self.samples.len()).context("too many benchmark frames")?;
        let count = f64::from(frames);
        let mut frame_values = Vec::with_capacity(self.samples.len());
        let mut fps_values = Vec::with_capacity(self.samples.len());
        let mut gpu_values = Vec::with_capacity(self.samples.len());
        let mut gpu_passes = GpuPassMs::default();
        let mut phases = CpuPhaseMs::default();
        let mut queues = QueuePeaks::default();
        let mut memory_max = 0f64;
        let mut submitted = 0.;
        let (mut draws, mut vertices, mut chunks, mut memory) = (0., 0., 0., 0.);
        let mut slowest = 0;
        for (i, s) in self.samples.iter().enumerate() {
            frame_values.push(s.frame_ms);
            fps_values.push(s.fps);
            phases.sum(s.cpu);
            if let Some(gpu) = s.gpu {
                gpu_values.push(gpu.total_ms);
                gpu_passes.sum(gpu.passes);
            }
            draws += f64::from(s.draws);
            submitted += s.submitted_vertices as f64;
            vertices += s.world.vertices_rendered as f64;
            chunks += f64::from(s.world.chunks_rendered);
            memory += s.memory_mb;
            memory_max = memory_max.max(s.memory_mb);
            queues.generation = queues.generation.max(s.world.gen_queue);
            queues.mesh = queues.mesh.max(s.world.mesh_queue);
            queues.light = queues.light.max(s.world.light_queue);
            queues.upload = queues.upload.max(s.world.upload_queue);
            if s.frame_ms > self.samples[slowest].frame_ms {
                slowest = i;
            }
        }
        let worst = &self.samples[slowest];
        let (pass, ms) = worst.gpu.map_or(("none", 0.), |g| g.passes.dominant());
        let worst_frame = WorstFrame {
            frame_index: slowest as u32,
            frame_ms: worst.frame_ms,
            cpu_phase_ms: worst.cpu,
            gpu_total_ms: worst.gpu.map_or(0., |g| g.total_ms),
            dominant_gpu_pass: pass.into(),
            dominant_gpu_pass_ms: ms,
            retired_gpu_frame_index: worst.gpu.map(|_| worst.submission),
        };
        let completed = gpu_values.len();
        let pass_means = gpu_passes.mean(completed);
        let total = Summary::from_samples(gpu_values);
        let gpu_ms = GpuSummary {
            total_method: if completed == 0 {
                "unavailable"
            } else {
                GPU_METHOD
            }
            .into(),
            shadow_avg: pass_means.shadow / 4.,
            opaque_avg: pass_means.opaque,
            total_avg: total.avg,
            total,
            completed_samples: completed,
            completed_pass_ms_avg: pass_means,
        };
        let mut fps = Summary::from_samples(fps_values);
        fps.avg = count / self.sampled_s;
        let c = &self.config;
        Ok(BenchmarkResults {
            schema_version: BENCHMARK_SCHEMA_VERSION,
            artifact_type: "benchmark-result".into(),
            preset: c.preset,
            scenario: c.scenario,
            world_seed: c.world_seed,
            build: c.build.clone(),
            provenance: c.provenance.clone(),
            render_distance: c.render_distance,
            gpu_memory_mb_avg: memory / count,
            gpu_memory_mb_max: memory_max,
            frames,
            duration_s: c.duration_s,
            frame_time_method: FRAME_METHOD.into(),
            fps,
            frame_ms: Summary::from_samples(frame_values),
            max_frame_ms: worst.frame_ms,
            cpu_ms_avg: self.sampled_s * 1000. / count,
            cpu_phase_ms_avg: phases.mean(self.samples.len()),
            gpu_ms,
            draw_calls_avg: draws / count,
            vertices_avg: vertices / count,
            submitted_vertices_avg: submitted / count,
            chunks_rendered_avg: chunks / count,
            queue_peaks: queues,
            worst_frame,
            completion: CompletionEvidence {
                scenario_completed: true,
                sampled_duration_s: self.sampled_s,
                requested_duration_s: f64::from(c.duration_s),
                sampled_frame_count: frames,
                warmup_ready: self.ready,
                warmup_timed_out: self.timeout,
                evidence_mode: c.evidence_mode,
            },
        })
    }

    /// Only successful results go to the requested path. A budget violation
    /// produces a diagnostic beside it and a non-success return value.
    pub fn write_results(&self, path: impl AsRef<Path>) -> Result<BenchmarkResults> {
        let path = path.as_ref();
        let mut results = self.make_results()?;
        results.validate_measurements()?;
        let violations = results.budget_violations();
        if !violations.is_empty() {
            results.artifact_type = "benchmark-slo-failure".into();
            let mut name = path.as_os_str().to_owned();
            name.push(".slo-failure.json");
            let diagnostic = PathBuf::from(name);
            save(&diagnostic, &results)?;
            bail!(
                "benchmark SLO breach ({}), see {}",
                violations.join(", "),
                diagnostic.display()
            );
        }
        save(path, &results)?;
        Ok(results)
    }
}

fn save(path: &Path, result: &BenchmarkResults) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, result)?;
    writeln!(writer)?;
    writer.flush()?;
    Ok(())
}
