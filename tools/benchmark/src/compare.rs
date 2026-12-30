//! Compatibility checks are independent of performance thresholds.
use crate::{
    FRAME_METHOD, Preset, Scenario,
    artifact::{
        compiler, known, number, require_complete_gpu, string, validate_baseline, validate_result,
    },
};
use anyhow::{Result, ensure};
use serde_json::Value;

#[derive(Debug, Default, Clone, Copy)]
pub struct Selection {
    pub preset: Option<Preset>,
    pub scenario: Option<Scenario>,
    /// Allow a Zig artifact and an equivalently optimized Rust artifact.
    pub cross_language: bool,
    pub require_complete_gpu: bool,
}

fn check_build(reference: &Value, candidate: &Value, cross_language: bool) -> Result<()> {
    let (old_language, old) = compiler(reference)?;
    let (new_language, new) = compiler(candidate)?;
    if !cross_language {
        ensure!(
            old_language == new_language && old == new,
            "benchmark compiler provenance differs ({old} vs {new})"
        );
        ensure!(
            reference["build"]["mode"] == candidate["build"]["mode"]
                && reference["build"]["opt_level"] == candidate["build"]["opt_level"],
            "benchmark build modes or optimization levels differ"
        );
        ensure!(
            reference["build"]["runtime"] == candidate["build"]["runtime"],
            "benchmark runtime settings differ (worker count, mesh capacity, validation, generation or graphics options)"
        );
        return Ok(());
    }
    ensure!(
        old_language != new_language && known(old) && known(new),
        "--cross-language needs one identified Zig build and one identified Rust build"
    );
    let (zig, rust) = if old_language == "Zig" {
        (reference, candidate)
    } else {
        (candidate, reference)
    };
    let modes = (string(zig, "/build/mode")?, string(rust, "/build/mode")?);
    let level = rust.pointer("/build/opt_level").and_then(Value::as_str);
    ensure!(
        matches!(
            (modes, level),
            (("ReleaseFast", "release"), None | Some("3")) | (("Debug", "debug"), None | Some("0"))
        ),
        "non-equivalent Zig and Rust optimization settings ({modes:?}, Rust opt-level {level:?})"
    );
    ensure!(
        zig["build"]["sampled_scene"] == "world" && rust["build"]["sampled_scene"] == "world",
        "cross-language comparison requires explicit world scene metadata"
    );
    require_complete_gpu(zig)?;
    require_complete_gpu(rust)
}

impl Selection {
    /// Accept a single reference or an assembled baseline. The candidate
    /// determines the matrix cell unless the caller also supplies filters.
    pub fn compatible<'a>(&self, baseline: &'a Value, result: &Value) -> Result<&'a Value> {
        validate_result(result)?;
        let preset = string(result, "/preset")?;
        let scenario = string(result, "/scenario")?;
        ensure!(
            self.preset.is_none_or(|p| p.name() == preset)
                && self.scenario.is_none_or(|s| s.name() == scenario),
            "result does not match the requested preset and scenario"
        );
        let reference = if baseline["artifact_type"] == "benchmark-baseline" {
            validate_baseline(baseline)?;
            let expected = &baseline["results"][preset][scenario];
            ensure!(
                !expected.is_null(),
                "no baseline result for {preset}/{scenario}"
            );
            expected
        } else {
            baseline
        };
        validate_result(reference)?;
        for path in [
            "/preset",
            "/scenario",
            "/world_seed",
            "/render_distance",
            "/build/world",
            "/build/headless",
            "/build/resolution",
            "/build/sampled_scene",
            "/provenance/gpu_adapter",
            "/provenance/gpu_driver",
            "/provenance/runner",
        ] {
            ensure!(
                reference.pointer(path) == result.pointer(path),
                "benchmark provenance differs at {path}"
            );
        }
        ensure!(
            number(reference, "/duration_s")? == number(result, "/duration_s")?,
            "benchmark durations differ"
        );
        check_build(reference, result, self.cross_language)?;
        if self.require_complete_gpu {
            require_complete_gpu(reference)?;
            require_complete_gpu(result)?;
        }
        Ok(reference)
    }

    pub fn compare(&self, baseline: &Value, result: &Value) -> Result<Comparison> {
        let reference = self.compatible(baseline, result)?;
        let mut measurements = Vec::new();
        let mut skipped = Vec::new();
        let mut measure = |name, path, direction| -> Result<()> {
            let before = number(reference, path)?;
            let after = number(result, path)?;
            let percent = if before == 0. {
                if after == 0. { 0. } else { 100. }
            } else {
                (after - before) / before * 100.
            };
            ensure!(percent.is_finite(), "change for {name} is out of range");
            measurements.push(Change {
                name,
                before,
                after,
                percent,
                regression: percent * direction,
            });
            Ok(())
        };
        measure("Draw calls avg", "/draw_calls_avg", 1.)?;
        if reference["frame_time_method"] == FRAME_METHOD
            && result["frame_time_method"] == FRAME_METHOD
        {
            measure("FPS avg", "/fps/avg", 0.)?;
            measure("FPS p1", "/fps/p1", -1.)?;
            measure("Frame ms p99", "/frame_ms/p99", 0.)?;
        } else {
            skipped.push("FPS requires two uncapped wall-clock results");
        }
        if require_complete_gpu(reference).is_ok() && require_complete_gpu(result).is_ok() {
            measure("GPU total avg", "/gpu_ms/total/avg", 1.)?;
        } else {
            skipped.push(
                "GPU total requires matched timestamps on every measured submission in both runs",
            );
        }
        Ok(Comparison {
            measurements,
            skipped,
        })
    }
}

#[derive(Debug)]
pub struct Change {
    pub name: &'static str,
    pub before: f64,
    pub after: f64,
    pub percent: f64,
    /// Positive values indicate a regression in a guarded metric. FPS
    /// average and p99 frame time are reported for context.
    pub regression: f64,
}

#[derive(Debug)]
pub struct Comparison {
    pub measurements: Vec<Change>,
    pub skipped: Vec<&'static str>,
}

impl Comparison {
    pub fn exceeds(&self, threshold: f64) -> bool {
        self.measurements.iter().any(|v| v.regression >= threshold)
    }
}
