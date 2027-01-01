"""Exercise the trusted review script offline with fake GitHub and model CLIs."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from opencode_verdict import decision, parse_verdict

HEAD, BASE = "a" * 40, "b" * 40
CANDIDATE = "d" * 40
TREE = "c" * 40
REPLACEMENT = "e" * 40
REPO = "OpenStaticFish/Craftination"
REVIEW_KEY = f"PR #7 {BASE} {TREE}"
RECEIPT = dict(sha=HEAD, context="ai-review", state="success", description=REVIEW_KEY,
               creator=dict(id=41898282, login="github-actions[bot]"),
               target_url=f"https://github.com/{REPO}/actions/runs/22/attempts/1")
VERDICT = dict(reviewed_sha=HEAD, critical_issues=0, high_priority_issues=0,
               medium_priority_issues=5, overall_confidence_score=1,
               recommendation="MERGE WITH FIXES")


class Verdict(unittest.TestCase):
    def test_severity(self):
        for recommendation in ("MERGE", "MERGE WITH FIXES", "DO NOT MERGE"):
            verdict = dict(VERDICT, recommendation=recommendation)
            self.assertEqual(decision(parse_verdict(json.dumps(verdict), HEAD)), "success")
            for field in ("critical_issues", "high_priority_issues"):
                self.assertEqual(decision(parse_verdict(json.dumps({**verdict, field: 1}), HEAD)), "failure")

    def test_invalid(self):
        text = json.dumps(VERDICT)
        for bad in ("", "{}", text + text, '{"critical_issues":1,' + text[1:],
                    text.replace("5,", "05,"), text.replace(HEAD, BASE)):
            with self.assertRaises(ValueError):
                parse_verdict(bad, HEAD)
        for change in (dict(extra=1), dict(critical_issues=False), dict(high_priority_issues=-1),
                       dict(medium_priority_issues=1.5), dict(overall_confidence_score=101),
                       dict(recommendation="OK")):
            with self.assertRaises(ValueError):
                parse_verdict(json.dumps({**VERDICT, **change}), HEAD)


GH = r"""#!/usr/bin/env bash
set -eu
echo "$*" >> "$FIX/log"
case "$*" in
  *collaborators*) echo '{"permission":"write"}' ;;
  *'pulls?'*) jq -s . "$FIX/pr" ;;
  *pulls/7) cat "$FIX/pr" ;;
  *check-runs*)
    jq -n '{check_runs:[{name:"build",conclusion:"success",app:{id:15368}},
      {name:"signed-off-by",conclusion:(env.SIGNOFF // "success"),app:{id:15368}},
      {name:"unit-test",conclusion:(env.UNIT // "success"),app:{id:15368}}]}' ;;
  *pulls/7/merge*) echo '{"merged":true}' ;;
  *actions/workflows/dco.yml/runs*)
    jq '{workflow_runs:[{head_sha:.head.sha,head_repository:.head.repo,
      path:".github/workflows/dco.yml",conclusion:(env.DCO // "success")}]}' "$FIX/pr" ;;
  *compare/*per_page=100)
    jq '{total_commits:1,commits:[{sha:.head.sha,parents:[.base],
      commit:{message:(env.MESSAGE // "ci: update\n\nSigned-off-by: Dev <dev@example.org>")}}]}' "$FIX/pr" ;;
  *commits/*/status)
    echo '{"statuses":[{"context":"ai-merge-gate","target_url":"newer","state":"success"}]}' ;;
  *git/ref/pull/7/merge*)
    if [[ ${DELAY:-} && ! -f "$FIX/retried" ]]; then
      touch "$FIX/retried"
      exit 1
    fi
    if [[ -n ${SECOND_REF:-} && -f "$FIX/repaired" ]]; then echo "$SECOND_REF"
    elif [[ -n ${LATE_REF:-} && -f "$FIX/released" ]]; then echo "$LATE_REF"
    else echo "${MERGE_REF:-$CANDIDATE}"; fi ;;
  *git/commits/*) jq '{parents:[.base,.head],tree:{sha:(env.TREE // env.REVIEWED_TREE)}} |
    .parents[0].sha = (env.PARENT // .parents[0].sha)' "$FIX/pr" ;;
  *actions/runs/22/attempts/1)
    jq -n '{path:(env.WORKFLOW // ".github/workflows/opencode-pr.yml"),
      event:"workflow_run",head_branch:"dev",head_sha:env.GITHUB_SHA,
      status:"completed",conclusion:(env.PRIOR_RESULT // "success")}' ;;
  *actions/runs/22/attempts/1/jobs*)
    [[ ${JOB_API:-} != error ]] || exit 1
    jq -n '{jobs:[{name:(env.JOB_NAME // "Review verdict for PR #7"),status:"completed",
      conclusion:(env.JOB_RESULT // "success"),steps:[{status:"completed",
        conclusion:(env.STEP_RESULT // "success"),
        name:(env.STEP_NAME // ("success " + env.PR_HEAD + " " + env.REVIEWED_TREE))}]}]}' ;;
  *rules/branches/dev)
    jq -n '[{type:"required_status_checks",parameters:{required_status_checks:[
      {context:"unit-test"},{context:"build"},
      {context:"signed-off-by",integration_id:(env.DCO_APP // "15368" | tonumber)},
      {context:(env.GATE // "ai-merge-gate"),integration_id:(env.APP | tonumber? // null)}
    ]}}]' ;;
  *'statuses?per_page=100')
    if [[ ${PERSIST:-} ]]; then
      sha=${2#*/commits/}
      jq -s --arg sha "${sha%%/*}" '[reverse[] | select(.sha == $sha)]' "$FIX/statuses"
    elif [[ $* == *"commits/$PR_HEAD/"* && -n ${RECEIPT:-} ]]; then
      jq -n '[{context:"ai-review", state:(env.PRIOR_STATE // "success"),
        description:env.RECEIPT, creator:{id:41898282,login:(env.SOURCE // "github-actions[bot]")},
        target_url:(env.URL // "https://github.com/OpenStaticFish/Craftination/actions/runs/22/attempts/1")}]'
    elif [[ $* == *"commits/$PR_HEAD/"* && -n ${HEAD_GATE:-} ]]; then
      jq -n '[{context:"ai-merge-gate",state:"pending",description:env.HEAD_GATE,
        creator:{id:41898282,login:"github-actions[bot]"},
        target_url:"https://github.com/OpenStaticFish/Craftination/actions/runs/22/attempts/1"}]'
    elif [[ ${MISSING:-} && $* == *"commits/$MISSING/"* ]]; then
      echo '[]'
    else
      jq -n '[{context:"ai-merge-gate", state:(env.GATE_STATE // "pending"),
      creator:{id:41898282,login:(env.SOURCE // "github-actions[bot]")},
      target_url:(env.GATE_URL // "https://github.com/OpenStaticFish/Craftination/actions/runs/1/attempts/1")}]'
    fi ;;
  *compare/*) echo 'diff --git a/a b/a' ;;
  *per_page*) echo '[]' ;;
  *issues/7/comments*) cp "${4#body=@}" "$FIX/comment" ;;
  *statuses/*)
    [[ ${2##*/} != "${FAIL_WRITE:-}" ]] || exit 1
    if [[ ${6:-} == state=success ]]; then
      if [[ -f "$FIX/released" ]]; then touch "$FIX/repaired"; fi
      touch "$FIX/released"
    fi
    if [[ ${PERSIST:-} ]]; then
      jq -cn --arg sha "${2##*/}" --arg ctx "${4#context=}" --arg state "${6#state=}" \
        --arg description "${8#description=}" --arg url "${10#target_url=}" \
        '{sha:$sha,context:$ctx,state:$state,description:$description,target_url:$url,
          creator:{id:41898282,login:"github-actions[bot]"}}' >> "$FIX/statuses"
    fi ;;
  'api graphql '*)
    [[ ${RACE:-} != reject ]] || exit 1
    if [[ ${RACE:-} == push ]]; then sed -i 's/aaaa/cccc/g' "$FIX/pr"; fi
    echo '{"data":{"enablePullRequestAutoMerge":{"pullRequest":{"autoMergeRequest":{"mergeMethod":"SQUASH"}}}}}'
    ;;
  *) exit 2 ;;
esac
"""


class Review(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.log = self.root / "log"
        self.pr = dict(number=7, node_id="PR_7", state="open", draft=False, changed_files=1,
                       user=dict(type="User", login="dev"), labels=[], auto_merge=None,
                       base=dict(ref="dev", sha=BASE, repo=dict(full_name=REPO)),
                       head=dict(sha=HEAD, repo=dict(full_name=REPO)))
        self.event = dict(workflow_run=dict(head_sha=HEAD, head_branch="ci/topic",
                          conclusion="success", run_attempt=1,
                          event="pull_request", path=".github/workflows/dco.yml",
                          actor=self.pr["user"], head_repository=self.pr["head"]["repo"]),
                          inputs=dict(pr_number="7", head_sha=HEAD))
        for name, text in (("gh", GH), ("sleep", "#!/bin/bash\nexit 0\n"),
                           ("opencode-ci", '#!/bin/bash\necho inference >> "$FIX/calls"\ncat "$FIX/result"\n')):
            path = self.root / name
            path.write_text(text)
            path.chmod(0o755)
        prose = f"""## 📋 Summary
Review prose for a CI change. No linked issues.
## 📌 Review Metadata
- **Reviewed Commit SHA:** `{HEAD}`
- **Reviewed PR:** #7
## 🔴 Critical Issues (Must Fix - Blocks Merge)
None identified.
## ⚠️ High Priority Issues (Must Fix - Blocks Merge)
None identified.
## 💡 Medium Priority Issues (Advisory)
None identified.
## ℹ️ Low Priority Suggestions (Optional)
None identified.
## 📊 SOLID Principles Score
| Principle | Score | Notes |
| Average | 8 | Isolated policy |
## 🎯 Final Assessment
### Overall Confidence Score: 1%
### Verdict:
**MERGE WITH FIXES**
Live verification pending.
"""
        self.result = f"{prose}Review complete: {HEAD}\n```json\n{json.dumps(VERDICT)}\n```\n"

    def invoke(self, *args, ok=True, **env):
        self.log.write_text("")
        for name, obj in (("event", self.event), ("pr", self.pr)):
            (self.root / name).write_text(json.dumps(obj))
        (self.root / "result").write_text(self.result)
        defaults = dict(PATH=f"{self.root}:{os.environ['PATH']}", FIX=str(self.root), APP="15368",
                        GITHUB_EVENT_PATH=str(self.root / "event"), GITHUB_EVENT_NAME="workflow_run",
                        GITHUB_REPOSITORY=REPO, GITHUB_ACTOR="dev", GITHUB_TRIGGERING_ACTOR="dev",
                        GITHUB_SERVER_URL="https://github.com", GITHUB_RUN_ID="1", GITHUB_RUN_ATTEMPT="1",
                        GITHUB_REF="refs/heads/dev", GITHUB_SHA=BASE, BOUND_PR="7", CANDIDATE=CANDIDATE,
                        PR_HEAD=HEAD, REVIEWED_TREE=TREE, GITHUB_OUTPUT=str(self.root / "output"))
        run = subprocess.run(["bash", "scripts/opencode_review.sh", *args],
                             env={**defaults, **env}, capture_output=True, text=True)
        self.assertEqual(run.returncode == 0, ok, run.stderr)
        return self.log.read_text()

    def test_review_and_publish(self):
        self.assertIn("state=pending", self.invoke("pending"))
        self.assertIn("number=7", (self.root / "output").read_text())
        self.assertNotIn("graphql", self.invoke())
        self.assertIn("Review prose", (self.root / "comment").read_text())
        self.assertIn("review-result=success", (self.root / "output").read_text())
        log = self.invoke("publish", REVIEW_RESULT="success")
        for field in ("expectedHeadOid: $head", f"head={HEAD}", "mergeMethod: SQUASH", "id=PR_7"):
            self.assertIn(field, log)
        self.assertLess(log.index("enablePullRequestAutoMerge"), log.index("state=success"))
        self.assertNotIn("pulls/7/merge", log)
        self.pr["auto_merge"] = dict(merge_method="squash")
        self.assertNotIn("graphql", self.invoke("publish", REVIEW_RESULT="success"))

    def test_protection_required_before_auto_merge(self):
        for override in (dict(GATE="other"), dict(APP="123"), dict(APP=""), dict(DCO_APP="123"),
                         dict(SOURCE="other"), dict(GITHUB_RUN_ATTEMPT="2")):
            log = self.invoke("publish", REVIEW_RESULT="success", ok=False, **override)
            self.assertNotIn("graphql", log)
            self.assertNotIn("state=success", log)
        self.pr["auto_merge"] = dict(merge_method="rebase")
        log = self.invoke("publish", REVIEW_RESULT="success", ok=False)
        self.assertNotIn("graphql", log)
        self.assertNotIn("state=success", log)

    def test_dco_required_for_both_paths(self):
        for event in ("workflow_dispatch", "workflow_run"):
            for override in (dict(DCO="failure"), dict(DCO="pending"), dict(MESSAGE="unsigned")):
                log = self.invoke("publish", REVIEW_RESULT="success", GITHUB_EVENT_NAME=event,
                                  ok=False, **override)
                self.assertNotIn("graphql", log)
                self.assertNotIn("state=success", log)

    def test_cleanup_preserves_newer_success(self):
        self.assertNotIn("statuses/", self.invoke("failed"))

    def test_incomplete_and_blocking(self):
        original = self.result
        for self.result in ("", original.replace("Review complete", "Partial"), original + "extra",
                             original.replace("## 📋 Summary", "Placeholder"),
                             original.replace("**Reviewed PR:** #7", "None identified."),
                             original.replace("### Verdict:", "None identified."),
                            original.replace("```json", "Extra\n```json"),
                            original.replace("```json", f"Review complete: {HEAD}\n```json")):
            self.assertNotIn("state=success", self.invoke(ok=False))
        self.result = original.replace('"critical_issues": 0', '"critical_issues": 1').replace(
            "None identified.", "**[CRITICAL]** data loss", 1)
        self.assertIn("context=ai-merge-gate -f state=failure", self.invoke())
        self.assertEqual((self.root / "output").read_text(), "review-result=failure\n")

    def test_contradictory_blockers(self):
        original = self.result
        for section, tag in (("High Priority Issues", "HIGH"), ("Critical Issues", "CRITICAL")):
            header = f"{section} (Must Fix - Blocks Merge)\n"
            self.result = original.replace(header + "None identified.", header + f"**[{tag}]** bug")
            self.assertNotIn("state=success", self.invoke(ok=False))
            self.assertFalse((self.root / "comment").exists())
            self.assertFalse((self.root / "output").exists())
        self.result = original.replace("None identified.", "✅ **[FIXED]** Previous issue: bug", 1)
        self.invoke()

    def test_delayed_merge_ref(self):
        log = self.invoke("pending", DELAY="yes")
        self.assertEqual(log.count("git/ref/pull/7/merge"), 2)
        self.assertIn(f"candidate={CANDIDATE}", (self.root / "output").read_text())
        stale = self.invoke("pending", PARENT="f" * 40, ok=False)
        self.assertEqual(stale.count("git/ref/pull/7/merge"), 5)

    def test_eligibility_and_dispatch(self):
        self.assertIn("state=pending", self.invoke("pending", GITHUB_EVENT_NAME="workflow_dispatch"))
        for path, value in (("draft", True), ("user.type", "Bot"), ("head.repo.full_name", "fork"),
                            ("base.ref", "other"), ("base.sha", HEAD), ("head.sha", BASE)):
            obj = self.pr
            *parts, key = path.split(".")
            for part in parts:
                obj = obj[part]
            old, obj[key] = obj[key], value
            self.assertNotIn("graphql", self.invoke("publish", ok=False, REVIEW_RESULT="success",
                                                   GITHUB_EVENT_NAME="workflow_dispatch"))
            obj[key] = old

    def test_races_and_missing_output(self):
        self.assertNotIn("graphql", self.invoke("publish", ok=False))
        for race in ("push", "reject"):
            log = self.invoke("publish", ok=False, REVIEW_RESULT="success", RACE=race)
            self.assertNotIn("state=success", log)

    def test_replaced_merge_during_publication(self):
        pending = self.invoke("pending")
        self.assertIn(f"statuses/{HEAD} -f context=ai-merge-gate -f state=pending", pending)
        log = self.invoke("publish", REVIEW_RESULT="success")
        successes = [line for line in log.splitlines() if "state=success" in line]
        self.assertEqual(len(successes), 1)
        self.assertIn(f"statuses/{CANDIDATE} ", successes[0])
        self.assertIn(f"description=Reviewed #7 {BASE} {TREE}", log)
        (self.root / "statuses").write_text("")
        self.invoke("pending", PERSIST="yes")
        log = self.invoke("publish", REVIEW_RESULT="success", MERGE_REF=REPLACEMENT, PERSIST="yes")
        self.assertIn(f"statuses/{REPLACEMENT} -f context=ai-merge-gate -f state=pending", log)
        self.assertIn(f"statuses/{REPLACEMENT} -f context=ai-merge-gate -f state=success", log)
        self.assertNotIn(f"statuses/{HEAD} -f context=ai-merge-gate -f state=success", log)
        for change in (dict(PARENT="f" * 40), dict(TREE="f" * 40), dict(TREE="bad")):
            stale = self.invoke("publish", REVIEW_RESULT="success", MERGE_REF=REPLACEMENT,
                                ok=False, **change)
            self.assertNotIn("graphql", stale)
            self.assertNotIn("state=success", stale)

    def test_build_recovers_only_missing_gate(self):
        self.event["workflow_run"]["path"] = ".github/workflows/build.yml"
        self.assertNotIn("statuses/", self.invoke("pending"))
        self.assertNotIn("statuses/", self.invoke("pending", RECEIPT=REVIEW_KEY))
        self.assertFalse((self.root / "output").exists())
        log = self.invoke("pending", RECEIPT=REVIEW_KEY, MERGE_REF=REPLACEMENT, MISSING=REPLACEMENT)
        self.assertIn(f"statuses/{REPLACEMENT} -f context=ai-merge-gate -f state=pending", log)
        self.assertIn("reuse=true", (self.root / "output").read_text())
        self.assertNotIn("compare/", self.invoke(ok=False))
        self.assertIn("graphql", self.invoke("publish", CANDIDATE=REPLACEMENT,
                                            MERGE_REF=REPLACEMENT, REVIEW_RESULT="success"))

    def test_build_restores_lost_approval_and_squashes_with_one_review(self):
        # #1088: GitHub dropped auto-merge and replaced the test merge as CI finished.
        statuses = self.root / "statuses"
        statuses.write_text("")
        first = dict(PERSIST="yes", GITHUB_RUN_ID="22")
        self.invoke("pending", **first)
        self.invoke(**first)
        self.assertIn("review-result=success", (self.root / "output").read_text())
        # The verdict job publishes this pointer separately from the gate.
        with statuses.open("a") as stream:
            stream.write(json.dumps(RECEIPT) + "\n")
        self.invoke("publish", REVIEW_RESULT="success", **first)
        self.event["workflow_run"]["path"] = ".github/workflows/build.yml"
        repair = dict(PERSIST="yes", GITHUB_RUN_ID="23", MERGE_REF=REPLACEMENT)
        self.invoke("pending", **repair)
        self.assertTrue((self.root / "output").read_text().endswith("reuse=true\n"))
        log = self.invoke("publish", CANDIDATE=REPLACEMENT, REVIEW_RESULT="success", **repair)
        self.assertIn("enablePullRequestAutoMerge", log)
        self.assertIn(f"statuses/{REPLACEMENT} -f context=ai-merge-gate -f state=success", log)
        self.pr["auto_merge"] = dict(merge_method="squash")
        log = self.invoke("finish", **repair)
        self.assertIn(f"pulls/7/merge -f sha={HEAD} -f merge_method=squash", log)
        self.assertEqual((self.root / "calls").read_text().splitlines(), ["inference"])

    def test_replacement_racing_success_write_is_repaired_once(self):
        (self.root / "statuses").write_text("")
        self.invoke("pending", PERSIST="yes")
        log = self.invoke("publish", REVIEW_RESULT="success", LATE_REF=REPLACEMENT, PERSIST="yes")
        for sha in (CANDIDATE, REPLACEMENT):
            self.assertEqual(log.count(f"statuses/{sha} -f context=ai-merge-gate -f state=success"), 1)

    def test_replacement_preserves_existing_failure(self):
        for key in ("MERGE_REF", "LATE_REF"):
            (self.root / "statuses").write_text(json.dumps(dict(
                sha=REPLACEMENT, context="ai-merge-gate", state="failure")) + "\n")
            self.invoke("pending", PERSIST="yes")
            log = self.invoke("publish", REVIEW_RESULT="success", PERSIST="yes",
                              ok=False, **{key: REPLACEMENT})
            self.assertNotIn(f"statuses/{REPLACEMENT}", log)

    def test_second_replacement_reports_missing_gate_without_looping(self):
        (self.root / "statuses").write_text("")
        self.invoke("pending", PERSIST="yes")
        log = self.invoke("publish", REVIEW_RESULT="success", LATE_REF=REPLACEMENT,
                          SECOND_REF="f" * 40, PERSIST="yes", ok=False)
        self.assertEqual(log.count("state=success"), 2)
        self.assertNotIn("pulls/7/merge", log)

    def test_build_recovers_partial_bind_without_overwriting_veto(self):
        statuses = self.root / "statuses"
        statuses.write_text(json.dumps(RECEIPT) + "\n")
        self.invoke("pending", PERSIST="yes")
        self.event["workflow_run"]["path"] = ".github/workflows/build.yml"
        self.invoke("pending", GITHUB_RUN_ID="2", PERSIST="yes", FAIL_WRITE=CANDIDATE, ok=False)
        log = self.invoke("pending", GITHUB_RUN_ID="3", PERSIST="yes")
        self.assertIn(f"statuses/{CANDIDATE}", log)
        self.assertTrue((self.root / "output").read_text().endswith("reuse=true\n"))
        with statuses.open("a") as stream:
            stream.write(json.dumps(dict(RECEIPT, sha=CANDIDATE, state="failure",
                                         context="ai-merge-gate", description="Critical issue")) + "\n")
        self.assertNotIn("statuses/", self.invoke("pending", GITHUB_RUN_ID="4", PERSIST="yes"))

    def test_build_can_finish_without_resetting_green_gate(self):
        self.event["workflow_run"]["path"] = ".github/workflows/build.yml"
        self.pr["auto_merge"] = dict(merge_method="squash")
        log = self.invoke("pending", RECEIPT=REVIEW_KEY, GATE_STATE="success")
        self.assertNotIn("statuses/", log)
        self.assertIn("finish_only=true", (self.root / "output").read_text())
        log = self.invoke("finish", GATE_STATE="success", HEAD_GATE=f"Reviewed #7 {BASE} {TREE}",
                          GATE_URL="https://github.com/OpenStaticFish/Craftination/actions/runs/22/attempts/1")
        self.assertEqual(log.count("pulls/7/merge"), 1)
        self.assertIn(f"pulls/7/merge -f sha={HEAD} -f merge_method=squash", log)

    def test_finish_respects_pending_checks_and_branch_protection(self):
        for auto_merge in (None, dict(merge_method="rebase")):
            self.pr["auto_merge"] = auto_merge
            self.assertNotIn("pulls/7/merge", self.invoke("finish", GATE_STATE="success"))
        self.pr["auto_merge"] = dict(merge_method="squash")
        defaults = dict(GATE_STATE="success", HEAD_GATE=f"Reviewed #7 {BASE} {TREE}",
                        GATE_URL="https://github.com/OpenStaticFish/Craftination/actions/runs/22/attempts/1")
        for change in (dict(UNIT="failure"), dict(UNIT="pending"), dict(SIGNOFF="pending"),
                       dict(SIGNOFF="failure"), dict(GATE_STATE="pending"),
                       dict(GATE_STATE="failure"), dict(SOURCE="other"), dict(GATE_URL="newer"),
                       dict(HEAD_GATE="Review required on current test merge")):
            log = self.invoke("finish", **{**defaults, **change})
            self.assertNotIn("pulls/7/merge", log)
        for change in (dict(TREE="f" * 40), dict(PARENT="f" * 40), dict(APP=""),
                       dict(DCO="failure"), dict(MESSAGE="unsigned")):
            log = self.invoke("finish", ok=False, GATE_STATE="success", **change)
            self.assertNotIn("pulls/7/merge", log)

    def test_reuse_requires_trusted_exact_verdict(self):
        log = self.invoke("pending", RECEIPT=REVIEW_KEY, JOB_API="error", ok=False)
        self.assertNotIn("statuses/", log)
        for change in (dict(RECEIPT=REVIEW_KEY.replace("#7", "#8")), dict(TREE="f" * 40),
                       dict(RECEIPT=REVIEW_KEY.replace(BASE, HEAD)), dict(JOB_RESULT="skipped"),
                       dict(JOB_NAME="Review verdict for PR #8"), dict(STEP_RESULT="failure"),
                       dict(STEP_NAME=f"success {BASE} {TREE}"), dict(STEP_NAME=f"success {HEAD} {BASE}"),
                       dict(STEP_NAME=f"failure {HEAD} {TREE}"),
                       dict(SOURCE="other"), dict(WORKFLOW=".github/workflows/build.yml"),
                       dict(URL="https://example.org/actions/runs/22/attempts/1"),
                       dict(PRIOR_STATE="failure"), dict(PR_HEAD="f" * 40)):
            self.invoke("pending", **{"RECEIPT": REVIEW_KEY, **change})
            self.assertTrue((self.root / "output").read_text().endswith("reuse=false\n"))
        for event in ("workflow_dispatch", "workflow_run"):
            self.invoke("pending", RECEIPT=REVIEW_KEY, GITHUB_EVENT_NAME=event)
            self.assertTrue((self.root / "output").read_text().endswith("reuse=true\n"))

    def test_blockers_are_not_retried_as_advisories(self):
        self.assertNotIn("statuses/", self.invoke("pending", RECEIPT=REVIEW_KEY,
                                                PRIOR_STATE="failure", STEP_NAME=f"failure {HEAD} {TREE}"))
        self.assertFalse((self.root / "output").exists())

    def test_verdict_survives_failed_publication_and_finish(self):
        statuses = self.root / "statuses"
        statuses.write_text(json.dumps(RECEIPT) + "\n")
        env = dict(PERSIST="yes", PRIOR_RESULT="failure")
        self.invoke("pending", **env)
        self.invoke("publish", REVIEW_RESULT="success", RACE="reject", ok=False, **env)
        self.event["workflow_run"]["path"] = ".github/workflows/build.yml"
        self.invoke("pending", GITHUB_RUN_ID="2", **env)
        self.assertTrue((self.root / "output").read_text().endswith("reuse=true\n"))
        self.invoke("publish", GITHUB_RUN_ID="2", REVIEW_RESULT="success", **env)
        self.pr["auto_merge"] = dict(merge_method="squash")
        self.invoke("finish", GITHUB_RUN_ID="2", DCO="failure", ok=False, **env)
        log = self.invoke("pending", GITHUB_RUN_ID="3", MERGE_REF=REPLACEMENT, **env)
        self.assertIn(f"statuses/{REPLACEMENT}", log)
        self.assertTrue((self.root / "output").read_text().endswith("reuse=true\n"))
        writes = [json.loads(line) for line in statuses.read_text().splitlines()]
        self.assertEqual([s for s in writes if s["context"] == "ai-review"], [RECEIPT])


if __name__ == "__main__":
    unittest.main()
