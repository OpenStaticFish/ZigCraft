//! Deterministic camera paths, submission-aware sampling and schema-4
//! comparisons. Timing inputs come from the host's normal rendering path.
#![forbid(unsafe_code)]
pub mod artifact;
pub mod cli;
pub mod compare;
mod config;
mod runner;
pub use runner::{Runner, WorldStats};
mod scenario;
mod schema;

pub use config::{BuildMetadata, Config, Preset, Provenance, RuntimeMetadata, Thresholds};
pub use scenario::{Pose, Scenario};
pub use schema::{
    BenchmarkResults, CompletionEvidence, CpuPhaseMs, GpuPassMs, GpuSummary, QueuePeaks, Summary,
    WorstFrame,
};

pub const BENCHMARK_WORLD_SEED: u64 = 12345;
pub const BENCHMARK_SCHEMA_VERSION: u32 = 4;
pub const GPU_METHOD: &str = "measured-submission-timestamps";
pub const FRAME_METHOD: &str = "uncapped-wall-clock";
