"""Validate one complete verdict without rounding numbers or losing duplicate keys."""

import json
from pathlib import Path
import re
import sys


def unique_object(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate verdict key")
    return result


def decision(text, head, prose=None):
    verdict = json.loads(text, object_pairs_hook=unique_object)
    numbers = {
        "critical_issues", "high_priority_issues", "medium_priority_issues",
        "overall_confidence_score",
    }
    if (
        not isinstance(verdict, dict)
        or verdict.keys() != numbers | {"reviewed_sha", "recommendation"}
        or verdict["reviewed_sha"] != head
        or any(type(verdict[k]) is not int or verdict[k] < 0 for k in numbers)
        or verdict["overall_confidence_score"] > 100
        or verdict["recommendation"] not in ("MERGE", "MERGE WITH FIXES", "DO NOT MERGE")
    ):
        raise ValueError("invalid review verdict")
    if prose is not None:
        validate_prose(prose, head, verdict)
    if verdict["critical_issues"] or verdict["high_priority_issues"]:
        return "failure"
    return "success"


def validate_prose(text, head, verdict):
    marker = f"Review complete: {head}"
    lines = text.rstrip().splitlines()
    if not lines or lines[-1] != marker or text.count("Review complete:") != 1:
        raise ValueError("missing or misplaced completion marker")
    sections = re.split(r"^## ", "\n".join(lines[:-1]), flags=re.MULTILINE)[1:]
    required = ("Summary", "Review Metadata", "Critical Issues", "High Priority Issues",
                "Medium Priority Issues", "Low Priority Suggestions", "SOLID Principles Score",
                "Final Assessment")
    blockers = {"Critical Issues": ("CRITICAL", "critical_issues"),
                "High Priority Issues": ("HIGH", "high_priority_issues")}
    for title in required:
        if not sections:
            raise ValueError("missing review section")
        heading, _, body = sections.pop(0).partition("\n")
        if title not in heading or not body.strip():
            raise ValueError("incomplete review section")
        if title in blockers:
            tag, field = blockers[title]
            count = verdict[field]
            # Reserve severity tags for unresolved finding headers only.
            if (len(re.findall(rf"\[{tag}\]", text, re.I)) != count or
                    len(re.findall(rf"^\*\*\[{tag}\]\*\* ", body, re.M)) != count):
                raise ValueError("blocking findings disagree with verdict")
            if not count:
                for line in body.strip().splitlines():
                    if line.strip() and not re.fullmatch(
                        r"None identified\.?|✅ \*\*\[FIXED\]\*\* .+", line.strip()
                    ):
                        raise ValueError("unexpected text in clear blocker section")


if __name__ == "__main__":
    print(decision(sys.stdin.read(), sys.argv[1], Path(sys.argv[2]).read_text()))
