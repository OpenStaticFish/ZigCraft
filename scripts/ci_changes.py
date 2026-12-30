"""Select Build jobs from a NUL-delimited git diff --no-renames --name-only."""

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
    "scripts/ci_changes.py", "scripts/ci_changed_paths.rb",
}


def classify(paths, full=False):
    game = fmt = graphics = full
    shaders = full
    coverage = False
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
        # Shader modules are compiled in Cargo's output directory. Check all
        # shader inputs, including the compiler, reflection and ABI tests.
        if path.startswith(("assets/shaders/", "crates/shaders/")):
            shaders = True
    return dict(game=game, fmt=fmt, graphics=graphics or game, shaders=shaders, coverage=coverage or game)


if __name__ == "__main__":
    paths = os.fsdecode(sys.stdin.buffer.read()).split("\0")
    for job, selected in classify(filter(None, paths), full=sys.argv[1:] == ["--all"]).items():
        print(f"{job}={str(selected).lower()}")
