//! Exercise the same schema the original Zig 0.16.0 renderer wrote. Only
//! the comparison tests construct synthetic candidates from the reference.
use serde_json::{Value, json};
use std::{fs, process::Command};
use tempfile::tempdir;
use zc_benchmark::{
    BenchmarkResults, Preset, Scenario,
    artifact::{assemble, load, validate_baseline, validate_result},
    compare::Selection,
};

const ZIG: &str = include_str!("fixtures/zig-low.json");

fn zig() -> Value {
    serde_json::from_str(ZIG).unwrap()
}
fn rust() -> Value {
    let mut v = zig();
    v["build"]["mode"] = json!("release");
    v["build"]["opt_level"] = json!("3");
    v["provenance"]["zig_toolchain"] = json!("unknown");
    v["provenance"]["rust_toolchain"] = json!("rustc test");
    v
}

#[test]
fn original_schema_four_artifact_loads_typed_and_untyped() {
    let results: BenchmarkResults = serde_json::from_str(ZIG).unwrap();
    results.validate().unwrap();
    assert_eq!(results.frames, 12135);
    assert!(results.has_full_gpu_coverage());
    assert_eq!(results.provenance.zig_toolchain, "0.16.0");
    assert_eq!(results.preset, Preset::Low);
    validate_result(&zig()).unwrap();
    validate_result(&serde_json::to_value(&results).unwrap()).unwrap();
}

#[test]
fn same_language_rejects_inconsistent_mesh_capacity_and_scene_settings() {
    let mut reference = rust();
    reference["build"]["runtime"] = json!({
        "workers":7, "mesh_budget_mb":512, "validation":false,
        "water":true,"caves":true,"decorations":true, "settings":{"shadows":true}
    });
    let strict = Selection::default();
    strict.compatible(&reference, &reference).unwrap();
    assert!(strict.compatible(&reference, &rust()).is_err());
    for (path, value) in [
        ("/build/runtime/mesh_budget_mb", json!(96)),
        ("/build/runtime/settings/shadows", json!(false)),
        ("/build/runtime/validation", json!(true)),
    ] {
        let mut other = reference.clone();
        *other.pointer_mut(path).unwrap() = value;
        validate_result(&other).unwrap();
        assert!(strict.compatible(&reference, &other).is_err());
    }
    reference["build"]["runtime"]["workers"] = 0.into();
    assert!(validate_result(&reference).is_err());
}

#[test]
fn cross_language_mode_relaxes_only_equivalent_toolchains() {
    let zig = zig();
    let rust = rust();
    let strict = Selection::default();
    let cross = Selection {
        cross_language: true,
        ..Default::default()
    };
    strict.compatible(&zig, &zig).unwrap();
    strict.compatible(&rust, &rust).unwrap();
    assert!(strict.compatible(&zig, &rust).is_err());
    assert!(cross.compatible(&rust, &rust).is_err());
    let changes = cross.compare(&zig, &rust).unwrap();
    assert!(changes.skipped.is_empty());
    assert!(!changes.exceeds(5.));
    for (path, value) in [
        ("/build/mode", json!("debug")),
        ("/build/opt_level", json!("2")),
        ("/build/world", json!("flat")),
        ("/build/resolution", json!([1280, 720])),
        ("/build/sampled_scene", json!("loading")),
        ("/world_seed", json!(0)),
        ("/scenario", json!("rapid-turn")),
        ("/render_distance", json!(7)),
        ("/provenance/gpu_driver", json!("different")),
        ("/provenance/gpu_adapter", json!("different")),
        ("/provenance/runner", json!("different")),
        ("/gpu_ms/completed_samples", json!(100)),
    ] {
        let mut changed = rust.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(cross.compatible(&zig, &changed).is_err(), "{path}");
    }
    let mut changed = rust.clone();
    changed["provenance"]["rust_toolchain"] = json!("rustc other");
    assert!(strict.compatible(&rust, &changed).is_err());
    let mut changed = zig.clone();
    changed["provenance"]["zig_toolchain"] = json!("0.17.0");
    assert!(strict.compatible(&zig, &changed).is_err());
}

#[test]
fn malformed_incomplete_and_failed_runs_are_rejected() {
    for (path, value) in [
        ("/schema_version", json!(5)),
        ("/artifact_type", json!("benchmark-slo-failure")),
        ("/frames", json!(false)),
        ("/fps/avg", json!(null)),
        ("/frame_ms/p99", json!("1")),
        ("/build/headless", json!(false)),
        ("/build/resolution", json!([1920, 0])),
        ("/build/sampled_scene", json!("loading")),
        ("/gpu_ms/completed_samples", json!(999999)),
        ("/completion/sampled_frame_count", json!(2)),
        ("/completion/sampled_duration_s", json!(4.99)),
        ("/completion/warmup_ready", json!(false)),
        ("/completion/warmup_timed_out", json!(true)),
        ("/completion/scenario_completed", json!(false)),
        ("/completion/evidence_mode", json!(true)),
    ] {
        let mut v = zig();
        *v.pointer_mut(path).unwrap() = value;
        assert!(validate_result(&v).is_err(), "{path}");
    }
}

#[test]
fn timestamp_and_wall_clock_methods_are_checked_independently() {
    let base = zig();
    let mut next = base.clone();
    next["gpu_ms"]["completed_samples"] = json!(80);
    next["gpu_ms"]["total"]["avg"] = json!(40.);
    let selection = Selection::default();
    let changes = selection.compare(&base, &next).unwrap();
    assert_eq!(changes.skipped.len(), 1);
    assert!(!changes.exceeds(5.));
    next["frame_time_method"] = json!("capped");
    next["fps"]["p1"] = json!(1.);
    let changes = selection.compare(&base, &next).unwrap();
    assert_eq!(changes.skipped.len(), 2);
    assert_eq!(changes.measurements.len(), 1);
    assert!(!changes.exceeds(5.));
    next["draw_calls_avg"] = json!(330.);
    assert!(selection.compare(&base, &next).unwrap().exceeds(10.));
    let mut next = base.clone();
    next["fps"]["p1"] = json!(920.);
    let changes = selection.compare(&base, &next).unwrap();
    assert!(changes.exceeds(5.) && !changes.exceeds(10.));
    next["gpu_ms"]["total"]["avg"] = json!(0.44);
    assert!(selection.compare(&base, &next).unwrap().exceeds(10.));
}

#[test]
fn matrix_requires_all_cells_without_duplicate_or_unrequested_overwrite() {
    let dir = tempdir().unwrap();
    let mut inputs = Vec::new();
    for preset in Preset::BASELINE {
        for scenario in Scenario::ALL {
            let mut result = zig();
            result["preset"] = json!(preset);
            result["scenario"] = json!(scenario);
            let path = dir.path().join(format!("{preset}-{scenario}.json"));
            fs::write(&path, serde_json::to_vec(&result).unwrap()).unwrap();
            inputs.push(path);
        }
    }
    let output = dir.path().join("matrix.json");
    assert!(assemble(&inputs[..11], &output, false, false).is_err());
    assert!(!output.exists());
    assemble(&inputs, &output, false, true).unwrap();
    let matrix = load(&output).unwrap();
    validate_baseline(&matrix).unwrap();
    assert!(assemble(&inputs, &output, false, true).is_err());
    Selection::default().compatible(&matrix, &zig()).unwrap();
    let mut incomplete = load(&inputs[0]).unwrap();
    incomplete["gpu_ms"]["completed_samples"] = json!(0);
    fs::write(&inputs[0], serde_json::to_vec(&incomplete).unwrap()).unwrap();
    assert!(assemble(&inputs, &output, true, true).is_err());
    assert_eq!(load(&output).unwrap(), matrix);
    assemble(&inputs, &output, true, false).unwrap();
    inputs.push(inputs[0].clone());
    assert!(assemble(&inputs, &output, true, false).is_err());
}

#[test]
fn compare_cli_requires_an_explicit_language_switch_and_signals_regression() {
    let dir = tempdir().unwrap();
    let baseline = dir.path().join("zig.json");
    let result = dir.path().join("rust.json");
    fs::write(&baseline, ZIG).unwrap();
    let mut candidate = rust();
    fs::write(&result, serde_json::to_vec(&candidate).unwrap()).unwrap();
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_benchmark-compare"))
            .arg("compare")
            .arg(&baseline)
            .arg(&result)
            .args(extra)
            .output()
            .unwrap()
    };
    assert!(!run(&[]).status.success());
    let check = run(&[
        "--cross-language",
        "--preset",
        "low",
        "--scenario",
        "traversal",
    ]);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    candidate["draw_calls_avg"] = json!(900.);
    fs::write(&result, serde_json::to_vec(&candidate).unwrap()).unwrap();
    let guard = run(&["--cross-language"]);
    assert!(!guard.status.success());
    assert!(String::from_utf8_lossy(&guard.stderr).contains("failure threshold"));
}
