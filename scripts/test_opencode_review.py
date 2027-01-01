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
REPO = "OpenStaticFish/Craftination"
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
    echo "${MERGE_REF:-$CANDIDATE}" ;;
  *git/commits/*) jq '{parents:[.base,.head]} | .parents[0].sha = (env.PARENT // .parents[0].sha)' "$FIX/pr" ;;
  *rules/branches/dev)
    jq -n '[{type:"required_status_checks",parameters:{required_status_checks:[
      {context:"unit-test"},{context:"build"},
      {context:(env.GATE // "ai-merge-gate"),integration_id:(env.APP | tonumber? // null)}
    ]}}]' ;;
  *'statuses?per_page=100')
    jq -n '[{context:"ai-merge-gate", state:"pending",
      creator:{id:41898282,login:(env.SOURCE // "github-actions[bot]")},
      target_url:"https://github.com/OpenStaticFish/Craftination/actions/runs/1/attempts/1"}]' ;;
  *compare/*) echo 'diff --git a/a b/a' ;;
  *per_page*) echo '[]' ;;
  *issues/7/comments*) cp "${4#body=@}" "$FIX/comment" ;;
  *statuses/*) ;;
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
                           ("opencode-ci", '#!/bin/bash\ncat "$FIX/result"\n')):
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
                        GITHUB_OUTPUT=str(self.root / "output"))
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
        for override in (dict(GATE="other"), dict(APP="123"), dict(APP=""),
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
        self.assertIn("context=ai-merge-gate -f state=failure", self.invoke(ok=False))
        self.assertFalse((self.root / "output").exists())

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

    def test_base_advances_while_ci_pending(self):
        pending = self.invoke("pending")
        self.assertIn(f"statuses/{HEAD} -f context=ai-merge-gate -f state=pending", pending)
        log = self.invoke("publish", REVIEW_RESULT="success")
        successes = [line for line in log.splitlines() if "state=success" in line]
        self.assertEqual(len(successes), 1)
        self.assertIn(f"statuses/{CANDIDATE} ", successes[0])
        # A regenerated test merge has neither the old candidate's success
        # nor a successful head status to fall back to.
        new_merge = "e" * 40
        self.assertNotIn(f"statuses/{new_merge}", log)
        stale = self.invoke("publish", REVIEW_RESULT="success", MERGE_REF=new_merge, ok=False)
        self.assertNotIn("graphql", stale)
        wrong_parent = self.invoke("publish", REVIEW_RESULT="success", PARENT="f" * 40, ok=False)
        self.assertNotIn("graphql", wrong_parent)


if __name__ == "__main__":
    unittest.main()
