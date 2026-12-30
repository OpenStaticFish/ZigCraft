use tempfile::tempdir;
use zc_benchmark::{
    Config, CpuPhaseMs, Preset, Runner, WorldStats,
    artifact::{load, require_complete_gpu, validate_result},
};
use zc_render_api::{FrameOutput, Pass, Stats, Timings};

fn config(duration_s: f32) -> Config {
    let mut config =
        Config::new("low", "traversal", 6, duration_s, "normal", [1920, 1080]).unwrap();
    config.build.timing_limits_enforced = true;
    config.evidence_mode = false;
    config
}

fn world() -> WorldStats {
    WorldStats {
        chunks_rendered: 2,
        vertices_rendered: 10_000,
        ..Default::default()
    }
}

fn output(frame: u64) -> FrameOutput {
    FrameOutput {
        rendered: true,
        frame,
        stats: Stats {
            draw_calls: 120,
            vertices: 24000,
            buffer_bytes: 1 << 20,
            texture_bytes: 2 << 20,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn warmup(r: &mut Runner) {
    r.record_frame(1., CpuPhaseMs::default(), &output(50), world())
        .unwrap();
    assert!(r.warmup_ready());
    assert_eq!(r.frames(), 0);
}

#[test]
fn consecutive_visible_frames_must_settle_before_sampling() {
    let mut run = Runner::new(config(1.));
    let pose = run.pose();
    let cpu = CpuPhaseMs::default();
    run.record_frame(0.75, cpu, &output(0), world()).unwrap();
    run.skip_frame().unwrap();
    run.record_frame(0.5, cpu, &output(1), world()).unwrap();
    assert!(!run.warmup_ready());
    for unsettled in [
        WorldStats::default(),
        WorldStats {
            gen_queue: 1,
            ..world()
        },
        WorldStats {
            mesh_queue: 1,
            ..world()
        },
        WorldStats {
            light_queue: 1,
            ..world()
        },
        WorldStats {
            upload_queue: 1,
            ..world()
        },
        WorldStats {
            vertices_rendered: 0,
            ..world()
        },
    ] {
        run.record_frame(1., cpu, &output(2), unsettled).unwrap();
        run.record_frame(0.5, cpu, &output(3), world()).unwrap();
        assert!(!run.warmup_ready());
    }
    assert!(run.make_results().is_err());
    run.record_frame(0.5, cpu, &output(4), world()).unwrap();
    assert!(run.warmup_ready());
    assert_eq!(run.pose(), pose);
    assert!(run.skip_frame().is_err());
    assert!(
        run.record_frame(0.1, cpu, &output(5), WorldStats::default())
            .is_err()
    );
    for dt in [0., -0.1, f64::NAN, f64::INFINITY] {
        assert!(run.record_frame(dt, cpu, &output(5), world()).is_err());
    }
    run.record_frame(0.1, cpu, &output(5), world()).unwrap();
    assert_ne!(run.pose(), pose);
    assert!(run.record_frame(0.1, cpu, &output(5), world()).is_err());
    assert!(run.record_frame(0.1, cpu, &output(4), world()).is_err());
    assert!(run.make_results().is_err());
}

#[test]
fn short_intervals_accumulate_on_the_same_clock_as_the_reported_frame_rate() {
    let mut run = Runner::new(config(4.9995));
    warmup(&mut run);
    for i in 0..5000 {
        assert!(!run.is_complete());
        run.record_frame(0.001, CpuPhaseMs::default(), &output(i + 51), world())
            .unwrap();
    }
    assert!(run.is_complete());
    let result = run.make_results().unwrap();
    assert!((run.sampled_s() - 5.).abs() < 1e-10);
    assert_eq!(result.completion.sampled_duration_s, run.sampled_s());
    assert!((result.fps.avg - 1000.).abs() < 1e-8);
    assert!((result.cpu_ms_avg - result.frame_ms.avg).abs() < 1e-10);
}

#[test]
fn timestamp_retirement_interpolation_and_worst_frame_are_exact() {
    let mut run = Runner::new(config(0.09375));
    warmup(&mut run);
    let mut first = output(51);
    first.stats.gpu = Some(Timings {
        frame: 50,
        total_ms: 1000.,
        gap_ms: Some(555.),
        passes: vec![],
    });
    let mut second = output(53);
    second.stats.texture_bytes = 4 << 20;
    second.stats.draw_calls = 240;
    second.stats.uploaded_bytes = 512;
    let timing = Timings {
        frame: 51,
        total_ms: 5.,
        gap_ms: None,
        passes: vec![(Pass::Opaque, 2.)],
    };
    second.stats.gpu = Some(timing.clone());
    let cpu = CpuPhaseMs {
        begin_frame: 1.,
        fence_wait_within_begin_frame: 0.75,
        ..Default::default()
    };
    run.record_frame(0.03125, cpu, &first, world()).unwrap();
    run.record_frame(
        0.0625,
        CpuPhaseMs {
            record_draw: 4.,
            ..Default::default()
        },
        &second,
        WorldStats {
            mesh_queue: 8,
            light_queue: 2176,
            gen_queue: 2,
            ..world()
        },
    )
    .unwrap();
    assert!(run.is_complete());
    run.record_gpu_completion(&timing).unwrap();
    let mut conflicting = timing.clone();
    conflicting.gap_ms = Some(1.);
    assert!(run.record_gpu_completion(&conflicting).is_err());
    conflicting = timing;
    conflicting.total_ms = 8.;
    assert!(run.record_gpu_completion(&conflicting).is_err());
    let pending = run.make_results().unwrap();
    assert_eq!(pending.gpu_ms.completed_samples, 1);
    assert_eq!(pending.worst_frame.retired_gpu_frame_index, None);
    assert!(!pending.has_full_gpu_coverage());
    run.record_gpu_completion(&Timings {
        frame: 53,
        total_ms: 11.,
        gap_ms: Some(2.5),
        passes: vec![
            (Pass::Shadow(0), 3.),
            (Pass::Shadow(1), 5.),
            (Pass::Opaque, 6.),
            (Pass::Sky, 5.),
        ],
    })
    .unwrap();
    let out = tempdir().unwrap();
    let path = out.path().join("low/traversal.json");
    run.write_profile(out.path()).unwrap();
    let perfetto = load(&out.path().join("perfetto-trace.json")).unwrap();
    let tracy = load(&out.path().join("tracy-frame.json")).unwrap();
    assert_eq!(tracy["format"], "zigcraft-tracy-frame-v1");
    assert_eq!(tracy["events"], perfetto["traceEvents"]);
    let events = tracy["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["dur"], 31_250.);
    assert_eq!(events[1]["ts"], 31_250.);
    assert_eq!(events[0]["args"]["gpu"]["total_ms"], 5.);
    assert!(events[0]["args"]["gpu"]["gap_ms"].is_null());
    assert_eq!(events[1]["args"]["gpu"]["total_ms"], 11.);
    assert_eq!(events[1]["args"]["gpu"]["gap_ms"], 2.5);
    assert_eq!(events[1]["args"]["retired_submission"], 51);
    assert_eq!(events[1]["args"]["world"]["light_queue"], 2176);
    let csv = out.path().join("trace.csv");
    run.write_csv(&csv).unwrap();
    let csv = std::fs::read_to_string(csv).unwrap();
    assert_eq!(csv.lines().count(), 3);
    assert!(csv.lines().next().unwrap().ends_with(",gpu_ms,gpu_gap_ms"));
    assert!(csv.lines().nth(1).unwrap().ends_with(",5,"));
    assert!(csv.lines().last().unwrap().ends_with(",2176,512,51,11,2.5"));
    let columns = csv.lines().next().unwrap().split(',').count();
    assert!(csv.lines().all(|row| row.split(',').count() == columns));
    let result = run.write_results(&path).unwrap();
    assert_eq!(result.vertices_avg, 10_000.);
    assert_eq!(result.submitted_vertices_avg, 24_000.);
    let artifact = load(&path).unwrap();
    validate_result(&artifact).unwrap();
    require_complete_gpu(&artifact).unwrap();
    assert!(result.has_full_gpu_coverage());
    assert_eq!(result.frames, 2);
    assert_eq!(result.frame_ms.p50, 46.875);
    assert_eq!(result.cpu_ms_avg, 46.875);
    assert_eq!(result.fps.avg, 2. / 0.09375);
    assert_eq!(result.fps.p1, 16.16);
    assert_eq!(result.cpu_phase_ms_avg.begin_frame, 0.5);
    assert_eq!(result.cpu_phase_ms_avg.fence_wait_within_begin_frame, 0.375);
    assert_eq!(result.cpu_phase_ms_avg.record_draw, 2.);
    assert_eq!(result.worst_frame.frame_index, 1);
    assert_eq!(result.worst_frame.retired_gpu_frame_index, Some(53));
    assert_eq!(result.worst_frame.dominant_gpu_pass, "shadow");
    assert_eq!(result.worst_frame.dominant_gpu_pass_ms, 8.);
    assert_eq!(result.gpu_ms.total.avg, 8.);
    assert_eq!(result.gpu_ms.shadow_avg, 1.);
    assert_eq!(result.gpu_ms.completed_pass_ms_avg.shadow, 4.);
    assert_eq!(result.gpu_ms.opaque_avg, 4.);
    assert_eq!(result.draw_calls_avg, 180.);
    assert_eq!(result.gpu_memory_mb_avg, 4.);
    assert_eq!(result.gpu_memory_mb_max, 5.);
    assert_eq!(result.queue_peaks.generation, 2);
    assert_eq!(result.queue_peaks.mesh, 8);
    assert_eq!(result.queue_peaks.light, 2176);
}

#[test]
fn timing_override_still_enforces_resource_budgets() {
    let mut run = Runner::new(config(1.));
    warmup(&mut run);
    run.record_frame(1., CpuPhaseMs::default(), &output(51), world())
        .unwrap();
    let dir = tempdir().unwrap();
    let path = dir.path().join("slow.json");
    assert!(run.write_results(&path).is_err());
    assert!(!path.exists());
    let diagnostic = load(&dir.path().join("slow.json.slo-failure.json")).unwrap();
    assert_eq!(diagnostic["artifact_type"], "benchmark-slo-failure");
    assert!(validate_result(&diagnostic).is_err());
    let mut result = run.make_results().unwrap();
    assert_eq!(result.budget_violations().len(), 2);
    result.build.timing_limits_enforced = false;
    result.validate().unwrap();
    let limits = Preset::Low.thresholds(6);
    result.gpu_memory_mb_max = limits.gpu_memory_mb_max + 1.;
    result.draw_calls_avg = limits.draw_calls_max + 1.;
    result.vertices_avg = limits.vertices_max + 1.;
    assert_eq!(result.budget_violations().len(), 3);
    assert_eq!(Preset::Low.thresholds(7).draw_calls_max, 735.);
    assert_eq!(Preset::Extreme.thresholds(16).gpu_memory_mb_max, 4096.);
}

#[test]
fn evidence_requires_provenance_and_a_measured_gpu_window() {
    let mut config = config(0.05);
    config.evidence_mode = true;
    config.provenance.gpu_adapter = "unknown".into();
    config.provenance.gpu_driver = "driver".into();
    config.provenance.runner = "local".into();
    let interval = f64::from(config.duration_s);
    let mut run = Runner::new(config);
    warmup(&mut run);
    run.record_frame(interval, CpuPhaseMs::default(), &output(51), world())
        .unwrap();
    let mut result = run.make_results().unwrap();
    assert!(result.validate().is_err());
    result.provenance.gpu_adapter = "test".into();
    assert!(result.validate().is_err());
    assert!(
        run.record_gpu_completion(&Timings {
            frame: 51,
            total_ms: f64::NAN,
            gap_ms: None,
            passes: vec![]
        })
        .is_err()
    );
    for invalid in [-1., f64::NAN, f64::INFINITY] {
        assert!(
            run.record_gpu_completion(&Timings {
                frame: 51,
                total_ms: 6.,
                gap_ms: Some(invalid),
                passes: vec![],
            })
            .is_err()
        );
    }
    run.record_gpu_completion(&Timings {
        frame: 51,
        total_ms: 6.,
        gap_ms: Some(0.),
        passes: vec![],
    })
    .unwrap();
    let mut result = run.make_results().unwrap();
    result.provenance.gpu_adapter = "test".into();
    result.validate().unwrap();
    result.cpu_phase_ms_avg.record_draw = f64::INFINITY;
    assert!(result.validate().is_err());
    assert!(Config::new("low", "traversal", 6, 0., "normal", [1920, 1080]).is_err());
}
