# Craftination review cutover

Both repository switches default off. Keep the Actions `ai-merge-gate`
requirement (App 15368) throughout verification. The shared reviewer posts
`ai-review` and `staticfish-verdict`; neither replaces a required check.

1. Verify `run.yml`, `verify.yml` and `squash.yml` on StaticFish AI `main`
   before publishing callers. Protect the `staticfish` environment for `dev`
   only. Store the approved inference-only HTTPS endpoint in the protected
   environment secret `CRAFTINATION_REVIEW_PROXY_URL`.
   Before enrollment, the shared workflow checks its exact UTF-8 bytes
   against a fixed SHA-256 digest.
   Keep the URL out of logs and source. Store `CRAFTINATION_REVIEW_PROXY_KEY`
   only in that environment.
   Verify both secrets are absent at repository and organization scope.
   Never inherit secrets or pass either proxy credential from the caller.
   Check `STATICFISH_APP_ID` (5960859) and
   `STATICFISH_APP_PRIVATE_KEY`. Confirm the App has no
   bypass and that its bot user is 362172316. Review needs contents read,
   PR and statuses write; squash requests only contents write. Actions
   evidence uses the caller token.
2. Verify separate Tailscale trusts for `pull_request_target` and
   `workflow_dispatch`, bound to `staticfish-review.yml@refs/heads/dev`,
   shared `run.yml@refs/heads/main`, environment `staticfish` and
   `tag:craftination-review-ci`. Check `STATICFISH_TS_CLIENT_ID`, `STATICFISH_TS_AUDIENCE`,
   `STATICFISH_TS_DISPATCH_CLIENT_ID` and `STATICFISH_TS_DISPATCH_AUDIENCE`.
   Preserve the existing OpenCode trust for other tasks.
3. Require the observed Actions DCO `signed-off-by` check independently.
   Retain build, unit-test and all other protections. Keep both global
   switches off for the isolated pilot below.
4. On the pilot PR, confirm the actual Actions check name and source
   (expected `StaticFish / verify`), successful evidence, rejection of
   missing or blocking evidence, and no second report on CI rerun.
   A skipped job is insufficient evidence. Drain legacy reviews before
   enabling `STATICFISH_REVIEW_ENABLED` in a controlled window. This stops
   the legacy publisher, so fresh PRs remain blocked by the old required
   gate until cutover. Require the protected `craftination-required-review.yml`
   from StaticFish AI `main` and the observed `staticfish-verdict` from App
   5960859 alongside strict up-to-date CI and DCO. Verify a PR changing its
   own Build caller cannot satisfy the external workflow requirement. Retire
   the duplicate pilot verifier only after the external workflow is proven.
   Keep the legacy gate until all replacement requirements are verified.
   With squash disabled, confirm a successful external verification triggers
   the `observe` job in Protected squash. Compare the triggering run's
   attempt, PR, head and base with the Actions API. If the event is missing
   or unusable, retain the Build verifier and rerun Build after late approval.
   Build reuses the report for an unchanged revision.
5. Only after verifying protection and a successful cutover, enable
   `STATICFISH_SQUASH_ENABLED`. Disable it to stop new squash requests.
   Keep verification required. For a changed base, dispatch review on `dev`
   with the PR number and exact head SHA, then refresh Build and DCO.

## Rollback after cutover

Disable squash and let active attempts finish. Restore the Actions-sourced
`ai-merge-gate` requirement before disabling shared review and clearing the
pilot variables. Verify OpenCode publishes a successful gate on a fresh
revision before retiring the replacement requirements through rules review.
Keep strict CI, DCO and branch protections throughout. If either reviewer
cannot be verified, keep merges blocked.

## Isolated pilot

1. Set `STATICFISH_PILOT=probe` before opening a same-repository PR from
   `ci/staticfish-pilot` to `dev`. Only that branch is excluded from the
   automatic legacy review. Its missing legacy gate prevents a merge.
2. Set `STATICFISH_PILOT_PR` to the PR number. Dispatch StaticFish review
   on `dev` with `probe=true` and no PR number or head SHA.
   Confirm the shared inference job passed for both events with audience
   `staticfish-review-probe`. Share only run links and pass/fail results.
   This checks claims before enrollment; it cannot validate network access.
3. Once both trusts and their environment variables are verified, set
   `STATICFISH_PILOT=review` and push a signed pilot change. Check one
   published report, rerun Build and verify reuse. A manual review requires
   `probe=false`, the configured pilot number and the current head SHA.
4. To stop the pilot, clear both pilot variables and leave the global
   switches off. Allow active jobs to finish before restarting legacy review.
