use crate::{BENCHMARK_WORLD_SEED, Scenario};
use anyhow::{Result, ensure};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::{env, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Low,
    Medium,
    High,
    Ultra,
    Extreme,
}

impl Preset {
    pub const BASELINE: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub fn parse(name: &str) -> Result<Self> {
        Self::from_str(name, true).map_err(anyhow::Error::msg)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Ultra => "ultra",
            Self::Extreme => "extreme",
        }
    }
    pub fn thresholds(self, render_distance: i32) -> Thresholds {
        // Timing limits may be report-only on shared machines. Resource
        // budgets apply in both modes, with a 5% draw allowance per extra ring.
        let (distance, minimum_fps, draws, vertices, memory) = match self {
            Self::Low => (6, 12., 700., 3_500_000., 2200.),
            Self::Medium => (10, 8., 2600., 6_000_000., 2400.),
            Self::High => (12, 6., 3600., 8_500_000., 2800.),
            Self::Ultra => (14, 4., 4500., 12_000_000., 3400.),
            Self::Extreme => (16, 3., 5500., 16_000_000., 4096.),
        };
        let extra = f64::from(render_distance.saturating_sub(distance).max(0));
        Thresholds {
            fps_p1_min: minimum_fps,
            max_frame_ms: 260.,
            draw_calls_max: draws * (1. + extra * 0.05),
            vertices_max: vertices,
            gpu_memory_mb_max: memory,
        }
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Thresholds {
    pub fps_p1_min: f64,
    pub max_frame_ms: f64,
    pub draw_calls_max: f64,
    pub vertices_max: f64,
    pub gpu_memory_mb_max: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuntimeMetadata {
    pub workers: usize,
    pub mesh_budget_mb: u64,
    pub validation: bool,
    pub water: bool,
    pub caves: bool,
    pub decorations: bool,
    /// Resolved preferences are supplied by the game. The harness can
    /// compare them without importing the UI or native platform crates.
    pub settings: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuildMetadata {
    pub mode: String,
    pub world: String,
    pub timing_limits_enforced: bool,
    pub sampled_scene: String,
    pub headless: bool,
    pub resolution: [u32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opt_level: Option<String>,
    /// Historical schema-4 artifacts predate explicit runtime settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeMetadata>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Provenance {
    pub gpu_adapter: String,
    pub gpu_driver: String,
    pub runner: String,
    /// Kept for schema-v4 consumers that require this key on every artifact.
    pub zig_toolchain: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rust_toolchain: String,
}

impl Provenance {
    fn from_environment() -> Self {
        let label = |name| {
            env::var(name)
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "unknown".into())
        };
        Self {
            gpu_adapter: label("ZIGCRAFT_BENCHMARK_GPU_ADAPTER"),
            gpu_driver: label("ZIGCRAFT_BENCHMARK_GPU_DRIVER"),
            runner: label("ZIGCRAFT_BENCHMARK_RUNNER"),
            zig_toolchain: "unknown".into(),
            rust_toolchain: env!("ZC_RUST_TOOLCHAIN").to_owned(),
        }
    }
}

fn flag(name: &str) -> bool {
    env::var(name)
        .is_ok_and(|v| !matches!(v.to_ascii_lowercase().as_str(), "" | "0" | "off" | "false"))
}

#[derive(Clone, Debug)]
pub struct Config {
    pub preset: Preset,
    pub scenario: Scenario,
    pub render_distance: i32,
    pub duration_s: f32,
    pub world_seed: u64,
    pub build: BuildMetadata,
    pub provenance: Provenance,
    pub evidence_mode: bool,
}

impl Config {
    pub fn new(
        preset: &str,
        scenario: &str,
        render_distance: i32,
        duration_s: f32,
        world: &str,
        resolution: [u32; 2],
    ) -> Result<Self> {
        ensure!(
            duration_s.is_finite() && duration_s > 0.,
            "benchmark duration must be positive and finite"
        );
        ensure!(
            render_distance > 0,
            "benchmark render distance must be positive"
        );
        ensure!(
            !resolution.contains(&0),
            "benchmark resolution must have two positive dimensions"
        );
        ensure!(!world.trim().is_empty(), "benchmark world is required");
        Ok(Self {
            preset: Preset::parse(preset)?,
            scenario: Scenario::parse(scenario)?,
            render_distance,
            duration_s,
            world_seed: BENCHMARK_WORLD_SEED,
            build: BuildMetadata {
                mode: env!("ZC_BUILD_MODE").into(),
                world: world.into(),
                opt_level: Some(env!("ZC_OPT_LEVEL").into()),
                runtime: None,
                timing_limits_enforced: !flag("ZIGCRAFT_BENCHMARK_REPORT_ONLY_TIMING"),
                sampled_scene: "world".into(),
                headless: true,
                resolution,
            },
            provenance: Provenance::from_environment(),
            evidence_mode: flag("ZIGCRAFT_BENCHMARK_EVIDENCE"),
        })
    }
}
