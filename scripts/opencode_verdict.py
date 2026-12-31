"""Validate one complete verdict without rounding numbers or losing duplicate keys."""

import json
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


if __name__ == "__main__":
    print(decision(sys.stdin.read(), sys.argv[1]))
