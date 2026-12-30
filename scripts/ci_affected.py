"""Run the PR-only Rust checks using the checked-out Cargo workspace graph."""

import json
import os
import subprocess
from pathlib import Path

from ci_changes import SOURCE_ROOTS, TEST_ROOTS


def affected_packages(metadata, roots):
    if not isinstance(roots, list) or not roots:
        raise ValueError("missing affected crate roots")
    workspace = Path(metadata["workspace_root"])
    packages = {
        Path(pkg["manifest_path"]).parent.relative_to(workspace).as_posix(): pkg
        for pkg in metadata["packages"]
    }
    # Cargo reports the original package name even for renamed dependencies.
    # Include optional, target-specific, build and development edges.
    consumers = {}
    for pkg in packages.values():
        for dep in pkg["dependencies"]:
            if dep.get("path"):
                consumers.setdefault(dep["name"], set()).add(pkg["name"])

    tests = set()
    pending = set()
    for root in roots:
        if not isinstance(root, str) or root not in SOURCE_ROOTS | TEST_ROOTS:
            raise ValueError(f"unexpected affected root: {root}")
        directory = root.rpartition("/")[0]
        if directory not in packages:
            raise ValueError(f"no workspace package for {root}")
        name = packages[directory]["name"]
        if root in SOURCE_ROOTS:
            pending.add(name)
        else:
            tests.add(name)

    # Test-only edits don't propagate. If a test owner also consumes a
    # changed library, still traverse that library's entire reverse graph.
    impacted = set()
    while pending:
        name = pending.pop()
        impacted.add(name)
        pending.update(consumers.get(name, set()) - impacted)
    return sorted(impacted | tests)


def main():
    roots = json.loads(os.environ["AFFECTED_ROOTS"])
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]
    ))
    selected = affected_packages(metadata, roots)
    print("Affected packages:", ", ".join(selected), flush=True)
    if summary := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(summary, "a") as output:
            print("### Affected Rust packages\n", ", ".join(selected), file=output)

    flags = ["--locked", "--all-features"]
    for name in selected:
        flags.extend(["--package", name])
    subprocess.run(["cargo", "fmt", "--all", "--", "--check"], check=True)
    subprocess.run(["cargo", "clippy", *flags, "--all-targets", "--", "-D", "warnings"], check=True)
    subprocess.run(["cargo", "test", *flags], check=True)


if __name__ == "__main__":
    main()
