"""Select Build jobs from a NUL-delimited git diff --no-renames --name-only."""

import json
import os
import sys
from fnmatch import fnmatchcase


# Only known non-game inputs can opt out. A new dependency or directory gets
# the full game suite until it has been classified explicitly.
REPO_ONLY = (
    "docs/*.md", "docs/assets/budget.json", "docs/benchmarks/*.json", "docs/benchmarks/*.csv",
    "crates/*/README.md", "tools/*/README.md", "apps/*/README.md",
    ".github/workflows/*", ".github/actions/load-prompt/*", ".github/prompts/*",
    ".github/opencode/*", ".github/PULL_REQUEST_TEMPLATE/*", ".github/*.md",
    ".github/actionlint.yaml", ".github/CODEOWNERS", ".github/dependabot.yml",
    ".github/issue-labeler.json", ".github/labeler.yml", ".agents/*", ".opencode/*",
    ".githooks/*", ".commitlintrc.json", ".gitignore", ".markdownlint-cli2.jsonc",
    ".prettierignore", ".prettierrc", ".semgrepignore", ".shellcheckrc",
    "bun.lock", "package.json", "opencode.json", "LICENSE",
    "scripts/opencode_*", "scripts/test_opencode_*", "scripts/test_benchmark_publication.rb",
    "scripts/*generated_tests.sh", "scripts/authorize_source_task.sh",
    "scripts/check_existing_test_prs.sh", "scripts/test_ci_diff.rb",
    "scripts/test_ci_changes.py", "scripts/test_build_gates.rb",
    "scripts/configure*git_identity.sh", "scripts/ensure_label.sh",
    "scripts/github_actions_common.sh", "scripts/select_*_module.sh",
    "scripts/setup-hooks.sh", "scripts/stale_branch_cleanup.sh",
    "scripts/validate_generated_rust.sh",
)
GRAPHICS_INPUTS = (
    ".github/actions/setup-lavapipe/", ".github/actions/check-vulkan-log/",
    ".github/vulkan/", "tests/replays/",
)
TOOLCHAIN_INPUTS = (
    ".cargo/", ".github/actions/setup-devenv/", ".github/actions/setup-rust/",
    ".github/actions/run-with-log/",
)
FULL_SUITE_INPUTS = {
    "devenv.nix", "devenv.yaml", "devenv.lock", "Cargo.toml", "Cargo.lock",
    "rust-toolchain.toml", "rustfmt.toml", ".rustfmt.toml", "clippy.toml", ".clippy.toml",
    ".github/workflows/build.yml", ".github/workflows/ci-changes.yml",
    "scripts/ci_changes.py", "scripts/ci_changed_paths.rb", "scripts/ci_affected.py",
}

# Only these production packages can defer the graphics and release runs.
# Changes to the engine, shared types, saves or the test harness stay broad.
SOURCE_PACKAGES = {"crates/game", "crates/worldgen", "tools/benchmark"}
TEST_PACKAGES = SOURCE_PACKAGES | {
    "crates/assets", "crates/meshing", "crates/voxel", "crates/world",
    "crates/world-store", "crates/environment",
}
SOURCE_ROOTS = {f"{package}/src" for package in SOURCE_PACKAGES}
TEST_ROOTS = {f"{package}/tests" for package in TEST_PACKAGES}


def plan(paths, event, full=False):
    game = fmt = graphics = full
    shaders = full
    coverage = False
    focused = event == "pull_request" and not full
    roots = set()
    for path in paths:
        if (path in FULL_SUITE_INPUTS or path.startswith(TOOLCHAIN_INPUTS)
                or path.endswith(("/Cargo.toml", "/build.rs"))):
            game = fmt = shaders = True
        elif path == ".github/workflows/coverage.yml":
            coverage = True
        elif path == "docs/shaders/spirv-sizes.json":
            shaders = True
        elif path.startswith(GRAPHICS_INPUTS):
            graphics = True
        elif "/" not in path and path.endswith(".md"):
            continue
        elif not any(fnmatchcase(path, pattern) for pattern in REPO_ONLY):
            game = True
            fmt |= path.endswith(".rs")
            # Only emit allowlisted directory names, never raw filenames.
            parts = path.split("/", 3)
            root = "/".join(parts[:3])
            # A nested file can be a conditional module or just test data.
            # Only standalone tests can be verified directly via Cargo metadata.
            if len(parts) == 4 and path.endswith(".rs") and (
                root in SOURCE_ROOTS or (root in TEST_ROOTS and "/" not in parts[3])
            ):
                roots.add(root)
            else:
                focused = False
        # Shader modules are compiled in Cargo's output directory. Check all
        # shader inputs, including the compiler, reflection and ABI tests.
        if path.startswith(("assets/shaders/", "crates/shaders/")):
            shaders = True
    # Explicit graphics, shader, toolchain or coverage inputs require broad
    # checks even alongside an otherwise eligible Rust edit.
    if focused and roots and not (graphics or shaders or coverage):
        return dict(game=False, fmt=False, graphics=False, shaders=False,
                    coverage=False, affected=True), sorted(roots)
    return dict(game=game, fmt=fmt, graphics=graphics or game,
                shaders=shaders or (game and event == "push"),
                coverage=coverage or game, affected=False), []


if __name__ == "__main__":
    paths = filter(None, os.fsdecode(sys.stdin.buffer.read()).split("\0"))
    checks, roots = plan(paths, os.getenv("GITHUB_EVENT_NAME"), full=sys.argv[1:] == ["--all"])
    for job, selected in checks.items():
        print(f"{job}={str(selected).lower()}")
    print(f"roots={json.dumps(roots)}")
