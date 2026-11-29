import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
BOT = "github-actions[bot]"


class VisualTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.temp = Path(directory.name)
        self.env = {
            **os.environ,
            "PATH": f"{self.temp}:{os.environ['PATH']}",
            "RUNNER_TEMP": directory.name,
        }

    def stub(self, name, contents):
        path = self.temp / name
        path.write_text("#!/usr/bin/env bash\nset -euo pipefail\n" + contents)
        path.chmod(0o700)

    def run_script(self, script, *args, **env):
        return subprocess.run(
            ["bash", f"scripts/{script}", *args], cwd=ROOT, env=self.env | env,
            text=True, capture_output=True, check=False,
        )


class PublisherTests(VisualTests):
    def setUp(self):
        super().setUp()
        self.evidence = self.temp / "visual-evidence"
        self.evidence.mkdir()
        (self.evidence / "comparison.log").write_text("comparison log excerpt\n")
        self.stub("git", """
            [[ "$*" == 'rev-parse HEAD' ]]
            echo "$CHECKOUT_SHA"
        """)
        self.stub("opencode-ci", """
            [[ "$MODEL_AVAILABLE" == true ]] || exit 1
            cat > "$RUNNER_TEMP/model-input"
            if [[ -f "$RUNNER_TEMP/issues-after-inference" ]]; then
                cp "$RUNNER_TEMP/issues-after-inference" "$RUNNER_TEMP/issues"
            fi
            printf '%s\\n' "$MODEL_ANSWER"
        """)
        self.stub("gh", """
            case "$2 $3" in
                'repos/{owner}/{repo} --jq') echo dev ;;
                'repos/{owner}/{repo}/git/ref/heads/dev --jq') echo "$CHECKOUT_SHA" ;;
                'repos/{owner}/{repo}/collaborators/tester/permission --jq') echo write ;;
                '--method GET') cat "$RUNNER_TEMP/issues" ;;
                '--paginate repos/OpenStaticFish/ZigCraft/issues/'*'/comments?per_page=100')
                    cat "$RUNNER_TEMP/comments" ;;
                '--method POST')
                    [[ "$*" == 'api --method POST markdown --input -' ]]
                    jq -e --arg answer "$MODEL_ANSWER" '
                        .mode == "gfm" and .context == "OpenStaticFish/ZigCraft"
                        and .text == ($answer + "\\n")
                    ' >/dev/null
                    [[ "$MARKDOWN_AVAILABLE" == true ]]
                    printf '%s\\n' "$RENDERED_MARKDOWN" ;;
                'create --repo') printf 'create\\n'; cat "${!#}" ;;
                'comment '*) printf 'comment on %s\\n' "$3"; cat "${!#}" ;;
                *) exit 1 ;;
            esac
        """)
        self.issues = []
        self.comments = []

    def publish(self, run, sha, failure_class="black-golden", artifact_attempt=1,
                 publisher_attempt=1, model_available=True, preflight=False,
                 checkout_sha=None, model_answer="A diagnosis.", expected_status=0,
                 without_inference=False, missing_artifact=False, markdown_available=True,
                 rendered_markdown="<p>A diagnosis.</p>"):
        for name, records in (("issues", self.issues), ("comments", self.comments)):
            # Emit successive REST pages to exercise the same pagination as gh.
            (self.temp / name).write_text("[]\n" + "\n".join(json.dumps([record]) for record in records))
        output = self.temp / "preflight-output"
        output.write_text("")
        args = ["--preflight"] if preflight else []
        if without_inference:
            args.append("--without-inference")
        result = self.run_script(
            "opencode_visual.sh", *args, CAPTURE_RESULT="failure",
            GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_REPOSITORY="OpenStaticFish/ZigCraft",
            GITHUB_REF="refs/heads/dev", GITHUB_SERVER_URL="https://github.com",
            GITHUB_ACTOR="tester", GITHUB_TRIGGERING_ACTOR="tester", GITHUB_SHA=sha,
            GITHUB_RUN_ID=str(run), GITHUB_RUN_ATTEMPT=str(publisher_attempt),
            VISUAL_ARTIFACT="" if missing_artifact else f"visual-evidence-{run}-{artifact_attempt}",
            VISUAL_FAILURE_CLASS=failure_class,
            MODEL_AVAILABLE=str(model_available).lower(),
            MODEL_ANSWER=model_answer, CHECKOUT_SHA=checkout_sha or sha,
            MARKDOWN_AVAILABLE=str(markdown_available).lower(), RENDERED_MARKDOWN=rendered_markdown,
            GITHUB_OUTPUT=str(output),
        )
        self.assertEqual(result.returncode, expected_status, result.stderr)
        if preflight:
            self.assertEqual(result.stdout, "")
            return output.read_text()
        return result.stdout

    def test_preflight_reports_whether_to_skip_inference_setup(self):
        self.assertEqual(
            self.publish(10, "first-sha", model_available=False, preflight=True),
            "published=false\n",
        )
        self.assertFalse((self.temp / "visual-prompt.md").exists())
        _, body = self.publish(10, "first-sha").split("\n", 1)
        self.issues.append({"number": 42, "state": "closed", "comments": 0, "body": body})
        self.assertEqual(
            self.publish(10, "first-sha", artifact_attempt=2, publisher_attempt=2,
                         model_available=False, preflight=True),
            "published=true\n",
        )

    def test_stale_retry_can_only_check_for_already_published_evidence(self):
        _, body = self.publish(10, "old-sha").split("\n", 1)
        self.issues.append({"number": 42, "state": "closed", "comments": 0, "body": body})
        stale = dict(checkout_sha="current-sha", publisher_attempt=2, model_available=False)
        self.assertEqual(self.publish(10, "old-sha", preflight=True, **stale), "published=true\n")
        self.assertEqual(self.publish(11, "old-sha", preflight=True, expected_status=1, **stale), "")
        self.assertEqual(self.publish(10, "old-sha", expected_status=1, **stale), "")

    def test_model_pass_cannot_hide_deterministic_failure(self):
        (self.evidence / "outcomes.txt").write_text("Golden comparison: failure\n")
        action, body = self.publish(
            10, "first-sha", model_answer="VISUAL TEST PASSED: Menu screenshot looks correct"
        ).split("\n", 1)
        self.assertEqual(action, "create")
        self.assertIn("Deterministic visual check failed: black-golden.", body)
        self.assertIn("Golden comparison: failure", body)
        self.assertIn("/runs/10/attempts/1", body)

    def test_deterministic_fallback_when_inference_is_unavailable(self):
        excerpt = "Golden comparison: failure [log] https://example.org/\n~~~\n```\n"
        (self.evidence / "outcomes.txt").write_text(excerpt)
        for options in (
            {"model_available": False},
            {"model_available": False, "without_inference": True},
            {"model_answer": " \n "},
            {"model_answer": "x" * 32769},
        ):
            with self.subTest(options=list(options)):
                action, body = self.publish(10, "first-sha", **options).split("\n", 1)
                self.assertEqual(action, "create")
                self.assertIn("Deterministic visual check failed: black-golden.", body)
                self.assertTrue(body.endswith(f"\n\n~~~~\n{excerpt}~~~~\n"))

    def test_unsafe_or_unverified_markdown_is_literal_on_issue_and_comment(self):
        for diagnosis, rendered, preview_available in (
            ("Follow OpenStaticFish/ZigCraft#994.", '<p>Follow <a href="/issues/994">#994</a>.</p>', True),
            ("![external](https://example.org/a.png)", '<p><img src="https://example.org/a.png"></p>', True),
            ("Thanks, &#64;someone.", "<p>Thanks, @someone.</p>", True),
            ("Unverified **diagnosis**\n~~~\n```\n[log]", "", False),
        ):
            with self.subTest(diagnosis=diagnosis):
                options = dict(model_answer=diagnosis, rendered_markdown=rendered,
                               markdown_available=preview_available)
                self.issues = []
                action, body = self.publish(10, "first-sha", **options).split("\n", 1)
                self.assertEqual(action, "create")
                fence = "~~~~" if "~~~" in diagnosis else "~~~"
                expected = f"\n\n{fence}\n{diagnosis}\n{fence}\n"
                self.assertTrue(body.endswith(expected))
                self.assertIn("[Workflow run](", body)
                self.issues.append({"number": 42, "state": "open", "comments": 0, "body": body})
                action, body = self.publish(11, "second-sha", **options).split("\n", 1)
                self.assertEqual(action, "comment on 42")
                self.assertTrue(body.endswith(expected))
                self.assertIn("[Workflow run](", body)

    def test_oversized_fence_keeps_unicode_whitespace_and_links_in_code(self):
        lines = ["~" * 15_100, "`" * 15_100, "\u00a0", "<https://example.org>"]
        options = dict(
            model_answer="\n".join(lines),
            rendered_markdown='<p><a href="https://example.org">Link</a></p>',
        )
        expected = "\n\n" + "".join(f"    {line}\n" for line in lines)

        action, body = self.publish(10, "first-sha", **options).split("\n", 1)
        self.assertEqual(action, "create")
        self.assertTrue(body.endswith(expected))
        self.issues.append({"number": 42, "state": "open", "comments": 0, "body": body})

        action, body = self.publish(11, "second-sha", **options).split("\n", 1)
        self.assertEqual(action, "comment on 42")
        self.assertTrue(body.endswith(expected))

    def test_replay_preflight_does_not_need_the_artifact(self):
        _, body = self.publish(10, "first-sha").split("\n", 1)
        self.issues.append({"number": 42, "state": "closed", "comments": 0, "body": body})
        self.evidence.rename(self.temp / "expired-evidence")
        self.assertEqual(self.publish(10, "first-sha", preflight=True), "published=true\n")
        self.assertEqual(
            self.publish(10, "first-sha", missing_artifact=True, preflight=True, model_available=False),
            "published=true\n",
        )
        self.assertEqual(
            self.publish(11, "first-sha", missing_artifact=True, preflight=True, expected_status=1),
            "",
        )
        self.assertEqual(self.publish(11, "first-sha", preflight=True), "published=false\n")
        self.assertEqual(self.publish(11, "first-sha", expected_status=1), "")

    def test_fresh_run_replaces_tracker_closed_during_inference(self):
        _, body = self.publish(10, "first-sha").split("\n", 1)
        tracker = {"number": 42, "state": "open", "comments": 0, "body": body}
        self.issues.append(tracker)
        (self.temp / "issues-after-inference").write_text(json.dumps([tracker | {"state": "closed"}]))

        self.assertTrue(self.publish(11, "second-sha").startswith("create\n"))

    def test_distinct_setup_failures_publish_separately_for_one_run(self):
        for attempt, setup in enumerate(("devenv", "weston", "lavapipe"), start=1):
            with self.subTest(setup=setup):
                failure_class = f"{setup}-setup-error"
                action, body = self.publish(10, "first-sha", failure_class, attempt, attempt).split("\n", 1)
                self.assertEqual(action, "create")
                self.assertIn(f"<!-- visual-test-class: {failure_class} -->", body)
                self.issues.append({"number": 40 + attempt, "state": "open", "comments": 0, "body": body})
                self.assertEqual(
                    self.publish(10, "first-sha", failure_class, 4, 4, model_available=False),
                    "",
                )

    def test_trackers_across_shas_classes_replays_and_closure(self):
        diagnosis = (
            "**Golden comparison** failed.\n\n> See `[log] https://example.org`.\n\n"
            "```text\n[comparison] https://example.org\n```"
        )
        rendered = (
            "<p><strong>Golden comparison</strong> failed.</p>"
            "<blockquote><p>See <code>[log] https://example.org</code>.</p></blockquote>"
            "<pre><code>[comparison] https://example.org\n</code></pre>"
        )
        expected_markdown = f"\n\n{diagnosis}\n"
        first = self.publish(10, "first-sha", model_answer=diagnosis, rendered_markdown=rendered)
        action, body = first.split("\n", 1)
        self.assertEqual(action, "create")
        self.assertIn("<!-- visual-test-class: black-golden -->", body)
        self.assertIn("<!-- visual-test-evidence: 10 -->", body)
        self.assertTrue(body.endswith(expected_markdown))
        self.assertIn("comparison log excerpt", (self.temp / "model-input").read_text())
        tracker = {"number": 42, "state": "open", "comments": 0, "body": body}
        self.issues.append(tracker)

        second = self.publish(
            11, "second-sha", artifact_attempt=2, publisher_attempt=2,
            model_answer=diagnosis, rendered_markdown=rendered,
        )
        action, comment = second.split("\n", 1)
        self.assertEqual(action, "comment on 42")
        self.assertIn("second-sha", comment)
        self.assertIn("/runs/11/attempts/2", comment)
        self.assertNotIn("visual-test-class", comment)
        self.assertTrue(comment.endswith(expected_markdown))
        tracker["comments"] = 1
        self.comments.append({"id": 99, "user": {"login": BOT}, "body": comment})

        other_class = self.publish(11, "second-sha", "rmse-mismatch", artifact_attempt=3, publisher_attempt=3)
        self.assertTrue(other_class.startswith("create\n<!-- visual-test-class: rmse-mismatch -->"))
        self.assertEqual(self.publish(
            11, "second-sha", artifact_attempt=2, publisher_attempt=3, model_available=False
        ), "")
        self.assertEqual(self.publish(
            11, "second-sha", artifact_attempt=4, publisher_attempt=4, model_available=False
        ), "")
        self.assertEqual(self.publish(10, "first-sha", model_available=False), "")

        tracker["state"] = "closed"
        self.assertEqual(self.publish(
            11, "second-sha", artifact_attempt=2, publisher_attempt=3, model_available=False
        ), "")
        self.assertEqual(self.publish(
            11, "second-sha", artifact_attempt=4, publisher_attempt=4, model_available=False
        ), "")
        self.assertEqual(self.publish(10, "first-sha", model_available=False), "")
        self.assertTrue(self.publish(13, "second-sha").startswith("create\n"))


class ComparisonTests(VisualTests):
    def test_only_valid_above_threshold_rmse_is_a_mismatch(self):
        self.stub("magick", """
            case "$1" in
                golden.png) echo "$GOLDEN_MEAN" ;;
                actual.png) echo "$ACTUAL_MEAN" ;;
                compare) echo "$METRIC" >&2; exit "$COMPARE_STATUS" ;;
                *) exit 2 ;;
            esac
        """)
        for name in ("golden.png", "actual.png"):
            (self.temp / name).write_text("image fixture")
        output = self.temp / "step-output"
        for golden, actual, metric, compare_status, exit_code, failure_class in [
            ("0.5", "0.5", "0 (0)", "0", 0, ""),
            ("0.5", "0.5", "0.01 (1.5e-02)", "1", 0, ""),
            ("0.5", "0.5", "1000 (0.01501)", "1", 1, "rmse-mismatch"),
            ("0.5", "0.5", "cannot compare images (0.2)", "1", 2, ""),
            ("0.5", "0.5", "1000 (0.02)", "2", 2, ""),
            ("0.5", "0.5", "1000 (1.1)", "1", 2, ""),
            ("0.0001", "0.5", "", "2", 1, "black-golden"),
            ("0.5", "0", "", "2", 1, "black-actual"),
            ("", "0.5", "", "2", 2, ""),
        ]:
            with self.subTest(golden=golden, actual=actual, metric=metric, status=compare_status):
                output.write_text("")
                result = subprocess.run(
                    ["bash", str(ROOT / "scripts/compare_visual_golden.sh"), "actual.png", "golden.png"],
                    cwd=self.temp, text=True, capture_output=True, check=False,
                    env=self.env | {
                        "GITHUB_OUTPUT": str(output), "VISUAL_DIFF_RMSE_TOLERANCE": "0.015",
                        "GOLDEN_MEAN": golden, "ACTUAL_MEAN": actual, "METRIC": metric,
                        "COMPARE_STATUS": compare_status,
                    },
                )
                self.assertEqual(result.returncode, exit_code, result.stderr)
                self.assertEqual(output.read_text(), f"failure_class={failure_class}\n" if failure_class else "")


if __name__ == "__main__":
    unittest.main()
