# Craftination review cutover

Both repository switches default off. Keep the Actions `ai-merge-gate`
requirement (App 15368) throughout verification. The shared reviewer posts
`ai-review` and `staticfish-verdict`; neither replaces a required check.

1. Verify `run.yml`, `verify.yml` and `squash.yml` on StaticFish AI `main`
   before publishing callers. Protect the `staticfish` environment for `dev`
   only. Check `STATICFISH_APP_ID` (5960859), `STATICFISH_APP_PRIVATE_KEY`,
   `STATICFISH_PROXY_URL` and `CLI_PROXY_API_KEY`. Confirm the App has no
   bypass and that its bot user is 362172316. Review needs contents read,
   PR and statuses write; squash requests only contents write. Actions
   evidence uses the caller token.
2. Verify separate Tailscale trusts for `pull_request_target` and
   `workflow_dispatch`, bound to `staticfish-review.yml@refs/heads/dev`,
   shared `run.yml@refs/heads/main`, environment `staticfish` and
   `tag:opencode-ci`. Check `STATICFISH_TS_CLIENT_ID`, `STATICFISH_TS_AUDIENCE`,
   `STATICFISH_TS_DISPATCH_CLIENT_ID` and `STATICFISH_TS_DISPATCH_AUDIENCE`.
   Preserve the existing OpenCode trust for other tasks.
3. Require the observed Actions DCO `signed-off-by` check independently.
   Retain build, unit-test and all other protections. Drain legacy reviews
   before enabling `STATICFISH_REVIEW_ENABLED` in a controlled window.
   This stops the legacy publisher, so fresh PRs will remain blocked by the
   old required gate during verification. Keep squash off.
4. On a fresh test PR, confirm the actual Actions check name and source
   (expected `StaticFish / verify`), successful evidence, rejection of
   missing or blocking evidence, and no second report on CI rerun.
   A skipped job is insufficient evidence. Before retiring the old gate,
   remove the verifier's rollout switch condition for PRs so disabling a
   variable cannot skip required verification. Require the observed verifier
   and strict up-to-date checks before any approved legacy gate retirement.
5. Only after verifying protection and a successful cutover, enable
   `STATICFISH_SQUASH_ENABLED`. Disable it to stop new squash requests.
   Keep verification required. For a changed base, dispatch review on `dev`
   with the PR number and exact head SHA, then refresh Build and DCO.
