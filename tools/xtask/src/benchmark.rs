//! A single optimized game binary runs all requested workloads. A new process
//! and data directory per cell isolate GPU state, logging and user settings.
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use zc_benchmark::{
    BENCHMARK_WORLD_SEED, Preset, Scenario,
    artifact::{load, require_complete_gpu, validate_result},
    cli::Workload,
};

#[derive(clap::Args)]
pub struct Matrix {
    #[arg(long, value_enum, value_delimiter = ',', default_values_t = Preset::BASELINE)]
    presets: Vec<Preset>,
    #[arg(long, value_enum, value_delimiter = ',', default_values_t = Scenario::ALL)]
    scenarios: Vec<Scenario>,
    #[arg(long, default_value_t = 60.)]
    duration: f32,
    #[arg(long, alias = "benchmark-world", default_value = "normal")]
    world: String,
    #[arg(long, default_value_t = BENCHMARK_WORLD_SEED)]
    seed: u64,
    #[arg(long, default_value_t = 1920)]
    width: u32,
    #[arg(long, default_value_t = 1080)]
    height: u32,
    #[arg(long, default_value = "benchmark-results")]
    output_dir: PathBuf,
    /// Seconds per workload, including startup and warmup.
    #[arg(long, alias = "per-preset-timeout")]
    timeout: Option<u32>,
    /// Replace only the requested combinations in the output directory.
    #[arg(long)]
    overwrite: bool,
    /// Collect every result and fail at the end if any run failed.
    #[arg(long)]
    keep_going: bool,
    /// Write a CSV trace alongside every result.
    #[arg(long)]
    trace: bool,
    /// Keep resource limits enforced and report timing violations separately.
    #[arg(long)]
    report_only_timing: bool,
}

fn timeout(duration: f32, requested: Option<u32>) -> Result<u32> {
    ensure!(
        duration.is_finite() && duration > 0. && duration <= 86400.,
        "invalid benchmark duration"
    );
    let seconds = requested.unwrap_or(duration.ceil() as u32 + 150);
    ensure!(
        seconds as f32 > duration,
        "timeout must leave time for startup and warmup"
    );
    Ok(seconds)
}

fn command(app: &Path, data: &Path, workload: &Workload, seconds: u32) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.args(["-k", "10s"])
        .arg(format!("{seconds}s"))
        .arg(app)
        .arg("--data-dir")
        .arg(data)
        .arg("benchmark")
        .arg("--preset")
        .arg(workload.preset.name())
        .arg("--scenario")
        .arg(workload.scenario.name())
        .arg("--world")
        .arg(&workload.world)
        .arg("--seed")
        .arg(workload.seed.to_string())
        .arg("--duration")
        .arg(workload.duration.to_string())
        .arg("--width")
        .arg(workload.width.to_string())
        .arg("--height")
        .arg(workload.height.to_string())
        .arg("--output")
        .arg(&workload.output)
        .env_remove("ZIGCRAFT_SAVE_DIR")
        .env_remove("ZIGCRAFT_SMOKE_FRAMES")
        .env_remove("ZIGCRAFT_UI");
    if env::var_os("ZIGCRAFT_BENCHMARK_RUNNER").is_none() {
        cmd.env(
            "ZIGCRAFT_BENCHMARK_RUNNER",
            format!("local-{}-{}", env::consts::OS, env::consts::ARCH),
        );
    }
    if let Some(d) = workload.render_distance {
        cmd.arg("--render-distance").arg(d.to_string());
    }
    if workload.report_only_timing {
        cmd.arg("--report-only-timing");
    }
    if workload.evidence {
        cmd.arg("--evidence");
    }
    if let Some(dir) = &workload.profile_dir {
        cmd.arg("--profile-dir").arg(dir);
    }
    if let Some(trace) = &workload.trace {
        cmd.arg("--trace").arg(trace);
    }
    cmd
}

fn measure(app: &Path, workload: &Workload, seconds: u32) -> Result<()> {
    let data = tempfile::tempdir()?;
    super::run(&mut command(app, data.path(), workload, seconds))?;
    let result = load(&workload.output)?;
    validate_result(&result)?;
    if workload.evidence {
        require_complete_gpu(&result)?;
    }
    ensure!(
        result["preset"] == workload.preset.name()
            && result["scenario"] == workload.scenario.name()
            && result["world_seed"] == workload.seed
            && result["build"]["resolution"]
                == serde_json::json!([workload.width, workload.height]),
        "written artifact does not describe the requested workload"
    );
    Ok(())
}

pub fn single(mut args: Workload, profile: bool) -> Result<()> {
    if profile {
        let dir = args
            .profile_dir
            .get_or_insert_with(|| args.output.parent().unwrap_or(Path::new(".")).to_owned());
        args.trace.get_or_insert_with(|| dir.join("trace.csv"));
    }
    args.validate_outputs()?;
    let seconds = timeout(args.duration, None)?;
    measure(&super::game(true)?, &args, seconds)
}

fn files(workload: &Workload) -> impl Iterator<Item = PathBuf> + '_ {
    let mut diagnostic = workload.output.as_os_str().to_owned();
    diagnostic.push(".slo-failure.json");
    [workload.output.clone(), diagnostic.into()]
        .into_iter()
        .chain(workload.trace.iter().cloned())
}

fn plan(args: &Matrix) -> Result<Vec<Workload>> {
    let mut jobs = Vec::<Workload>::new();
    for &preset in &args.presets {
        for &scenario in &args.scenarios {
            let output = args
                .output_dir
                .join(preset.name())
                .join(format!("{scenario}.json"));
            ensure!(
                !jobs.iter().any(|w| w.output == output),
                "duplicate workload {preset}/{scenario}"
            );
            let workload = Workload {
                preset,
                scenario,
                world: args.world.clone(),
                duration: args.duration,
                width: args.width,
                height: args.height,
                seed: args.seed,
                render_distance: None,
                report_only_timing: args.report_only_timing,
                evidence: true,
                profile_dir: None,
                trace: args.trace.then(|| output.with_extension("csv")),
                output,
            };
            // Detect collisions for the entire plan before starting any run.
            for path in files(&workload) {
                ensure!(
                    args.overwrite || !path.try_exists()?,
                    "refusing to overwrite {} (use --overwrite)",
                    path.display()
                );
            }
            jobs.push(workload);
        }
    }
    ensure!(!jobs.is_empty(), "no workloads selected");
    Ok(jobs)
}

fn prepare(workload: &Workload, overwrite: bool) -> Result<()> {
    if overwrite {
        for path in files(workload) {
            match fs::remove_file(&path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
                result => result.with_context(|| format!("replace {}", path.display()))?,
            }
        }
    }
    Ok(())
}

pub fn matrix(args: Matrix) -> Result<()> {
    let seconds = timeout(args.duration, args.timeout)?;
    let jobs = plan(&args)?;
    let app = super::game(true)?;
    let mut failed = vec![];
    for (index, workload) in jobs.iter().enumerate() {
        let id = format!("{}/{}", workload.preset, workload.scenario);
        println!(
            "[{}/{}] {id} → {}",
            index + 1,
            jobs.len(),
            workload.output.display()
        );
        if let Err(err) =
            prepare(workload, args.overwrite).and_then(|()| measure(&app, workload, seconds))
        {
            if !args.keep_going {
                return Err(err.context(id));
            }
            eprintln!("{id} failed — {err:#}");
            failed.push(id);
        }
    }
    ensure!(failed.is_empty(), "failed workloads: {}", failed.join(", "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        matrix: Matrix,
    }

    #[test]
    fn matrix_protects_previous_results_and_failures_before_first_run() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut args = Cli::try_parse_from(["matrix", "--trace"])?.matrix;
        args.output_dir = dir.path().to_owned();
        let jobs = plan(&args)?;
        assert_eq!(jobs.len(), 12);
        let last = &jobs[11];
        let paths: Vec<_> = files(last).collect();
        assert_eq!(paths.len(), 3);
        fs::create_dir_all(paths[0].parent().unwrap())?;
        for path in paths {
            fs::write(&path, "previous")?;
            assert!(plan(&args).is_err());
            assert_eq!(fs::read_to_string(&path)?, "previous");
            args.overwrite = true;
            assert_eq!(plan(&args)?.len(), 12);
            prepare(last, true)?;
            assert!(!path.exists());
            args.overwrite = false;
        }
        Ok(())
    }

    #[test]
    fn matrix_accepts_specific_workloads_and_rejects_duplicates() -> Result<()> {
        let mut args = Cli::try_parse_from([
            "matrix",
            "--presets",
            "ultra,extreme",
            "--scenarios",
            "traversal",
            "--duration",
            "1.5",
            "--per-preset-timeout",
            "5",
            "--overwrite",
        ])?
        .matrix;
        let jobs = plan(&args)?;
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[1].preset, Preset::Extreme);
        assert!(jobs[1].evidence);
        assert_eq!(timeout(args.duration, args.timeout)?, 5);
        assert!(timeout(1., Some(0)).is_err());
        assert!(timeout(f32::NAN, None).is_err());
        args.presets.push(Preset::Ultra);
        assert!(plan(&args).is_err());
        Ok(())
    }
}
