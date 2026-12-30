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


def verify_test_sources(workspace, roots, artifacts):
    """Reject orphaned Rust files, including modules below a test harness."""
    missing = {
        source
        for root in roots
        for source in (workspace / root).rglob("*.rs")
        if source.is_file()
    }
    for artifact in artifacts:
        if (artifact["reason"] != "compiler-artifact" or
                artifact["target"]["kind"] != ["test"] or not artifact["executable"]):
            continue
        target = artifact["target"]
        entry = Path(target["src_path"])
        missing.discard(entry)
        if not missing:
            break
        # rustc emits one empty Make rule per input, including data files.
        # Only inspect dependency files for this invocation's test binaries.
        dep_info = Path(artifact["executable"]).with_suffix(".d")
        inputs = set()
        for line in dep_info.read_text().splitlines():
            if line.endswith(".rs:"):
                inputs.add(workspace / os.path.normpath(line[:-1].replace("\\ ", " ")))
        if missing.isdisjoint(inputs):
            continue
        # The pinned rustfmt follows mod declarations, not include_str! or
        # include_bytes!. Require both kinds of evidence for the same harness.
        listing = subprocess.check_output(
            ["rustfmt", "--edition", target["edition"], "--check", "--verbose", entry],
            text=True,
        )
        modules = {Path(line.removeprefix("Formatting ")) for line in listing.splitlines()
                   if line.startswith("Formatting ")}
        missing.difference_update(inputs & modules)
    if missing:
        paths = sorted(str(source.relative_to(workspace)) for source in missing)
        raise ValueError(f"Expected integration test targets or Rust modules: {paths}")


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
    if "craftination" in selected:
        check = ["cargo", "check", "--locked", "-p", "craftination"]
        subprocess.run(check, check=True)
        subprocess.run([*check, "--no-default-features"], check=True)
    subprocess.run(["cargo", "clippy", *flags, "--all-targets", "--", "-D", "warnings"], check=True)
    test_roots = TEST_ROOTS.intersection(roots)
    if test_roots:
        # Build once for discovery, then let Cargo run the same test binaries.
        messages = subprocess.check_output(
            ["cargo", "test", *flags, "--no-run", "--message-format=json-render-diagnostics"]
        )
        verify_test_sources(Path(metadata["workspace_root"]), test_roots,
                            map(json.loads, messages.splitlines()))
    subprocess.run(["cargo", "test", *flags], check=True)
    if "crates/worldgen/src" in roots:
        subprocess.run(["cargo", "xtask", "fuzz", "--suite", "generation"], check=True)


if __name__ == "__main__":
    main()
