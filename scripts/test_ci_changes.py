import unittest

from ci_changes import classify


class ChangeRoutingTests(unittest.TestCase):
    def assert_jobs(self, paths, *expected, full=False):
        decision = classify(paths, full=full)
        self.assertEqual({job for job, selected in decision.items() if selected}, set(expected))

    def test_docs_and_automation_do_not_allocate_game_runners(self):
        self.assert_jobs(["README.md", "docs/benchmarks/README.md", "docs/assets/budget.json"])
        self.assert_jobs([".github/workflows/repo-automation.yml", "scripts/opencode_review.sh"])
        self.assert_jobs(["scripts/test_opencode_review_binding.sh"])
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
                     ".github/actions/run-with-log/action.yml"):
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


if __name__ == "__main__":
    unittest.main()
