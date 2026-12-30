#!/usr/bin/env bash
# Test the index and discovery guard in a disposable repository. Never compile
# the proposed examples, invoke inference or publish the resulting tree.
set -euo pipefail

root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
mkdir -p "$root/scripts" "$root/crates/game/src" "$root/crates/game/tests"
cp scripts/{apply_generated_tests,github_actions_common,select_test_writer_module}.sh "$root/scripts/"
cd "$root"
git init -q -b fixture
touch crates/game/src/{lib,inventory,player}.rs
touch crates/game/tests/existing.rs
git add scripts crates
git -c user.name=fixture -c user.email=fixture@example.invalid commit -q -s -m 'test: create trusted fixture'
export GITHUB_EVENT_PATH="$root/.git/event.json"
printf '%s\n' '{"inputs":{"module":"game"}}' > "$GITHUB_EVENT_PATH"

check_proposal() {
    local outcome=$1 path=$2
    export RUNNER_TEMP
    RUNNER_TEMP=$(mktemp -d "$root/.git/job.XXXXXX")
    export GITHUB_OUTPUT="$RUNNER_TEMP/output"
    mkdir -p "$RUNNER_TEMP/proposal" "$(dirname "$path")"
    cat > "$path"
    git add "$path"
    {
        printf 'Module: game\n\n'
        git diff --cached --binary
    } > "$RUNNER_TEMP/proposal/opencode-tests.patch"
    if bash scripts/apply_generated_tests.sh; then
        [[ "$outcome" == accept ]]
        grep -qx "tree=$(git write-tree)" "$GITHUB_OUTPUT"
        [[ $(wc -l < "$RUNNER_TEMP/test-names") -eq 3 ]]
    else
        [[ "$outcome" == reject ]]
    fi
    git restore --staged -- "$path"
    if git ls-files --error-unmatch "$path" >/dev/null 2>&1; then
        git restore -- "$path"
    else
        rm -f -- "$path"
    fi
}

valid='#[test]
fn first_case() {
}
#[test]
fn second_case() {
}
#[test]
fn third_case() {
}'
test_file=crates/game/tests/regression_example.rs
check_proposal accept "$test_file" <<< "$valid"
check_proposal reject crates/game/src/lib.rs <<< "$valid"
check_proposal reject crates/game/tests/existing.rs <<< "$valid"
check_proposal reject crates/world/tests/regression_example.rs <<< "$valid"
check_proposal reject crates/game/tests/helpers/regression_example.rs <<< "$valid"
check_proposal reject "$test_file" <<< "${valid/second_case/first_case}"
check_proposal reject "$test_file" <<< "${valid/first_case/Uppercase}"
check_proposal reject "$test_file" <<< $'#[ignore]\n'"$valid"
check_proposal reject "$test_file" <<< $'#[test]\nfn alone() {\n}'
echo 'Cargo test proposal checks passed.'
