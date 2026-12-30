//! Validate the shared subset of schema 4 before comparing or assembling.
//! Keep the original JSON objects to preserve older and additional fields.
use crate::{BENCHMARK_SCHEMA_VERSION, GPU_METHOD, Preset, Scenario};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};

pub fn load(path: &Path) -> Result<Value> {
    let file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("read JSON from {}", path.display()))
}

pub(crate) fn string<'a>(value: &'a Value, path: &str) -> Result<&'a str> {
    value
        .pointer(path)
        .and_then(Value::as_str)
        .with_context(|| format!("expected string at {path}"))
}
pub(crate) fn number(value: &Value, path: &str) -> Result<f64> {
    let n = value
        .pointer(path)
        .and_then(Value::as_f64)
        .with_context(|| format!("expected a number at {path}"))?;
    ensure!(
        n.is_finite() && n >= 0.,
        "expected a finite non-negative value at {path}"
    );
    Ok(n)
}
fn integer(value: &Value, path: &str) -> Result<u64> {
    value
        .pointer(path)
        .and_then(Value::as_u64)
        .with_context(|| format!("expected a non-negative integer at {path}"))
}
fn header(value: &Value, kind: &str) -> Result<()> {
    ensure!(
        value["schema_version"] == BENCHMARK_SCHEMA_VERSION && value["artifact_type"] == kind,
        "requires schema-{BENCHMARK_SCHEMA_VERSION} {kind}"
    );
    Ok(())
}
pub(crate) fn known(s: &str) -> bool {
    !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("unknown")
}
pub(crate) fn compiler(value: &Value) -> Result<(&'static str, &str)> {
    if let Some(tool) = value.pointer("/provenance/rust_toolchain") {
        let rust = tool
            .as_str()
            .context("expected string at /provenance/rust_toolchain")?;
        if known(rust) {
            return Ok(("Rust", rust));
        }
    }
    Ok(("Zig", string(value, "/provenance/zig_toolchain")?))
}

pub fn require_complete_gpu(value: &Value) -> Result<()> {
    ensure!(
        string(value, "/gpu_ms/total_method")? == GPU_METHOD
            && integer(value, "/gpu_ms/completed_samples")? == integer(value, "/frames")?
            && number(value, "/gpu_ms/total/avg")? > 0.,
        "requires {GPU_METHOD} for every measured frame"
    );
    Ok(())
}

/// Validate pre-migration results too. Older artifacts did not carry all the
/// modern CPU phase and GPU pass counters. Unmeasured GPU work is excluded
/// from comparisons and cannot be published as a complete baseline.
pub fn validate_result(v: &Value) -> Result<()> {
    header(v, "benchmark-result")?;
    let preset = string(v, "/preset")?;
    ensure!(
        Preset::parse(preset)?.name() == preset,
        "invalid preset {preset}"
    );
    Scenario::parse(string(v, "/scenario")?)?;
    integer(v, "/world_seed")?;
    ensure!(
        integer(v, "/render_distance")? > 0,
        "invalid render distance"
    );
    let frames = integer(v, "/frames")?;
    let duration = number(v, "/duration_s")?;
    ensure!(frames > 0 && duration > 0., "no sampled frames or duration");
    for path in [
        "/fps/avg",
        "/fps/p1",
        "/frame_ms/avg",
        "/frame_ms/p99",
        "/gpu_ms/total/avg",
        "/draw_calls_avg",
        "/vertices_avg",
        "/chunks_rendered_avg",
        "/gpu_memory_mb_max",
    ] {
        number(v, path)?;
    }
    ensure!(
        number(v, "/fps/avg")? > 0. && number(v, "/frame_ms/avg")? > 0.,
        "invalid CPU frame timing"
    );
    ensure!(
        number(v, "/vertices_avg")? > 0. && number(v, "/chunks_rendered_avg")? > 0.,
        "no world geometry sampled"
    );
    let method = v.pointer("/gpu_ms/total_method").and_then(Value::as_str);
    if matches!(method, Some(GPU_METHOD | "frame-timestamps"))
        || v["gpu_ms"].get("completed_samples").is_some()
    {
        let n = integer(v, "/gpu_ms/completed_samples")?;
        ensure!(n <= frames, "more retired GPU samples than measured frames");
        ensure!(
            n == 0 || number(v, "/gpu_ms/total/avg")? > 0.,
            "empty GPU measurements"
        );
    }
    let completion = &v["completion"];
    ensure!(
        completion["scenario_completed"] == true
            && completion["warmup_ready"] == true
            && completion["warmup_timed_out"] == false,
        "incomplete warmup or scenario"
    );
    let requested = number(completion, "/requested_duration_s")?;
    ensure!(
        requested > 0.
            && number(completion, "/sampled_duration_s")? >= requested
            && integer(completion, "/sampled_frame_count")? == frames
            && (duration - requested).abs() <= f64::from(f32::EPSILON) * requested,
        "completion evidence does not match sample counts or duration"
    );
    string(v, "/build/mode")?;
    string(v, "/build/world")?;
    let evidence = completion["evidence_mode"] == true;
    for path in [
        "/provenance/gpu_adapter",
        "/provenance/gpu_driver",
        "/provenance/runner",
    ] {
        let label = string(v, path)?;
        ensure!(!evidence || known(label), "evidence missing {path}");
    }
    let (_, version) = compiler(v)?;
    let build = &v["build"];
    if let Some(runtime) = build.get("runtime") {
        let runtime: crate::RuntimeMetadata =
            serde_json::from_value(runtime.clone()).context("invalid build.runtime metadata")?;
        ensure!(
            (1..=32).contains(&runtime.workers)
                && runtime.mesh_budget_mb > 0
                && runtime.settings.is_object(),
            "invalid benchmark runtime settings"
        );
    }
    ensure!(
        build["fixture"].is_null() || build["fixture"] == "",
        "benchmark fixture metadata is no longer supported"
    );
    ensure!(
        build["headless"] == true,
        "benchmark result must be headless"
    );
    ensure!(
        build.get("sampled_scene").is_none() || build["sampled_scene"] == "world",
        "expected the ordinary world scene"
    );
    let dimensions = build["resolution"]
        .as_array()
        .context("build.resolution missing")?;
    ensure!(
        dimensions.len() == 2 && dimensions.iter().all(|v| v.as_u64().is_some_and(|n| n > 0)),
        "expected two positive resolution dimensions"
    );
    if evidence {
        ensure!(
            known(version) && build["sampled_scene"] == "world",
            "missing benchmark provenance or world scene"
        );
        require_complete_gpu(v)?;
    }
    Ok(())
}

pub fn validate_baseline(v: &Value) -> Result<()> {
    header(v, "benchmark-baseline")?;
    let results = v["results"]
        .as_object()
        .context("baseline results must be an object")?;
    for preset in Preset::BASELINE {
        for scenario in Scenario::ALL {
            let row = results
                .get(preset.name())
                .and_then(|p| p.get(scenario.name()))
                .with_context(|| format!("missing benchmark result {preset}/{scenario}"))?;
            validate_result(row)
                .with_context(|| format!("invalid benchmark result {preset}/{scenario}"))?;
            ensure!(
                row["preset"] == preset.name() && row["scenario"] == scenario.name(),
                "incorrect label for {preset}/{scenario}"
            );
        }
    }
    Ok(())
}

/// Assemble the low, medium and high matrices. Every input is validated
/// before opening the output. Optional higher presets remain standalone.
pub fn assemble(
    paths: &[PathBuf],
    output: &Path,
    overwrite: bool,
    complete_gpu: bool,
) -> Result<()> {
    let mut value = json!({
        "schema_version":BENCHMARK_SCHEMA_VERSION,
        "artifact_type":"benchmark-baseline",
        "results":{},
    });
    for path in paths {
        let result = load(path)?;
        validate_result(&result).with_context(|| format!("validate {}", path.display()))?;
        let preset = Preset::parse(string(&result, "/preset")?)?;
        if !Preset::BASELINE.contains(&preset) {
            continue;
        }
        let scenario = Scenario::parse(string(&result, "/scenario")?)?;
        if complete_gpu {
            require_complete_gpu(&result)
                .with_context(|| format!("incomplete GPU coverage in {}", path.display()))?;
        }
        let slot = &mut value["results"][preset.name()][scenario.name()];
        ensure!(
            slot.is_null(),
            "duplicate result for {preset}/{scenario} in {}",
            path.display()
        );
        *slot = result;
    }
    validate_baseline(&value)?;
    if let Some(directory) = output.parent() {
        fs::create_dir_all(directory)?;
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .create_new(!overwrite)
        .truncate(overwrite)
        .open(output)
        .with_context(|| {
            format!(
                "create {} (pass --overwrite to replace an existing matrix)",
                output.display()
            )
        })?;
    let mut out = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut out, &value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}
