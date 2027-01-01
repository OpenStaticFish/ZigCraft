//! Local developer workflows. All child game processes have a hard deadline.
#![forbid(unsafe_code)]
mod assets;
mod benchmark;
mod binary;
mod check;
mod doctor;
mod fuzz;
mod graphics;
mod images;
mod package;
mod report;
mod soak;
mod trace;
use anyhow::{Context, Result, ensure};
use binary::{build_game, game};
use clap::{Parser, Subcommand, ValueEnum};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use zc_benchmark::cli::{self, ArtifactCommand, Compare, Workload};

#[derive(Parser)]
struct Args {
    #[command(subcommand)]
    command: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Run bounded Vulkan, menu and presentation checks with temporary game data.
    Graphics(graphics::Args),
    /// Assemble and verify a local development package with the native runtime.
    Package(package::Args),
    /// Verify crate dependencies, formatting, lints, tests and fuzz cases locally.
    Check(check::Args),
    /// Report tracked text files and line counts by language.
    Report {
        #[arg(long, default_value = "CODEBASE_REPORT.md")]
        output: PathBuf,
    },
    /// Check local build tools, native dependencies and runtime support.
    Doctor(doctor::Args),
    /// Process texture packs and check asset budgets.
    Assets(assets::Args),
    /// Exercise bounded, reproducible mutations of CPU fixtures.
    Fuzz(fuzz::Args),
    /// Traverse, edit, evict and reopen temporary saved worlds on the CPU.
    Soak(soak::Args),
    /// Run one bounded release benchmark with isolated game data.
    Benchmark(Workload),
    /// Run the release benchmark with a per-submission CSV timeline.
    Profile(Workload),
    /// Check a result against its CSV trace and summarize the slowest frames.
    Trace { result: PathBuf, timeline: PathBuf },
    /// Run presets and scenarios sequentially and verify every result.
    Matrix(benchmark::Matrix),
    /// Assemble, validate or compare schema-4 benchmark artifacts.
    #[command(subcommand)]
    Baseline(ArtifactCommand),
    /// Compare two benchmark files. Use --cross-language for the original schema.
    Compare(Compare),
    /// Render the generation report or export a climate grid.
    Worldgen {
        #[arg(value_enum)]
        tool: GeneratorTool,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Check or intentionally update the size baseline for shipped SPIR-V.
    Shaders {
        #[arg(value_enum, default_value = "check")]
        action: ShaderAction,
    },
    /// Compare two sRGB captures and optionally write a magnified difference.
    Diff {
        expected: PathBuf,
        actual: PathBuf,
        #[arg(long)]
        image: Option<PathBuf>,
    },
    /// Take a screenshot or the full lighting comparison matrix.
    Capture {
        #[arg(long, default_value = "screenshots/craftination.png")]
        output: PathBuf,
        #[arg(long,value_parser=["lighting"])]
        matrix: Option<String>,
        #[arg(long)]
        reference: Option<PathBuf>,
        #[arg(long)]
        release: bool,
        #[arg(long)]
        validation: bool,
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Reproduce a real saved edit, close, reopen, and compare the pixels.
    Replay {
        #[arg(long, default_value = "screenshots/saved-edit")]
        output: PathBuf,
        #[arg(long)]
        validation: bool,
        #[arg(long)]
        release: bool,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum GeneratorTool {
    Report,
    Climate,
}
#[derive(Clone, Copy, ValueEnum)]
enum ShaderAction {
    Check,
    Update,
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("start {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} failed ({status})");
    Ok(())
}

fn offscreen(app: &Path, root: &Path, validate: bool) -> Command {
    offscreen_with_timeout(app, root, validate, "180s")
}

fn offscreen_with_timeout(app: &Path, root: &Path, validate: bool, timeout: &str) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.args(["-k", "10s", timeout])
        .arg(app)
        .args(["--skip-present", "--defaults", "--data-dir"])
        .arg(root)
        .env_remove("ZIGCRAFT_SAVE_DIR")
        .env_remove("ZIGCRAFT_SMOKE_FRAMES")
        .env_remove("ZIGCRAFT_UI")
        .env("VK_LAYER_VALIDATE_SYNC", "1")
        .env("SDL_AUDIO_DRIVER", "dummy");
    if validate {
        cmd.arg("--validation");
    }
    cmd
}

fn saved_edit(app: &Path, output: &Path, validate: bool) -> Result<()> {
    let data = tempfile::tempdir()?;
    fs::create_dir_all(output)?;
    for (world, file) in [
        ("flat", "saved-edit"),
        ("flat", "reopen-edit"),
        ("continents", "saved-tall"),
        ("continents", "reopen-tall"),
    ] {
        run(offscreen(app, data.path(), validate)
            .args([
                "--auto-world",
                world,
                "--auto-preset",
                "low",
                "--width",
                "960",
                "--height",
                "540",
                "--render-distance",
                "2",
                "--save-dir",
            ])
            .arg(data.path().join(world))
            .arg("--replay-output")
            .arg(output)
            .arg("--replay")
            .arg(format!("tests/replays/{file}.json")))?;
    }
    for (a, b, same) in [
        ("original", "broken", false),
        ("broken", "placed", false),
        ("placed", "reopened", true),
        ("tall-empty", "tall-top", false),
        ("tall-top", "tall-return", true),
        ("tall-deep", "tall-deep-return", true),
    ] {
        let diff = images::compare(
            &output.join(format!("{a}.png")),
            &output.join(format!("{b}.png")),
            None,
        )?;
        ensure!(
            if same {
                diff.differing_pixels == 0
            } else {
                diff.over_threshold > 0
            },
            "unexpected pixel result for {a} and {b}: {diff:?}"
        );
    }
    println!(
        "Both neighboring meshes changed and the saved block rendered identically in a fresh process"
    );
    Ok(())
}

fn lighting(
    app: &Path,
    out: &Path,
    reference: Option<&Path>,
    validate: bool,
    args: &[String],
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::create_dir_all(out)?;
    let mut results = std::collections::BTreeMap::new();
    let mut failed = 0;
    for scene in zc_game::scenes::LIGHTING_SCENES {
        for channel in [0, 1, 2, 3, 9, 12, 13] {
            let name = format!("{scene}-{channel}");
            let path = out.join(format!("{name}.png"));
            run(offscreen(app, dir.path(), validate)
                .args([
                    "--scene",
                    scene,
                    "--screenshot-frame",
                    "60",
                    "--debug-shader",
                ])
                .arg(channel.to_string())
                .arg("--screenshot-path")
                .arg(&path)
                .args(args))?;
            ensure!(path.is_file(), "missing {name} capture");
            if let Some(reference) = reference {
                let expected = reference.join(format!("{name}.png"));
                let diff = images::compare(
                    &expected,
                    &path,
                    Some(&out.join(format!("{name}-diff.png"))),
                )?;
                println!("{name}   {diff:?}");
                if !diff.passed {
                    failed += 1;
                }
                results.insert(name, diff);
            }
        }
    }
    if reference.is_some() {
        fs::write(
            out.join("comparison.json"),
            serde_json::to_vec_pretty(&results)?,
        )?;
        ensure!(
            failed == 0,
            "{failed} lighting comparisons failed, see {}",
            out.join("comparison.json").display()
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    match Args::parse().command {
        Task::Graphics(args) => graphics::run(args),
        Task::Package(args) => package::run(args),
        Task::Check(args) => check::run(args),
        Task::Report { output } => report::run(&output),
        Task::Doctor(args) => doctor::run(args),
        Task::Assets(args) => assets::run(args),
        Task::Fuzz(args) => fuzz::run(args),
        Task::Soak(args) => soak::run(args),
        Task::Benchmark(args) => benchmark::single(args, false),
        Task::Profile(args) => benchmark::single(args, true),
        Task::Trace { result, timeline } => trace::run(&result, &timeline),
        Task::Matrix(args) => benchmark::matrix(args),
        Task::Baseline(args) => cli::run(args),
        Task::Compare(args) => cli::run(ArtifactCommand::Compare(args)),
        Task::Worldgen { tool, args } => {
            let bin = match tool {
                GeneratorTool::Report => "worldgen-report",
                GeneratorTool::Climate => "worldgen-climate-snapshot",
            };
            run(Command::new(env!("CARGO"))
                .args([
                    "run",
                    "--locked",
                    "--package",
                    "zc-worldgen",
                    "--bin",
                    bin,
                    "--",
                ])
                .args(args))
        }
        Task::Shaders { action } => run(Command::new(env!("CARGO")).args([
            "run",
            "--locked",
            "-p",
            "zc-shaders",
            "--example",
            "size-budget",
            "--",
            match action {
                ShaderAction::Check => "check",
                ShaderAction::Update => "update",
            },
        ])),
        Task::Diff {
            expected,
            actual,
            image,
        } => {
            let diff = images::compare(&expected, &actual, image.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&diff)?);
            ensure!(diff.passed, "lighting tolerance exceeded");
            Ok(())
        }
        Task::Replay {
            output,
            validation,
            release,
        } => saved_edit(&game(release)?, &output, validation),
        Task::Capture {
            output,
            matrix,
            reference,
            validation,
            release,
            args,
        } => {
            let app = game(release)?;
            if matrix.is_some() {
                let out = if output == Path::new("screenshots/craftination.png") {
                    Path::new("screenshots/lighting")
                } else {
                    output.as_path()
                };
                return lighting(&app, out, reference.as_deref(), validation, &args);
            }
            let dir = tempfile::tempdir()?;
            run(offscreen(&app, dir.path(), validation)
                .arg("--screenshot-path")
                .arg(output)
                .args(args))
        }
    }
}
