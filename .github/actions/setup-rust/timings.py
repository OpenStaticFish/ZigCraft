"""Summarize Cargo's duration-sorted table without executing report scripts."""

import re
from pathlib import Path

report = Path("target/cargo-timings/cargo-timing.html").read_text()
rows = re.findall(r"<td>\d+\.</td>\s*<td>([^<]+)</td>\s*<td>([\d.]+s)</td>", report)
print("### Slowest release compilation units\n")
if rows:
    for name, duration in rows[:10]:
        print(f"- `{name}`: {duration}")
else:
    print("No timed rows found. See the cargo-release-timings artifact.")
