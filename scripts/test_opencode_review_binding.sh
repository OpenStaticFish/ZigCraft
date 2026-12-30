#!/usr/bin/env bash
# Exercise the trusted OpenCode review entry point without submitting real statuses.
set -euo pipefail
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
export GITHUB_REPOSITORY=OpenStaticFish/Craftination GITHUB_ACTOR=writer GITHUB_TRIGGERING_ACTOR=writer
export GITHUB_SERVER_URL=https://github.com GITHUB_RUN_ID=1 GITHUB_RUN_ATTEMPT=1
export GITHUB_EVENT_NAME=workflow_run GITHUB_EVENT_PATH="$fixture/event" GITHUB_OUTPUT="$fixture/output"
export GITHUB_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
export TEST_MERGE=1111111111111111111111111111111111111111
head=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
echo "{\"workflow_run\":{\"head_sha\":\"$head\",\"head_branch\":\"feature/change\",\"pull_requests\":[]}}" > "$GITHUB_EVENT_PATH"
cat > "$fixture/gh" <<'EOF'
#!/usr/bin/env bash
set -eu
echo "$*" >> "$GITHUB_OUTPUT.calls"
case "$*" in
    *'/pulls -f state=open -f base=dev -f head=OpenStaticFish:feature/change') cat "$GITHUB_OUTPUT.list" ;;
    *'/pulls?state=open&base=dev&per_page=100') cat "$GITHUB_OUTPUT.list" ;;
    *'/collaborators/writer/permission') echo '{"permission":"write"}' ;;
    *'/pulls/42'|*'/pulls/43')
        if [[ -f $GITHUB_OUTPUT.preparing ]]; then
            mv "$GITHUB_OUTPUT.preparing" "$GITHUB_OUTPUT.observed"
            jq '.merge_commit_sha=null' "$GITHUB_OUTPUT.pr"
        else
            cat "$GITHUB_OUTPUT.pr"
        fi ;;
    *'/git/ref/heads/dev --jq .object.sha') echo "${LIVE_BASE:-$GITHUB_SHA}" ;;
    *'/git/ref/pull/'*'/merge --jq .object.sha') jq -r .merge_commit_sha "$GITHUB_OUTPUT.pr" ;;
    *'/git/commits/'*) jq '{parents:[{sha:.base.sha},{sha:.head.sha}]}' "$GITHUB_OUTPUT.pr" ;;
    *'/actions/runs/1/attempts/2 --jq .status') echo "${ATTEMPT_STATE:-in_progress}" ;;
    *'/compare/'*) exit 23 ;;
    *'/commits/'*'/status') cat "$GITHUB_OUTPUT.gate" ;;
    *'/statuses/'*) echo "$*" >> "$GITHUB_OUTPUT.status" ;;
    *) exit 2 ;;
esac
EOF
chmod +x "$fixture/gh"
export PATH="$fixture:$PATH"
jq -n --arg repo "$GITHUB_REPOSITORY" --arg sha "$head" '{
  number:42,state:"open",draft:false,user:{login:"writer"},merge_commit_sha:env.TEST_MERGE,
  base:{ref:"dev",sha:env.GITHUB_SHA,repo:{full_name:$repo}},head:{sha:$sha,repo:{full_name:$repo}}
}' > "$GITHUB_OUTPUT.pr"
for edit in '.draft=true' '.head.sha="stale"' '.head.repo.full_name="fork/repo"' '.user.login="dependabot[bot]"'; do
    jq "[$edit]" "$GITHUB_OUTPUT.pr" > "$GITHUB_OUTPUT.list"
    bash scripts/opencode_review.sh bind
    [[ ! -e $GITHUB_OUTPUT && ! -e $GITHUB_OUTPUT.status ]]
done
jq '[.]' "$GITHUB_OUTPUT.pr" > "$GITHUB_OUTPUT.list"
touch "$GITHUB_OUTPUT.preparing"
bash scripts/opencode_review.sh bind
[[ -f $GITHUB_OUTPUT.observed ]]
grep -qx 'number=42' "$GITHUB_OUTPUT"
[[ ! -e $GITHUB_OUTPUT.status ]]

# Stop at the mocked diff request; only the pinned base and head may be used.
REVIEW_NUMBER=$(sed -n 's/^number=//p' "$GITHUB_OUTPUT")
REVIEW_MERGE_SHA=$(sed -n 's/^merge_sha=//p' "$GITHUB_OUTPUT")
export REVIEW_NUMBER REVIEW_MERGE_SHA
[[ $REVIEW_MERGE_SHA == "$TEST_MERGE" ]]
for mode in bind pending; do
    if LIVE_BASE=dddddddddddddddddddddddddddddddddddddddd bash scripts/opencode_review.sh "$mode"; then
        echo "Accepted a superseded dev revision in $mode" >&2
        exit 1
    fi
    [[ ! -e $GITHUB_OUTPUT.status ]]
done
bash scripts/opencode_review.sh pending
grep -Fq "/statuses/$TEST_MERGE -f context=ai-merge-gate -f state=pending" "$GITHUB_OUTPUT.status"
result=0
bash scripts/opencode_review.sh || result=$?
[[ $result == 23 ]]
[[ $(tail -1 "$GITHUB_OUTPUT.calls") == "api -H Accept: application/vnd.github.diff repos/$GITHUB_REPOSITORY/compare/$GITHUB_SHA...$head" ]]

# A push between binding and inference must stop at the live PR lookup.
jq '.[0] | .head.sha="cccccccccccccccccccccccccccccccccccccccc"' "$GITHUB_OUTPUT.list" > "$GITHUB_OUTPUT.pr"
: > "$GITHUB_OUTPUT.calls"
if bash scripts/opencode_review.sh; then
    echo "Accepted a superseded PR head" >&2
    exit 1
fi
[[ $(tail -1 "$GITHUB_OUTPUT.calls") == "api repos/$GITHUB_REPOSITORY/pulls/42" ]]
[[ $(wc -l < "$GITHUB_OUTPUT.status") == 1 ]]

# A delayed fallback must not overwrite another attempt or a final verdict.
jq '.[0]' "$GITHUB_OUTPUT.list" > "$GITHUB_OUTPUT.pr"
gate="$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/1/attempts"
target="#review-42-$GITHUB_SHA-$head"
grep -Fq "target_url=$gate/1$target" "$GITHUB_OUTPUT.status"
for attempt in 1 2; do
    jq -n --arg url "$gate/$attempt$target" \
        '{statuses:[{context:"ai-merge-gate", target_url:$url, state:"pending"}]}' > "$GITHUB_OUTPUT.gate"
    : > "$GITHUB_OUTPUT.status"
    LIVE_BASE=dddddddddddddddddddddddddddddddddddddddd bash scripts/opencode_review.sh failed
    if [[ $attempt == 1 ]]; then
        grep -Fq 'state=failure -f description=Base advanced' "$GITHUB_OUTPUT.status"
    else
        [[ ! -s $GITHUB_OUTPUT.status ]]
    fi
done
for entry in '2 success' '2 pending' '1 success' '1 failure' '1 pending'; do
    read -r attempt state <<< "$entry"
    jq -n --arg url "$gate/$attempt$target" --arg state "$state" \
        '{statuses:[{context:"ai-merge-gate", target_url:$url, state:$state}]}' > "$GITHUB_OUTPUT.gate"
    : > "$GITHUB_OUTPUT.status"
    bash scripts/opencode_review.sh failed
    if [[ $entry == '1 pending' ]]; then
        grep -Fq 'context=ai-merge-gate -f state=failure' "$GITHUB_OUTPUT.status"
    else
        [[ ! -s $GITHUB_OUTPUT.status ]]
    fi
done

# A cancelled owner cannot finish its pending claim after a failed retry.
jq -n --arg url "$gate/2$target" \
    '{statuses:[{context:"ai-merge-gate", target_url:$url, state:"pending"}]}' > "$GITHUB_OUTPUT.gate"
: > "$GITHUB_OUTPUT.status"
ATTEMPT_STATE=completed bash scripts/opencode_review.sh failed
grep -Fq 'context=ai-merge-gate -f state=failure' "$GITHUB_OUTPUT.status"

# Setup can fail before publishing pending. Neither a different review
# target nor a legacy status proves this exact PR/base/head was reviewed.
for suffix in "" "#review-42-$head-$head" "#review-43-$GITHUB_SHA-$head" "#review-42-$GITHUB_SHA-$GITHUB_SHA"; do
    jq -n --arg url "$gate/2$suffix" \
        '{statuses:[{context:"ai-merge-gate", target_url:$url, state:"success"}]}' > "$GITHUB_OUTPUT.gate"
    : > "$GITHUB_OUTPUT.status"
    bash scripts/opencode_review.sh failed
    grep -Fq 'context=ai-merge-gate -f state=failure' "$GITHUB_OUTPUT.status"
done
echo '{"statuses":[]}' > "$GITHUB_OUTPUT.gate"
: > "$GITHUB_OUTPUT.status"
bash scripts/opencode_review.sh failed
grep -Fq 'context=ai-merge-gate -f state=failure' "$GITHUB_OUTPUT.status"

# PR 42 already passed before PR 43 opened with the same branch head.
# The new PR must claim its own merge commit, leaving 42's result intact.
second=2222222222222222222222222222222222222222
jq -n --arg url "$gate/1$target" \
    '{statuses:[{context:"ai-merge-gate", target_url:$url, state:"success"}]}' > "$GITHUB_OUTPUT.gate"
jq --arg second "$second" '[.], [(.number=43 | .merge_commit_sha=$second)]' "$GITHUB_OUTPUT.pr" > "$GITHUB_OUTPUT.list"
for REVIEW_NUMBER in 42 43; do
    jq -s --argjson n "$REVIEW_NUMBER" '.[][] | select(.number == $n)' "$GITHUB_OUTPUT.list" > "$GITHUB_OUTPUT.pr"
    REVIEW_MERGE_SHA=$(jq -r .merge_commit_sha "$GITHUB_OUTPUT.pr")
    for mode in pending failed ""; do
        : > "$GITHUB_OUTPUT.status"
        if bash scripts/opencode_review.sh "$mode"; then exit 1; fi
        grep -Fq "/statuses/$REVIEW_MERGE_SHA -f context=ai-merge-gate -f state=failure -f description=Multiple eligible PRs" "$GITHUB_OUTPUT.status"
        [[ $(wc -l < "$GITHUB_OUTPUT.status") == 1 ]]
    done
done
jq '[.]' "$GITHUB_OUTPUT.pr" > "$GITHUB_OUTPUT.list"
: > "$GITHUB_OUTPUT.status"
bash scripts/opencode_review.sh pending
grep -Fq "/statuses/$second -f context=ai-merge-gate -f state=pending" "$GITHUB_OUTPUT.status"
if REVIEW_MERGE_SHA=$TEST_MERGE bash scripts/opencode_review.sh pending; then exit 1; fi
[[ $(wc -l < "$GITHUB_OUTPUT.status") == 1 ]]

# Even after 42 closes, GitHub can reuse its exact test merge for 43.
# Only the verdict naming the live PR and both parent revisions counts.
jq --arg merge "$TEST_MERGE" '.[0].merge_commit_sha=$merge | .[0]' "$GITHUB_OUTPUT.list" > "$GITHUB_OUTPUT.pr"
export GITHUB_EVENT_NAME=merge_preflight REVIEW_HEAD_SHA="$head"
for reviewed in 42 43; do
    jq -n --arg url "$gate/1#review-$reviewed-$GITHUB_SHA-$head" \
        '{statuses:[{context:"ai-merge-gate", state:"success", creator:{login:"github-actions[bot]"}, target_url:$url}]}' > "$GITHUB_OUTPUT.gate"
    if bash scripts/opencode_review.sh verify; then
        [[ $reviewed == 43 ]]
    else
        [[ $reviewed == 42 ]]
    fi
done
echo '{"statuses":[]}' > "$GITHUB_OUTPUT.gate"
if bash scripts/opencode_review.sh verify; then exit 1; fi
[[ $(wc -l < "$GITHUB_OUTPUT.status") == 1 ]]
