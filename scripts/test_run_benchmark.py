"""Verify retry behavior without launching a renderer."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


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


if __name__ == "__main__":
    unittest.main()
