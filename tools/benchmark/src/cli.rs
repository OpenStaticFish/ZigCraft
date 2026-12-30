//! Shared arguments for the game, the standalone comparator and Cargo workflows.
use crate::{
    Preset, Scenario,
    artifact::{assemble, load, require_complete_gpu, validate_baseline, validate_result},
    compare::Selection,
};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum ArtifactCommand {
    /// Assemble a low, medium and high matrix for all four scenarios.
    Assemble {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        overwrite: bool,
        #[arg(long)]
        require_complete_gpu: bool,
        #[arg(required=true,num_args=1..)]
        inputs: Vec<PathBuf>,
    },
    /// Check a complete baseline matrix.
    Validate { path: PathBuf },
    /// Check one result and its warmup and completion evidence.
    ValidateResult {
        path: PathBuf,
        #[arg(long)]
        require_complete_gpu: bool,
    },
    /// Check workload, scene, build and hardware compatibility.
    Compatibility(Pair),
    /// Compare with a complete baseline matrix or one previous result.
    Compare(Compare),
    /// Check the validator with one valid and one invalid in-memory artifact.
    SelfTest,
}

#[derive(Args)]
pub struct Compare {
    #[command(flatten)]
    pair: Pair,
    /// Warn at this regression percentage.
    #[arg(long, default_value_t = 5.)]
    warn: f64,
    /// Exit with a failure at this regression percentage.
    #[arg(long, default_value_t = 10.)]
    fail: f64,
}

#[derive(Args)]
pub struct Pair {
    baseline: PathBuf,
    result: PathBuf,
    #[arg(long, value_enum)]
    preset: Option<Preset>,
    #[arg(long, value_enum)]
    scenario: Option<Scenario>,
    /// Compare equivalent Zig and Rust profiles with full GPU coverage.
    #[arg(long)]
    cross_language: bool,
    #[arg(long)]
    require_complete_gpu: bool,
}

impl Pair {
    fn selection(&self) -> Selection {
        Selection {
            preset: self.preset,
            scenario: self.scenario,
            cross_language: self.cross_language,
            require_complete_gpu: self.require_complete_gpu,
        }
    }
}

fn self_test() -> Result<()> {
    let mut artifact = serde_json::json!({
        "schema_version":4,"artifact_type":"benchmark-result","preset":"low","scenario":"stationary",
        "world_seed":12345,"render_distance":6,"frames":2,"duration_s":1.,
        "fps":{"avg":60.,"p1":58.},"frame_ms":{"avg":16.,"p99":18.},"gpu_ms":{"total":{"avg":8.}},
        "draw_calls_avg":4.,"vertices_avg":12.,"chunks_rendered_avg":1.,"gpu_memory_mb_max":64.,
        "build":{"mode":"ReleaseFast","world":"normal","headless":true,"resolution":[1920,1080]},
        "provenance":{"gpu_adapter":"test","gpu_driver":"test","runner":"test","zig_toolchain":"test"},
        "completion":{"scenario_completed":true,"sampled_duration_s":1.,"requested_duration_s":1.,"sampled_frame_count":2,"warmup_ready":true,"warmup_timed_out":false}
    });
    validate_result(&artifact)?;
    artifact["fps"]["avg"] = serde_json::Value::Null;
    ensure!(
        validate_result(&artifact).is_err(),
        "validator accepted an unavailable FPS value"
    );
    Ok(())
}

pub fn run(command: ArtifactCommand) -> Result<()> {
    match command {
        ArtifactCommand::Assemble {
            output,
            overwrite,
            require_complete_gpu,
            inputs,
        } => assemble(&inputs, &output, overwrite, require_complete_gpu)?,
        ArtifactCommand::Validate { path } => validate_baseline(&load(&path)?)
            .with_context(|| format!("validate {}", path.display()))?,
        ArtifactCommand::ValidateResult {
            path,
            require_complete_gpu: complete,
        } => {
            let value = load(&path)?;
            validate_result(&value).with_context(|| format!("validate {}", path.display()))?;
            if complete {
                require_complete_gpu(&value)?;
            }
        }
        ArtifactCommand::Compatibility(pair) => {
            pair.selection()
                .compatible(&load(&pair.baseline)?, &load(&pair.result)?)?;
        }
        ArtifactCommand::Compare(Compare { pair, warn, fail }) => {
            ensure!(
                warn.is_finite() && fail.is_finite() && warn > 0. && warn <= fail,
                "expected 0 < warning threshold <= failure threshold"
            );
            let changes = pair
                .selection()
                .compare(&load(&pair.baseline)?, &load(&pair.result)?)?;
            for change in &changes.measurements {
                println!(
                    "{}  {:.4} → {:.4} ({:+.2}%)",
                    change.name, change.before, change.after, change.percent
                );
                if change.regression >= warn {
                    eprintln!(
                        "Warning — {} regressed by {:.4}%",
                        change.name, change.regression
                    );
                }
            }
            for message in &changes.skipped {
                eprintln!("Skipped — {message}");
            }
            ensure!(
                !changes.exceeds(fail),
                "benchmark regression reached the {fail:.2}% failure threshold"
            );
        }
        ArtifactCommand::SelfTest => self_test()?,
    }
    Ok(())
}

#[derive(Args, Debug, Clone)]
pub struct Workload {
    #[arg(long, alias = "benchmark-preset", value_enum, default_value = "medium")]
    pub preset: Preset,
    #[arg(
        long,
        alias = "benchmark-scenario",
        value_enum,
        default_value = "traversal"
    )]
    pub scenario: Scenario,
    #[arg(long, alias = "benchmark-duration", default_value_t = 60.)]
    pub duration: f32,
    #[arg(
        long,
        alias = "benchmark-output",
        default_value = "benchmark-results/result.json"
    )]
    pub output: PathBuf,
    #[arg(long, alias = "benchmark-render-distance")]
    pub render_distance: Option<i32>,
    #[arg(long, alias = "benchmark-world", default_value = "normal")]
    pub world: String,
    #[arg(long, default_value_t = 1920)]
    pub width: u32,
    #[arg(long, default_value_t = 1080)]
    pub height: u32,
    #[arg(long,default_value_t=crate::BENCHMARK_WORLD_SEED)]
    pub seed: u64,
    #[arg(long)]
    pub report_only_timing: bool,
    #[arg(long)]
    pub evidence: bool,
    /// Optional per-frame CPU times and matched GPU timestamps in CSV.
    #[arg(long)]
    pub trace: Option<PathBuf>,
    /// Export per-frame Perfetto and Craftination Tracy-frame interchange files.
    #[arg(long)]
    pub profile_dir: Option<PathBuf>,
}

impl Workload {
    pub fn validate_outputs(&self) -> Result<()> {
        ensure!(
            self.trace.as_ref() != Some(&self.output),
            "trace and result paths must differ"
        );
        if let Some(dir) = &self.profile_dir {
            for name in ["perfetto-trace.json", "tracy-frame.json"] {
                let path = dir.join(name);
                ensure!(
                    path != self.output && Some(&path) != self.trace.as_ref(),
                    "profiling output paths overlap"
                );
            }
        }
        Ok(())
    }
}
