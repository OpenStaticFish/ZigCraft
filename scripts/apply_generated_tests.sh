#!/usr/bin/env bash
# Inspect the actual tree delta on a fresh index in both validation and
# publication. The trusted checkout never contains a proposed test.
set -euo pipefail
export LC_ALL=C

patch="$RUNNER_TEMP/proposal/opencode-tests.patch"
[[ -f "$patch" && ! -L "$patch" && $(wc -c < "$patch") -le 131072 ]]
IFS= read -r header < "$patch"
[[ "$header" =~ ^Module:\ ([a-z0-9/-]+)$ ]]
module=${BASH_REMATCH[1]}
input=$(jq -r '.inputs.module // ""' "$GITHUB_EVENT_PATH")
[[ -z "$input" || "$module" == "$input" ]]
selection="$RUNNER_TEMP/test-selection"
INPUT_MODULE="$module" GITHUB_OUTPUT="$selection" bash scripts/select_test_writer_module.sh
root=$(sed -n 's/^test_root=//p' "$selection")
[[ "$root" =~ ^crates/[a-z0-9-]+/tests$ ]]

export GIT_INDEX_FILE="$RUNNER_TEMP/opencode-test-index"
git read-tree HEAD
git apply --cached --whitespace=error "$patch" 2>/dev/null
# Only one new Cargo-discovered test target. Exclude changes to existing
# tests, helpers, build scripts, manifests, symlinks and executable files.
delta=$(git diff --cached --no-renames --name-status HEAD)
[[ "$delta" == $'A\t'"$root/"* ]]
path=${delta#*$'\t'}
[[ "$path" =~ ^crates/[a-z0-9-]+/tests/regression_[a-z0-9_]+\.rs$ ]]
[[ "$(git ls-files -s -- "$path")" == "100644 "* ]]
[[ "$(git diff --cached --numstat HEAD -- "$path")" =~ ^[1-9][0-9]*[[:space:]]0[[:space:]] ]]
git cat-file blob ":$path" > "$RUNNER_TEMP/proposed-test.rs"

# Check the promised shape before compilation. The isolated test harness later
# verifies that each named function was discovered, executed and passed.
names="$RUNNER_TEMP/test-names"
awk '
    want_name {
        if ($0 !~ /^fn [a-z][a-z0-9_]*\(\)( -> [^{]+)? \{$/) exit 1
        name = $2
        sub(/\(\)$/, "", name)
        if (length(name) > 120 || seen[name]++) exit 1
        print name
        want_name = 0
        next
    }
    /^#\[test\]$/ { want_name = 1; next }
    /#\[(ignore|should_panic|test)/ { exit 1 }
    END { if (want_name) exit 1 }
' "$RUNNER_TEMP/proposed-test.rs" > "$names"
count=$(wc -l < "$names")
[[ "$count" -ge 3 && "$count" -le 8 ]]
printf '%s\n' "$path" > "$RUNNER_TEMP/test-path"
printf 'tree=%s\nmodule=%s\n' "$(git write-tree)" "$module" >> "$GITHUB_OUTPUT"
