//! Check a Rust benchmark against its timeline after the timed process exits.
//! A host fence wait belongs to a previous submission, often two rows earlier.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};
use zc_benchmark::{BenchmarkResults, Summary, artifact};

#[derive(Deserialize)]
struct Frame {
    submission: u64,
    retired_submission: Option<u64>,
    frame_ms: f64,
    fence_ms: f64,
    update_ms: f64,
    record_ms: f64,
    draw_calls: u32,
    terrain_vertices: u64,
    chunks: u32,
    uploaded_bytes: u64,
    gpu_ms: f64,
    gpu_gap_ms: Option<f64>,
}

#[derive(Default, Debug, Serialize)]
struct Tail {
    p99_frames: usize,
    matched_pairs: usize,
    update_dominated: usize,
    record_dominated: usize,
    fence_dominated: usize,
    with_upload: usize,
    gap_over_half_wait: usize,
    work_over_half_wait: usize,
    missing_wait_gaps: usize,
    median_gpu_ms: Option<f64>,
    median_gap_ms: Option<f64>,
}

fn read(input: impl Read, expected: usize) -> Result<Vec<Frame>> {
    let mut reader = csv::Reader::from_reader(input);
    // Optional cells can be empty, but both columns must exist.
    for field in ["retired_submission", "gpu_gap_ms"] {
        ensure!(
            reader.headers()?.iter().any(|key| key == field),
            "trace needs the {field} column"
        );
    }
    let mut frames: Vec<Frame> = Vec::new();
    for parsed in reader.deserialize() {
        let row: Frame = parsed?;
        let id = row.submission;
        ensure!(frames.len() < expected, "more than {expected} samples");
        ensure!(
            frames
                .last()
                .is_none_or(|prior| prior.submission.checked_add(1) == Some(id)),
            "nonconsecutive submission {id}"
        );
        ensure!(
            row.retired_submission.is_none_or(|prior| prior < id),
            "submission {id} must retire an earlier submission"
        );
        ensure!(
            row.draw_calls > 0 && row.terrain_vertices > 0 && row.chunks > 0,
            "no visible terrain on submission {id}"
        );
        let valid = |v: f64| v.is_finite() && v >= 0.;
        ensure!(
            row.frame_ms > 0.
                && row.gpu_ms > 0.
                && [
                    row.frame_ms,
                    row.fence_ms,
                    row.update_ms,
                    row.record_ms,
                    row.gpu_ms
                ]
                .into_iter()
                .all(valid)
                && row.gpu_gap_ms.is_none_or(valid),
            "invalid timing on submission {id}"
        );
        frames.push(row);
    }
    ensure!(
        !frames.is_empty() && frames.len() == expected,
        "expected {expected} samples, found {}",
        frames.len()
    );
    Ok(frames)
}

fn check(report: &BenchmarkResults, frames: &[Frame]) -> Result<f64> {
    let times = Summary::from_samples(frames.iter().map(|row| row.frame_ms).collect());
    let count = frames.len() as f64;
    let mean = |get: fn(&Frame) -> f64| frames.iter().map(get).sum::<f64>() / count;
    for (field, observed, expected) in [
        (
            "duration",
            times.avg * count / 1000.,
            report.completion.sampled_duration_s,
        ),
        ("p99", times.p99, report.frame_ms.p99),
        ("maximum", times.max, report.max_frame_ms),
        ("GPU time", mean(|r| r.gpu_ms), report.gpu_ms.total_avg),
        (
            "draws",
            mean(|r| r.draw_calls.into()),
            report.draw_calls_avg,
        ),
        (
            "vertices",
            mean(|r| r.terrain_vertices as f64),
            report.vertices_avg,
        ),
        (
            "chunks",
            mean(|r| r.chunks.into()),
            report.chunks_rendered_avg,
        ),
    ] {
        // The recorder sums some counters in sorted order. Permit roundoff.
        ensure!(
            (observed - expected).abs() <= 1e-9 * expected.abs().max(1.),
            "trace {field} is {observed}, report says {expected}"
        );
    }
    Ok(times.p99)
}

fn tail(frames: &[Frame], p99: f64) -> Tail {
    let mut result = Tail::default();
    let mut work = Vec::new();
    let mut gaps = Vec::new();
    for frame in frames.iter().filter(|row| row.frame_ms >= p99) {
        result.p99_frames += 1;
        let half = frame.frame_ms / 2.;
        result.update_dominated += usize::from(frame.update_ms >= half);
        result.record_dominated += usize::from(frame.record_ms >= half);
        let Some(index) = frame
            .retired_submission
            .and_then(|id| id.checked_sub(frames[0].submission))
        else {
            // The first completions can still belong to warmup.
            continue;
        };
        // read() checked ordering and contiguity. The reference is in range.
        let prior = &frames[index as usize];
        result.matched_pairs += 1;
        if frame.fence_ms < half {
            continue;
        }
        result.fence_dominated += 1;
        result.with_upload += usize::from(prior.uploaded_bytes > 0);
        let threshold = frame.fence_ms / 2.;
        work.push(prior.gpu_ms);
        result.work_over_half_wait += usize::from(prior.gpu_ms >= threshold);
        if let Some(gap) = prior.gpu_gap_ms {
            gaps.push(gap);
            result.gap_over_half_wait += usize::from(gap >= threshold);
        } else {
            result.missing_wait_gaps += 1;
        }
    }
    let median = |values: Vec<f64>| (!values.is_empty()).then(|| Summary::from_samples(values).p50);
    result.median_gpu_ms = median(work);
    result.median_gap_ms = median(gaps);
    result
}

pub fn run(result: &Path, timeline: &Path) -> Result<()> {
    let value = artifact::load(result)?;
    artifact::validate_result(&value)?;
    artifact::require_complete_gpu(&value)?;
    let report: BenchmarkResults = serde_json::from_value(value)?;
    report.validate_measurements()?;
    let input = File::open(timeline).with_context(|| format!("open {}", timeline.display()))?;
    let frames = read(input, report.frames as usize)
        .with_context(|| format!("read {}", timeline.display()))?;
    let p99 = check(&report, &frames)?;
    let summary = serde_json::json!({
        "preset": report.preset,
        "scenario": report.scenario,
        "frames": report.frames,
        "min_chunks": frames.iter().map(|r| r.chunks).min(),
        "missing_gaps": frames.iter().filter(|r| r.gpu_gap_ms.is_none()).count(),
        "p99_ms": p99,
        "tail": tail(&frames, p99),
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMELINE: &str =
        "submission,retired_submission,frame_ms,fence_ms,update_ms,record_ms,draw_calls,terrain_vertices,chunks,uploaded_bytes,gpu_ms,gpu_gap_ms
100,98,6,6,0,0,4,120,2,512,1,5
101,99,6,1,4,1,4,120,2,0,6,
102,100,6,5,1,0,4,120,2,0,4,0
103,101,6,6,0,0,4,120,2,0,1,2
104,102,6,0,1,5,4,120,2,0,1,0
";

    #[test]
    fn matches_retirements_and_excludes_warmup_and_missing_gaps() {
        let frames = read(TIMELINE.as_bytes(), 5).unwrap();
        let result = tail(&frames, 6.);
        assert_eq!(result.p99_frames, 5);
        assert_eq!(result.matched_pairs, 3);
        assert_eq!(result.update_dominated, 1);
        assert_eq!(result.record_dominated, 1);
        assert_eq!(result.fence_dominated, 2);
        assert_eq!(result.with_upload, 1);
        assert_eq!(result.gap_over_half_wait, 1);
        assert_eq!(result.work_over_half_wait, 1);
        assert_eq!(result.missing_wait_gaps, 1);
        assert_eq!(result.median_gap_ms, Some(5.));
        assert_eq!(result.median_gpu_ms, Some(3.5));
        assert_eq!(tail(&frames[..2], 6.).median_gpu_ms, None);
    }

    #[test]
    fn verifies_workload_and_time_against_the_separate_report() {
        let frames = read(TIMELINE.as_bytes(), 5).unwrap();
        let mut report: BenchmarkResults =
            serde_json::from_str(include_str!("../../benchmark/tests/fixtures/zig-low.json"))
                .unwrap();
        report.completion.sampled_duration_s = 0.030;
        report.frame_ms.p99 = 6.;
        report.max_frame_ms = 6.;
        report.gpu_ms.total_avg = 2.6;
        report.draw_calls_avg = 4.;
        report.vertices_avg = 120.;
        report.chunks_rendered_avg = 2.;
        assert_eq!(check(&report, &frames).unwrap(), 6.);
        report.gpu_ms.total_avg = 3.;
        assert!(check(&report, &frames).is_err());
        report.gpu_ms.total_avg = 2.6;
        report.completion.sampled_duration_s = 0.029;
        assert!(check(&report, &frames).is_err());
    }

    #[test]
    fn rejects_missing_samples_invalid_timings_and_invisible_work() {
        for count in [4, 6] {
            assert!(read(TIMELINE.as_bytes(), count).is_err());
        }
        for (old, new) in [
            ("gpu_gap_ms", "other"),
            ("102,100,", "103,100,"),
            ("102,100,", "102,102,"),
            (",512,1,5", ",512,,5"),
            (",512,1,5", ",512,NaN,5"),
            (",512,1,5", ",512,1,-1"),
            (",120,2,", ",120,0,"),
            (",120,2,", ",0,2,"),
        ] {
            let text = TIMELINE.replace(old, new);
            assert!(read(text.as_bytes(), 5).is_err(), "accepted {new}");
        }
    }
}
