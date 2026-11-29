#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 ]]; then
    printf 'Usage: %s actual.png golden.png [diff.png]\n' "$0" >&2
    exit 2
fi

actual=$1
golden=$2
diff=${3:-visual-diff.png}
tolerance=${VISUAL_DIFF_RMSE_TOLERANCE:-0.015}
# ImageMagick can emit scientific notation for small nonzero values.
number='[0-9]+([.][0-9]+)?([eE][+-]?[0-9]+)?'

record_failure() {
    if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
        printf 'failure_class=%s\n' "$1" >> "$GITHUB_OUTPUT"
    fi
}

if [[ ! -s "$actual" ]]; then
    printf 'Actual screenshot missing: %s\n' "$actual" >&2
    record_failure capture-failed
    exit 2
fi

if [[ ! -f "$golden" ]]; then
    printf 'Golden screenshot missing: %s\n' "$golden" >&2
    exit 2
fi

require_non_black_image() {
    local image=$1
    local label=$2
    local failure_class=$3
    local mean
    mean=$(magick "$image" -colorspace RGB -format '%[fx:mean]' info:)
    if [[ ! "$mean" =~ ^$number$ ]]; then
        printf 'Could not read the mean for %s: %s\n' "$label" "$mean" >&2
        exit 2
    fi
    if awk -v value="$mean" 'BEGIN { exit !(value <= 0.0001) }'; then
        printf '%s is effectively black (mean %s); refusing an invalid visual comparison\n' "$label" "$mean" >&2
        record_failure "$failure_class"
        exit 1
    fi
}

# A black baseline can make the test look healthy while proving nothing about
# menu composition. Validate both inputs before calculating their difference.
require_non_black_image "$golden" "Golden screenshot" black-golden
require_non_black_image "$actual" "Actual screenshot" black-actual

status=0
metric_output=$(magick compare -metric RMSE "$golden" "$actual" "$diff" 2>&1) || status=$?
# compare reports non-identical images with exit status 1 even within tolerance.
metric_pattern="^${number}[[:blank:]]+\\(($number)\\)[[:space:]]*$"
if (( status > 1 )) || [[ ! "$metric_output" =~ $metric_pattern ]]; then
    printf 'Could not calculate visual RMSE (ImageMagick exit %s): %s\n' "$status" "$metric_output" >&2
    exit 2
fi
normalized=${BASH_REMATCH[3]}
if awk -v value="$normalized" 'BEGIN { exit !(value > 1) }'; then
    printf 'Normalized visual RMSE is out of range: %s\n' "$normalized" >&2
    exit 2
fi

printf 'Visual RMSE: %s (tolerance %s)\n' "$normalized" "$tolerance"

if awk -v value="$normalized" -v tolerance="$tolerance" 'BEGIN { exit !(value > tolerance) }'; then
    printf 'Visual golden diff exceeds tolerance: %s > %s\n' "$normalized" "$tolerance" >&2
    record_failure rmse-mismatch
    exit 1
fi
