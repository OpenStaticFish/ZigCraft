#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == --preflight ]]; then
    # Read-only replay detection uses the current trusted checkout on stale retries.
    bash scripts/authorize_source_task.sh --read-only-replay
else
    bash scripts/authorize_source_task.sh
fi

evidence="$RUNNER_TEMP/visual-evidence"
case "$CAPTURE_RESULT" in
    success)
        failure_class=menu-appearance
        ;;
    failure)
        failure_class=$VISUAL_FAILURE_CLASS
        case "$failure_class" in
            setup-error|devenv-setup-error|weston-setup-error|lavapipe-setup-error|\
            capture-failed|comparison-error|black-golden|black-actual|rmse-mismatch|cleanup-error) ;;
            *) echo "Expected a recognized visual failure class." >&2; exit 1 ;;
        esac
        ;;
    *)
        echo "Expected a completed deterministic capture job." >&2
        exit 1
        ;;
esac

issues="repos/$GITHUB_REPOSITORY/issues"
bot='github-actions[bot]'
class_marker="<!-- visual-test-class: $failure_class -->"
# A retry can capture a new artifact, but it still belongs to the same workflow run.
run_marker="<!-- visual-test-evidence: $GITHUB_RUN_ID -->"
find_tracker() {
    local trackers issue state comments already_published replay
    open_tracker=
    published=false
    trackers=$(gh api --method GET --paginate "$issues" -f "creator=$bot" -f state=all -F per_page=100 |
        jq -r --arg class "$class_marker" --arg run "$run_marker" '
            .[] | select(.pull_request == null)
            | ((.body // "") | split("\n")) as $lines
            | select($lines[0] == $class)
            | [.number, .state, .comments, ($lines[1] == $run)] | @tsv')

    while IFS=$'\t' read -r issue state comments already_published; do
        [[ -n "$issue" ]] || continue
        if [[ "$already_published" == true ]]; then
            published=true
            break
        fi
        if (( comments > 0 )); then
            replay=$(gh api --paginate "$issues/$issue/comments?per_page=100" |
                jq -r --arg bot "$bot" --arg run "$run_marker" '
                    .[] | select(.user.login == $bot and ((.body // "") | split("\n") | .[0] == $run))
                    | .id')
            if [[ -n "$replay" ]]; then
                published=true
                break
            fi
        fi
        if [[ "$state" == open && -z "$open_tracker" ]]; then
            open_tracker=$issue
        fi
    done <<< "$trackers"
}

find_tracker
if [[ "$published" == false ]]; then
    # Rerunning only the publisher can reuse an artifact from an earlier attempt.
    if [[ ! "$VISUAL_ARTIFACT" =~ ^visual-evidence-([0-9]+)-([0-9]+)$ || "${BASH_REMATCH[1]}" != "$GITHUB_RUN_ID" ]]; then
        echo "Expected a visual evidence artifact for this run." >&2
        exit 1
    fi
    run_url="$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/attempts/${BASH_REMATCH[2]}"
fi
if [[ "${1:-}" == --preflight ]]; then
    if [[ "$published" == false && "$(git rev-parse HEAD)" != "$GITHUB_SHA" ]]; then
        echo "Stale run has no previously published evidence for this failure class." >&2
        exit 1
    fi
    printf 'published=%s\n' "$published" >> "$GITHUB_OUTPUT"
    exit 0
fi
[[ "$published" == false ]] || exit 0

[[ -d "$evidence" ]] || { echo "Expected downloaded visual evidence." >&2; exit 1; }
prompt="$RUNNER_TEMP/visual-prompt.md"
answer="$RUNNER_TEMP/visual-answer.txt"
pass='VISUAL TEST PASSED: Menu screenshot looks correct'
diagnose() {
    local -a attachments=()
    if [[ "$CAPTURE_RESULT" == success ]]; then
        test -s "$evidence/screenshot.png"
        attachments=(--file "$evidence/screenshot.png")
        cat .github/prompts/visual-test-verify.md > "$prompt"
        cat >> "$prompt" <<EOF

CI delivery: inspect the attached screenshot.png directly. Do not execute a command,
edit files, or file an issue. If every check passes, return exactly this single line:
$pass
Otherwise return the issue description as text: name the failed check, the
expected appearance and what is actually visible. The CI publisher files the issue.
Use Markdown for emphasis, lists, quotes, and code. Do not add links or images;
the publisher supplies the workflow link.
EOF
    else
        sed "s|\\\$WORKFLOW_URL|$run_url|g" .github/prompts/visual-test-diagnose.md > "$prompt"
        for log in outcomes.txt build-output.log comparison.log weston.log; do
            if [[ -f "$evidence/$log" ]]; then
                printf '\n--- %s (tail) ---\n' "$log" >> "$prompt"
                tail -c 16384 "$evidence/$log" >> "$prompt"
            fi
        done
    fi

    if ! timeout --kill-after=10s 10m opencode-ci "${attachments[@]}" < "$prompt" > "$answer" ||
        ! grep -q '[^[:space:]]' "$answer" || (( $(wc -c < "$answer") > 32768 )); then
        echo "Visual inference did not return a usable diagnosis." >&2
        : > "$answer"
    fi
}
if [[ "${1:-}" == --without-inference ]]; then
    : > "$answer"
else
    diagnose
fi
if [[ "$CAPTURE_RESULT" == success ]]; then
    [[ -s "$answer" ]] || exit 1
    if [[ $(cat "$answer") == "$pass" ]]; then
        echo "$pass"
        exit 0
    fi
fi

# A maintainer may close a tracker while the model is running.
find_tracker
[[ "$published" == false ]] || exit 0

body="$RUNNER_TEMP/visual-publication.md"
{
    if [[ -z "$open_tracker" ]]; then
        printf '%s\n' "$class_marker"
    fi
    printf '%s\n\n' "$run_marker"
    printf 'Menu capture at %s · [Workflow run](%s)\n\n' "$GITHUB_SHA" "$run_url"
    if [[ "$CAPTURE_RESULT" == failure && ( ! -s "$answer" || $(cat "$answer") == "$pass" ) ]]; then
        printf 'Deterministic visual check failed: %s.\n' "$failure_class"
        printf 'No model diagnosis was available for this failure.\n'
        if [[ -f "$evidence/outcomes.txt" ]]; then
            printf '\n'
            tail -c 16384 "$evidence/outcomes.txt" |
                python3 scripts/opencode_visual_markdown.py --literal /dev/stdin
        fi
    else
        python3 scripts/opencode_visual_markdown.py --repository "$GITHUB_REPOSITORY" "$answer"
    fi
} > "$body"
bash scripts/authorize_source_task.sh
if [[ -n "$open_tracker" ]]; then
    gh issue comment "$open_tracker" --repo "$GITHUB_REPOSITORY" --body-file "$body"
else
    gh issue create --repo "$GITHUB_REPOSITORY" --label visual-test \
        --title "[Visual Test] Menu: ${failure_class//-/ }" --body-file "$body"
fi
