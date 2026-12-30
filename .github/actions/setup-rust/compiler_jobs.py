"""Bound Cargo parallelism by the runner's CPU and memory allocation."""

import os
from pathlib import Path


def limit(path):
    try:
        return Path(path).read_text().strip()
    except FileNotFoundError:
        return ""


def jobs(cpus, memory, quota):
    if quota and not quota.startswith("max"):
        budget, period = map(int, quota.split())
        cpus = min(cpus, budget // period)
    # Reserve 2 GiB for linking, the shell and services, then 2 GiB per rustc.
    return max(1, min(cpus, (memory // (1024**3) - 2) // 2))


if __name__ == "__main__":
    cpus = len(os.sched_getaffinity(0))
    memory = os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE")
    root = Path("/sys/fs/cgroup")
    relative = next((line[3:] for line in limit("/proc/self/cgroup").splitlines()
                     if line.startswith("0::")), "/")
    group = root / relative.lstrip("/")
    count = cpus
    # Host runners may be nested in a systemd slice; containers often see
    # only the cgroup root. Respect limits on every visible ancestor.
    while group.is_relative_to(root):
        maximum = limit(group / "memory.max")
        if maximum.isdecimal():
            memory = min(memory, int(maximum))
        count = jobs(count, memory, limit(group / "cpu.max"))
        group = group.parent
    print(f"CARGO_BUILD_JOBS={count}")
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
        print(f"Cargo: {count} jobs ({cpus} CPUs in affinity, {memory / 1024**3:.1f} GiB limit)", file=summary)
