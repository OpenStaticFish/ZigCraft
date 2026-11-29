"""Restrict visual diagnoses to Markdown without model-supplied links or images."""

import argparse
import re
import sys
from pathlib import Path

from opencode_discussion_markdown import ReplyHTML, github_preview


LINK_OR_MEDIA = re.compile(r"<(?:a|img|picture|video|audio|source)\b", re.IGNORECASE)


def literal_block(text):
    # A closing fence must be on its own line and at least as long as the opener.
    fences = []
    for character in ("~", "`"):
        closing = re.compile(rf" {{0,3}}({character}+)[ \t]*")
        lengths = (len(match[1]) for line in text.splitlines() if (match := closing.fullmatch(line)))
        fences.append(character * max(3, max(lengths, default=0) + 1))
    fence = min(fences, key=len)
    if not text.endswith("\n"):
        text += "\n"
    # Exceptionally long fence lines can push the body over GitHub's size limit.
    if len(text) + 2 * len(fence) > 60_000:
        # Indent even Unicode whitespace lines, which Markdown may treat as prose.
        text = text.replace("\r\n", "\n").replace("\r", "\n")
        return re.sub(r"(?m)^(?!\Z)", "    ", text)
    return f"{fence}\n{text}{fence}\n"


def restrict_markdown(diagnosis, render):
    rendered = render(diagnosis)
    if not rendered.strip() or LINK_OR_MEDIA.search(rendered) or ReplyHTML(rendered).changed:
        return literal_block(diagnosis)
    return diagnosis


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--repository")
    mode.add_argument("--literal", action="store_true")
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    text = args.path.read_bytes().decode("utf-8", errors="replace")
    if args.literal:
        sys.stdout.write(literal_block(text))
    else:
        sys.stdout.write(restrict_markdown(text, lambda source: github_preview(args.repository, source)))
