"""Restrict visual diagnoses to Markdown without model-supplied links or images."""

import re
import sys
from pathlib import Path

from opencode_discussion_markdown import AT_SIGN


# GitHub Markdown supports inline/reference links and images, angle-bracket
# autolinks and HTML, and bare web URLs. Escape their opening syntax.
LINK_OPEN = re.compile(r"(\\*)([\[<])")
WEB_ADDRESS = re.compile(r"https?(?=://)|www(?=\.)", re.IGNORECASE)


def escape_link_open(match):
    backslashes, opener = match.groups()
    if len(backslashes) % 2:
        return match[0]
    return backslashes + "\\" + opener


def restrict_markdown(diagnosis):
    diagnosis = AT_SIGN.sub("＠", diagnosis)
    diagnosis = LINK_OPEN.sub(escape_link_open, diagnosis)
    return WEB_ADDRESS.sub(r"\g<0>\\", diagnosis)


if __name__ == "__main__":
    diagnosis = Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
    sys.stdout.write(restrict_markdown(diagnosis))
