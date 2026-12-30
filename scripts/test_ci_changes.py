import tempfile
import unittest
from pathlib import Path

from ci_affected import affected_packages, verify_test_sources
from ci_changes import plan


class ChangeRoutingTests(unittest.TestCase):
    def assert_jobs(self, paths, *expected, full=False):
        decision, _ = plan(paths, event=None, full=full)
        self.assertEqual({job for job, selected in decision.items() if selected}, set(expected))

    def test_docs_and_automation_do_not_allocate_game_runners(self):
        self.assert_jobs(["README.md", "docs/benchmarks/README.md", "docs/assets/budget.json"])
        self.assert_jobs([".github/workflows/repo-automation.yml", "scripts/opencode_review.sh"])
        self.assert_jobs([".github/actions/load-prompt/action.yml"])
        self.assert_jobs(["crates/game/README.md", "docs/benchmarks/port-tails.csv"])
        self.assert_jobs(["scripts/test_benchmark_publication.rb", "scripts/validate_generated_rust.sh"])

    def test_software_driver_and_recording_changes_only_exercise_graphics(self):
        for path in (".github/actions/setup-lavapipe/action.yml",
                     ".github/actions/check-vulkan-log/action.yml",
                     ".github/vulkan/vk_layer_settings.txt", "tests/replays/weather.json"):
            self.assert_jobs([path, "README.md"], "graphics")

    def test_shader_baseline_uses_standalone_validation(self):
        self.assert_jobs(["docs/shaders/spirv-sizes.json"], "shaders")

    def test_every_workspace_root_triggers_formatting_and_runtime(self):
        for path in ("crates/world/src/lighting.rs", "apps/craftination/src/main.rs",
                     "tools/benchmark/tests/runner.rs", "tools/xtask/src/benchmark.rs"):
            with self.subTest(path=path):
                self.assert_jobs([path], "fmt", "game", "graphics", "coverage")

    def test_mixed_changes_keep_the_union_of_checks(self):
        self.assert_jobs(["docs/guide.md", "crates/environment/src/clouds.rs",
                          "docs/shaders/spirv-sizes.json"],
                         "fmt", "game", "graphics", "shaders", "coverage")

    def test_glsl_and_shader_compiler_select_validation(self):
        for path in ("assets/shaders/vulkan/sky.frag", "assets/shaders/vulkan/water.vert",
                     "assets/shaders/vulkan/lpv_inject.comp"):
            with self.subTest(path=path):
                self.assert_jobs([path], "game", "graphics", "shaders", "coverage")
        self.assert_jobs(["crates/shaders/src/lib.rs"], "fmt", "game", "graphics", "shaders", "coverage")

    def test_toolchain_changes_include_all_checks(self):
        for path in ("devenv.nix", "devenv.yaml", "devenv.lock",
                     "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml",
                     "crates/voxel/Cargo.toml", "tools/xtask/Cargo.toml", "crates/shaders/build.rs",
                     ".github/actions/setup-devenv/action.yml", ".github/actions/setup-rust/action.yml",
                      ".github/actions/run-with-log/action.yml", "scripts/ci_affected.py"):
            with self.subTest(path=path):
                self.assert_jobs([path], "fmt", "game", "graphics", "shaders", "coverage")

    def test_unknown_inputs_select_full_game_checks(self):
        for path in (".github/actions/new-action/action.yml", "scripts/new-check.sh",
                     "scripts/new-benchmark-check.sh", "docs/future-fixture.bin"):
            with self.subTest(path=path):
                self.assert_jobs([path], "game", "graphics", "coverage")

    def test_coverage_configuration_runs_independently(self):
        self.assert_jobs([".github/workflows/coverage.yml"], "coverage")

    def test_manual_run_is_full_even_without_a_diff(self):
        self.assert_jobs([], "fmt", "game", "graphics", "shaders", "coverage", full=True)

    def test_pr_collects_only_known_roots_across_the_diff(self):
        paths = ["crates/game/src/actors/snapshot.rs", "crates/game/src/player.rs",
                 "crates/worldgen/src/lib.rs", "crates/voxel/tests/file\nname.rs",
                 "tools/benchmark/tests/runner.rs", "README.md"]
        checks, roots = plan(paths, "pull_request")
        self.assertEqual([key for key, selected in checks.items() if selected], ["affected"])
        self.assertEqual(roots, ["crates/game/src", "crates/voxel/tests",
                                 "crates/worldgen/src", "tools/benchmark/tests"])

    def test_fast_path_requires_an_eligible_pr(self):
        paths = ["tools/benchmark/src/lib.rs"]
        self.assertEqual(plan(paths, "pull_request")[1], ["tools/benchmark/src"])
        for event, full in (("push", False), ("pull_request", True), ("schedule", True)):
            checks, roots = plan(paths, event, full)
            self.assertEqual(roots, [])
            self.assertFalse(checks.pop("affected"))
            self.assertTrue(all(checks.values()))
        for paths in ([], ["README.md"]):
            checks, roots = plan(paths, "pull_request")
            self.assertFalse(any(checks.values()))
            self.assertEqual(roots, [])

    def test_mixed_pr_never_drops_broader_checks(self):
        for path in ("crates/renderer/src/frame.rs", "crates/world/src/stream.rs",
                     "crates/worldgen/tests/chunks.txt", "crates/vulkan/tests/render.rs",
                     "crates/game/build.rs", "crates/game/Cargo.toml", "Cargo.lock",
                     "crates/new/src/lib.rs", "tests/replays/weather.json",
                     "docs/shaders/spirv-sizes.json", ".github/workflows/build.yml",
                     ".github/workflows/coverage.yml", ".github/actions/setup-rust/action.yml",
                     "scripts/ci_affected.py"):
            with self.subTest(path=path):
                paths = [path, "crates/game/src/player.rs"]
                checks, roots = plan(paths, "pull_request")
                self.assertEqual(roots, [])
                self.assertEqual(checks, plan(paths, event=None)[0])
                self.assertTrue(checks["game"] and checks["graphics"] and checks["coverage"])


class AffectedPackageTests(unittest.TestCase):
    def setUp(self):
        def package(directory, name, *dependencies):
            return dict(name=name, manifest_path=f"/repo/{directory}/Cargo.toml",
                        dependencies=list(dependencies))

        self.metadata = dict(workspace_root="/repo", packages=[
            package("crates/worldgen", "generator"),
            package("crates/world", "world", dict(name="generator", rename="gen",
                    path="/repo/crates/worldgen", optional=True)),
            package("apps/example", "app", dict(name="world", kind="dev",
                    path="/repo/crates/world", target="cfg(unix)")),
            package("tools/check", "check", dict(name="app", kind="build",
                    path="/repo/apps/example")),
            package("crates/voxel", "voxel"),
            package("crates/other", "other", dict(name="voxel", path="/repo/crates/voxel")),
        ])

    def test_integration_tests_stay_with_their_owner(self):
        self.assertEqual(affected_packages(self.metadata, ["crates/worldgen/tests"]), ["generator"])

    def test_only_modules_in_current_test_targets_count(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            root = "crates/voxel/tests"
            tests = workspace / root
            (tests / "regressions").mkdir(parents=True)
            (tests / "registry.rs").touch()
            (tests / "regressions/coords.rs").touch()
            target = dict(reason="compiler-artifact", target=dict(kind=["test"]),
                          executable=str(workspace / "registry-123"))
            dep_info = workspace / "registry-123.d"
            dep_info.write_text(f"{root}/registry.rs:\n")
            (workspace / "stale.d").write_text(f"{root}/regressions/coords.rs:\n")
            with self.assertRaisesRegex(ValueError, "regressions/coords.rs"):
                verify_test_sources(workspace, [root], [target])
            dep_info.write_text(f"{root}/registry.rs:\n{root}/regressions/coords.rs:\n")
            verify_test_sources(workspace, [root], [target])

    def test_transitive_consumers_even_when_intermediate_tests_changed(self):
        roots = ["crates/worldgen/src", "crates/world/tests", "crates/voxel/tests"]
        self.assertEqual(affected_packages(self.metadata, roots),
                         ["app", "check", "generator", "voxel", "world"])

    def test_missing_unknown_and_out_of_scope_roots_fail_closed(self):
        for roots in ([], None, [None], "crates/worldgen/src", ["crates/game/src"],
                      ["crates/voxel/src"], ["crates/worldgen/src", "crates/new/tests"]):
            with self.subTest(roots=roots), self.assertRaises(ValueError):
                affected_packages(self.metadata, roots)


if __name__ == "__main__":
    unittest.main()
