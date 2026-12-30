#!/usr/bin/env bash
set -euo pipefail

bash scripts/authorize_source_task.sh
work=$(mktemp -d "$RUNNER_TEMP/test-writer.XXXXXXXX")
BASE_BRANCH=dev GITHUB_OUTPUT="$work/existing" bash scripts/check_existing_test_prs.sh
if grep -qx 'skip=true' "$work/existing"; then exit 0; fi
input=$(jq -r '.inputs.module // ""' "$GITHUB_EVENT_PATH")
INPUT_MODULE="$input" GITHUB_OUTPUT="$work/selection" bash scripts/select_test_writer_module.sh
module=$(sed -n 's/^module=//p' "$work/selection")
paths=$(sed -n 's/^scan_paths=//p' "$work/selection")
test_root=$(sed -n 's/^test_root=//p' "$work/selection")
[[ "$(git rev-parse HEAD)" == "$GITHUB_SHA" && -z "$(git status --porcelain)" ]]
{
    cat .agents/skills/test-writer/SKILL.md
    sed "s|\\\$MODULE|$module|g; s|\\\$SCAN_PATHS|$paths|g; s|\\\$TEST_ROOT|$test_root|g" .github/prompts/test-writer.md
} | env -u GH_TOKEN opencode-ci > "$work/summary"
{
    printf '## Test writer: %s\n\n' "$module"
    head -c 16384 "$work/summary" | sed -e 's/@/＠/g' -e 's/^/    /'
} >> "$GITHUB_STEP_SUMMARY"

# Include newly authored tests as well as edits. The validation and publication
# jobs independently apply the patch to fresh trusted indexes and check paths.
if [[ -d "$test_root" ]]; then
    git add --intent-to-add -- "$test_root"
fi
if git diff --quiet HEAD && [[ -z "$(git ls-files --others --exclude-standard)" ]]; then
    echo 'No tests proposed.'
    exit 0
fi
[[ -z "$(git ls-files --others --exclude-standard)" ]]
if ! git diff --quiet HEAD -- . ":(exclude,glob)$test_root/regression_*.rs"; then
    echo 'Test writer modified a non-test file.' >&2
    exit 1
fi
{
    printf 'Module: %s\n\n' "$module"
    git diff --no-ext-diff --no-renames HEAD
} > "$RUNNER_TEMP/opencode-tests.patch"
