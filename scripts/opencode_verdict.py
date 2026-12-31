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


def decision(text, head):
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
    if verdict["critical_issues"] or verdict["high_priority_issues"]:
        return "failure"
    return "success"


def validate_prose(text, head):
    marker = f"Review complete: {head}"
    lines = text.rstrip().splitlines()
    if not lines or lines[-1] != marker or text.count("Review complete:") != 1:
        raise ValueError("missing or misplaced completion marker")
    sections = re.split(r"^## ", "\n".join(lines[:-1]), flags=re.MULTILINE)[1:]
    required = ("Summary", "Review Metadata", "Critical Issues", "High Priority Issues",
                "Medium Priority Issues", "Low Priority Suggestions", "SOLID Principles Score",
                "Final Assessment")
    for title in required:
        if not sections:
            raise ValueError("missing review section")
        heading, _, body = sections.pop(0).partition("\n")
        if title not in heading or not body.strip():
            raise ValueError("incomplete review section")


if __name__ == "__main__":
    validate_prose(Path(sys.argv[2]).read_text(), sys.argv[1])
    print(decision(sys.stdin.read(), sys.argv[1]))
