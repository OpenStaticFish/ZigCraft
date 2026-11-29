"""Verify benchmark wrapper and comparison behavior without launching a renderer."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from benchmark_baseline import PRESETS, SCENARIOS, SCHEMA_VERSION, compatibility, sample_result


class BenchmarkOverwriteTest(unittest.TestCase):
    def test_only_current_attempt_survives(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            wrapper = root / "run_benchmark.sh"
            shutil.copyfile(Path(__file__).with_name(wrapper.name), wrapper)
            (root / "validate_benchmark_artifact.sh").write_text('grep -qx success "$2"\n')
            zig = root / "zig"
            zig.write_text(
                '#!/usr/bin/env bash\n'
                'for arg do case "$arg" in -Dbenchmark-output=*) out=${arg#*=};; esac; done\n'
                'if [[ "$OUTCOME" == fail ]]; then echo failure > "$out.slo-failure.json"; exit 7; fi\n'
                'echo success > "$out"\n'
            )
            zig.chmod(0o755)
            cmd = ["bash", wrapper, "--output-dir", root, "--presets", "low", "--scenarios", "stationary"]
            env = dict(os.environ, IN_NIX_SHELL="1", PATH=f"{tmp}:{os.environ['PATH']}")
            result = root / "low/stationary.json"
            diagnostic = result.with_suffix(".json.slo-failure.json")
            for outcome, args, status in [
                ("pass", [], 0),
                ("fail", ["--overwrite"], 7),
                ("pass", ["--overwrite"], 0),
            ]:
                attempt = subprocess.run(cmd + args, env=dict(env, OUTCOME=outcome), capture_output=True)
                self.assertEqual(attempt.returncode, status, attempt.stderr)
                self.assertEqual(result.is_file(), outcome == "pass")
                self.assertEqual(diagnostic.is_file(), outcome == "fail")


class BenchmarkComparisonTest(unittest.TestCase):
    def test_hosted_baseline_requires_complete_gpu_timestamps_in_every_scenario(self):
        cli = ["python3", str(Path(__file__).with_name("benchmark_baseline.py"))]
        with tempfile.TemporaryDirectory() as tmp:
            paths = []
            method = "measured-submission-timestamps"
            for preset in PRESETS:
                for scenario in SCENARIOS:
                    result = dict(sample_result(), preset=preset, scenario=scenario)
                    result["gpu_ms"].update(total_method=method, completed_samples=result["frames"])
                    path = Path(tmp) / f"{preset}-{scenario}.json"
                    path.write_text(json.dumps(result))
                    paths.append(path)

            baseline = Path(tmp) / "baseline.json"
            assemble = cli + ["assemble", "--require-complete-gpu", "--output", baseline, *paths]
            subprocess.run(assemble, check=True)
            original = baseline.read_bytes()
            path = paths[-1]
            result = json.loads(path.read_text())
            for bad_method, samples in [(method, 1), (method, 0), ("frame-timestamps", result["frames"])]:
                with self.subTest(method=bad_method, samples=samples):
                    result["gpu_ms"].update(total_method=bad_method, completed_samples=samples)
                    path.write_text(json.dumps(result))
                    subprocess.run(cli + ["validate-result", path], check=True)
                    attempt = subprocess.run(assemble + ["--overwrite"], capture_output=True, text=True)
                    self.assertNotEqual(attempt.returncode, 0)
                    self.assertIn(str(path), attempt.stderr)
                    self.assertIn(method, attempt.stderr)
                    self.assertEqual(baseline.read_bytes(), original)

    def test_regressions_require_comparable_measurements(self):
        with tempfile.TemporaryDirectory() as tmp:
            baseline_file = Path(tmp) / "baseline.json"
            candidate_file = Path(tmp) / "result.json"
            matrix = {
                preset: {scenario: dict(sample_result(), preset=preset, scenario=scenario) for scenario in SCENARIOS}
                for preset in PRESETS
            }
            baseline = {"schema_version": SCHEMA_VERSION, "artifact_type": "benchmark-baseline", "results": matrix}
            method = "measured-submission-timestamps"
            for fps_labeled, gpu_method, samples, fps, draws, expected in [
                (False, None, 2, 20, 4, None),
                (True, "frame-timestamps", 2, 20, 4, "FPS p1"),
                (False, None, 2, 20, 8, "draw calls avg"),
                (True, method, 0, 58, 4, None),
                (True, method, 1, 58, 4, None),
                (False, method, 2, 20, 4, "GPU total avg"),
            ]:
                with self.subTest(fps_labeled=fps_labeled, gpu_method=gpu_method, samples=samples, fps=fps, draws=draws):
                    result = sample_result()
                    result["build"]["sampled_scene"] = "world"
                    result["frame_time_method"] = "uncapped-wall-clock"
                    result["gpu_ms"].update(total_method=method, completed_samples=samples, total={"avg": 16})
                    reference = matrix["low"]["stationary"] = sample_result()
                    reference["build"]["sampled_scene"] = "world"
                    if fps_labeled:
                        reference["frame_time_method"] = result["frame_time_method"]
                    if gpu_method:
                        reference["gpu_ms"].update(total_method=gpu_method, completed_samples=2)
                    result["fps"]["p1"] = fps
                    result["draw_calls_avg"] = draws
                    baseline_file.write_text(json.dumps(baseline))
                    candidate_file.write_text(json.dumps(result))
                    proc = subprocess.run(
                        ["bash", "scripts/compare_benchmarks.sh", baseline_file, candidate_file,
                         "--preset", "low", "--scenario", "stationary"],
                        capture_output=True, text=True,
                    )
                    self.assertEqual(proc.returncode, int(expected is not None), proc.stderr)
                    if expected:
                        self.assertIn(f"failure threshold for {expected}", proc.stderr)
                    if not fps_labeled:
                        self.assertIn("Skipping FPS: frame time methods are unlabeled and uncapped-wall-clock.", proc.stdout)
                    if gpu_method != method or samples != 2:
                        self.assertIn("Skipping GPU total", proc.stdout)

    def test_world_sampling_rejects_loading_screen_baseline(self):
        with tempfile.TemporaryDirectory() as tmp:
            baseline_file = Path(tmp) / "baseline.json"
            candidate_file = Path(tmp) / "result.json"
            results = {
                preset: {scenario: dict(sample_result(), preset=preset, scenario=scenario) for scenario in SCENARIOS}
                for preset in PRESETS
            }
            baseline_file.write_text(json.dumps({"schema_version": SCHEMA_VERSION, "artifact_type": "benchmark-baseline", "results": results}))
            candidate = sample_result()
            candidate["build"]["sampled_scene"] = "world"
            candidate_file.write_text(json.dumps(candidate))
            with self.assertRaisesRegex(ValueError, "earlier runs could sample the loading screen"):
                compatibility(baseline_file, candidate_file, "low", "stationary")


if __name__ == "__main__":
    unittest.main()
