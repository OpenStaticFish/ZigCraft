//! Stable schema-4 measurements. Pass intervals may overlap, so only the
//! enclosing submission timestamp pair measures the GPU frame duration.
use crate::{BuildMetadata, Preset, Provenance, Scenario};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use zc_render_api::{Pass, Timings};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Summary {
    pub min: f64,
    pub avg: f64,
    pub max: f64,
    pub p1: f64,
    pub p5: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
}

impl Summary {
    /// Summarize finite observations with linear interpolation between ranks.
    /// The recorder and offline trace analysis must use the same percentiles.
    pub fn from_samples(mut sorted: Vec<f64>) -> Self {
        if sorted.is_empty() {
            return Self::default();
        }
        sorted.sort_unstable_by(f64::total_cmp);
        let last = sorted.len() - 1;
        let percentile = |fraction: f64| {
            let position = fraction * last as f64;
            let lo = position.floor() as usize;
            let hi = (lo + 1).min(last);
            let weight = position - lo as f64;
            sorted[lo] * (1. - weight) + sorted[hi] * weight
        };
        Self {
            min: sorted[0],
            avg: sorted.iter().sum::<f64>() / sorted.len() as f64,
            max: sorted[last],
            p1: percentile(0.01),
            p5: percentile(0.05),
            p50: percentile(0.50),
            p95: percentile(0.95),
            p99: percentile(0.99),
        }
    }
}

macro_rules! phases {
    ($name:ident {$($field:ident),+ $(,)?}) => {
        #[derive(Clone,Copy,Debug,Default,Serialize,Deserialize,PartialEq)]
        #[serde(default)]
        pub struct $name { $(pub $field:f64),+ }
        impl $name {
            pub(crate) fn sum(&mut self,other:Self){$(self.$field+=other.$field;)+}
            pub(crate) fn mean(self,count:usize)->Self {
                let n=count.max(1) as f64;
                Self { $($field:self.$field/n),+ }
            }
            pub fn iter(self)->impl Iterator<Item=(&'static str,f64)> {
                [ $((stringify!($field),self.$field)),+ ].into_iter()
            }
            pub(crate) fn validate(self)->Result<()> {
                for (name,ms) in self.iter() {
                    ensure!(ms.is_finite() && ms>=0.,"invalid timing for {name}");
                }
                Ok(())
            }
        }
    };
}

phases!(CpuPhaseMs {
    begin_frame,
    fence_wait_within_begin_frame,
    screen_update,
    record_draw,
    end_frame_submit,
});

phases!(GpuPassMs {
    shadow,
    g_pass,
    ssao,
    lpv,
    sky,
    opaque,
    bloom,
    fxaa,
    post_process,
    water_reflection,
    water,
    cloud,
    entity,
    taa,
    mesh_build,
    culling,
    outline,
    hand,
    ui,
    readback,
});

impl GpuPassMs {
    pub(crate) fn collect(timings: &Timings) -> Result<Self> {
        let mut totals = Self::default();
        for &(pass, ms) in &timings.passes {
            ensure!(
                ms.is_finite() && ms >= 0.,
                "invalid GPU duration for {pass:?}"
            );
            let target = match pass {
                Pass::Culling => &mut totals.culling,
                Pass::Lpv => &mut totals.lpv,
                Pass::Shadow(_) => &mut totals.shadow,
                Pass::Geometry => &mut totals.g_pass,
                Pass::Ssao => &mut totals.ssao,
                Pass::Reflection => &mut totals.water_reflection,
                Pass::Sky => &mut totals.sky,
                Pass::CloudLayer | Pass::Cloud | Pass::CloudBehindWater => &mut totals.cloud,
                Pass::Opaque => &mut totals.opaque,
                Pass::WaterExit | Pass::Water => &mut totals.water,
                Pass::Entity => &mut totals.entity,
                Pass::Outline => &mut totals.outline,
                Pass::Hand => &mut totals.hand,
                Pass::Taa => &mut totals.taa,
                Pass::Bloom => &mut totals.bloom,
                Pass::Compose => &mut totals.post_process,
                Pass::Fxaa => &mut totals.fxaa,
                Pass::Ui => &mut totals.ui,
                Pass::Readback => &mut totals.readback,
            };
            *target += ms;
        }
        totals.validate()?;
        Ok(totals)
    }

    pub(crate) fn dominant(self) -> (&'static str, f64) {
        self.iter()
            .fold(("none", 0.), |best, p| if p.1 > best.1 { p } else { best })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GpuSummary {
    pub total_method: String,
    /// Mean per shadow cascade. The pass breakdown contains their sum.
    pub shadow_avg: f64,
    pub opaque_avg: f64,
    pub total_avg: f64,
    pub total: Summary,
    pub completed_samples: usize,
    pub completed_pass_ms_avg: GpuPassMs,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorstFrame {
    pub frame_index: u32,
    pub frame_ms: f64,
    pub gpu_total_ms: f64,
    pub dominant_gpu_pass: String,
    pub dominant_gpu_pass_ms: f64,
    pub cpu_phase_ms: CpuPhaseMs,
    pub retired_gpu_frame_index: Option<u64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct CompletionEvidence {
    pub scenario_completed: bool,
    pub sampled_duration_s: f64,
    pub requested_duration_s: f64,
    pub sampled_frame_count: u32,
    pub warmup_ready: bool,
    pub warmup_timed_out: bool,
    pub evidence_mode: bool,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueuePeaks {
    pub generation: usize,
    pub mesh: usize,
    #[serde(default)]
    pub light: usize,
    pub upload: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkResults {
    pub schema_version: u32,
    pub artifact_type: String,
    pub preset: Preset,
    pub scenario: Scenario,
    pub world_seed: u64,
    pub build: BuildMetadata,
    pub provenance: Provenance,
    pub render_distance: i32,
    pub gpu_memory_mb_avg: f64,
    pub gpu_memory_mb_max: f64,
    pub frames: u32,
    pub duration_s: f32,
    pub frame_time_method: String,
    pub fps: Summary,
    pub frame_ms: Summary,
    pub max_frame_ms: f64,
    pub cpu_ms_avg: f64,
    pub cpu_phase_ms_avg: CpuPhaseMs,
    pub gpu_ms: GpuSummary,
    pub draw_calls_avg: f64,
    /// Terrain in the main camera, as in the original schema.
    pub vertices_avg: f64,
    /// All passes, including repeated shadow, reflection and depth draws.
    #[serde(default)]
    pub submitted_vertices_avg: f64,
    pub chunks_rendered_avg: f64,
    #[serde(default)]
    pub queue_peaks: QueuePeaks,
    pub worst_frame: WorstFrame,
    pub completion: CompletionEvidence,
}

impl BenchmarkResults {
    pub fn has_full_gpu_coverage(&self) -> bool {
        self.gpu_ms.total_method == crate::GPU_METHOD
            && self.gpu_ms.completed_samples == self.frames as usize
            && self.frames > 0
    }

    /// Resource limits apply even when hosted timing limits are disabled.
    pub fn budget_violations(&self) -> Vec<String> {
        let thresholds = self.preset.thresholds(self.render_distance);
        let mut errors = Vec::new();
        if self.build.timing_limits_enforced && self.fps.p1 < thresholds.fps_p1_min {
            errors.push(format!(
                "p1 FPS {:.2} below {:.2}",
                self.fps.p1, thresholds.fps_p1_min
            ));
        }
        for (what, actual, limit) in [
            ("max frame ms", self.max_frame_ms, thresholds.max_frame_ms),
            (
                "mean draw calls",
                self.draw_calls_avg,
                thresholds.draw_calls_max,
            ),
            ("mean vertices", self.vertices_avg, thresholds.vertices_max),
            (
                "peak GPU MiB",
                self.gpu_memory_mb_max,
                thresholds.gpu_memory_mb_max,
            ),
        ] {
            if what == "max frame ms" && !self.build.timing_limits_enforced {
                continue;
            }
            if actual > limit {
                errors.push(format!("{what} {actual:.2} above {limit:.2}"));
            }
        }
        errors
    }
}

impl BenchmarkResults {
    pub fn validate_measurements(&self) -> Result<()> {
        let completion = &self.completion;
        ensure!(
            self.schema_version == crate::BENCHMARK_SCHEMA_VERSION
                && self.artifact_type == "benchmark-result",
            "unsupported benchmark result"
        );
        ensure!(
            self.frames > 0
                && self.duration_s.is_finite()
                && self.duration_s > 0.
                && completion.scenario_completed
                && completion.warmup_ready
                && !completion.warmup_timed_out
                && completion.sampled_frame_count == self.frames
                && completion.sampled_duration_s.is_finite()
                && completion.requested_duration_s == f64::from(self.duration_s)
                && completion.sampled_duration_s >= completion.requested_duration_s,
            "incomplete benchmark scenario"
        );
        ensure!(
            self.build.headless
                && self.build.sampled_scene == "world"
                && !self.build.resolution.contains(&0),
            "benchmark requires a headless world at a valid resolution"
        );
        ensure!(
            self.worst_frame.frame_index < self.frames
                && self.gpu_ms.completed_samples <= self.frames as usize,
            "invalid benchmark counters"
        );
        ensure!(
            self.frame_ms.avg > 0.
                && self.fps.avg > 0.
                && self.vertices_avg > 0.
                && self.chunks_rendered_avg > 0.,
            "missing rendered world samples"
        );
        if completion.evidence_mode {
            let p = &self.provenance;
            let valid = |s: &str| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("unknown");
            ensure!(
                valid(&p.gpu_adapter)
                    && valid(&p.gpu_driver)
                    && valid(&p.runner)
                    && (valid(&p.rust_toolchain) || valid(&p.zig_toolchain)),
                "benchmark evidence requires adapter, driver, runner and compiler labels"
            );
            ensure!(
                self.has_full_gpu_coverage() && self.gpu_ms.total.min > 0.,
                "benchmark evidence requires GPU timestamps for every sample"
            );
        }
        self.cpu_phase_ms_avg.validate()?;
        self.gpu_ms.completed_pass_ms_avg.validate()?;
        self.worst_frame.cpu_phase_ms.validate()?;
        for s in [self.fps, self.frame_ms, self.gpu_ms.total] {
            ensure!(
                [s.avg, s.min, s.max, s.p1, s.p5, s.p50, s.p95, s.p99]
                    .iter()
                    .all(|x| x.is_finite() && *x >= 0.),
                "invalid benchmark series"
            );
        }
        for x in [
            self.max_frame_ms,
            self.cpu_ms_avg,
            self.gpu_ms.shadow_avg,
            self.gpu_ms.opaque_avg,
            self.gpu_ms.total_avg,
            self.draw_calls_avg,
            self.vertices_avg,
            self.submitted_vertices_avg,
            self.chunks_rendered_avg,
            self.gpu_memory_mb_avg,
            self.gpu_memory_mb_max,
            self.worst_frame.frame_ms,
            self.worst_frame.gpu_total_ms,
            self.worst_frame.dominant_gpu_pass_ms,
        ] {
            ensure!(x.is_finite() && x >= 0., "invalid benchmark result");
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        self.validate_measurements()?;
        let failures = self.budget_violations();
        ensure!(
            failures.is_empty(),
            "benchmark SLO breach ({})",
            failures.join(", ")
        );
        Ok(())
    }
}
