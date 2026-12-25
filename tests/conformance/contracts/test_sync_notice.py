"""Contract tests for scripts/sync-notice.py and the weekly workflows that use it."""

from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import unittest
from unittest import mock

import yaml

ROOT = Path(__file__).resolve().parents[3]
SPEC = importlib.util.spec_from_file_location("sync_notice", ROOT / "scripts/sync-notice.py")
assert SPEC and SPEC.loader
NOTICE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(NOTICE)
WORKFLOWS = ROOT / ".github/workflows"
JOB = "upstream-sync"
ENVIRONMENT = {"GITHUB_REPOSITORY": "acme/demo", "GITHUB_RUN_ID": "7", "GITHUB_SERVER_URL": "https://github.com"}


class SyncNoticeContract(unittest.TestCase):
    def setUp(self) -> None:
        self.issues: list[dict] = []
        self.pulls: list[dict] = []
        self.calls: list[tuple[tuple[str, ...], str | None]] = []
        for patch in (mock.patch.dict(os.environ, ENVIRONMENT), mock.patch.object(NOTICE, "gh", self.gh)):
            patch.start()
            self.addCleanup(patch.stop)

    def gh(self, *arguments: str, text: str | None = None) -> str:
        self.calls.append((arguments, text))
        if arguments[:2] == ("issue", "list"):
            self.assertIn(NOTICE.LABEL, arguments)
            return json.dumps(self.issues)
        if arguments[:2] == ("pr", "list"):
            return json.dumps(self.pulls)
        return ""

    def sent(self, *command: str) -> list[tuple[tuple[str, ...], str | None]]:
        return [call for call in self.calls if call[0][:2] == command]

    def test_a_first_change_opens_one_assigned_issue_with_a_pull_request_link(self) -> None:
        self.assertEqual(NOTICE.changed(JOB, "- `demo` changed"), "issue-created")
        (arguments, body), = self.sent("issue", "create")
        self.assertEqual(arguments[arguments.index("--assignee") + 1], "acme")
        self.assertIn("https://github.com/acme/demo/compare/develop...build/upstream-sync?expand=1", body)
        self.assertIn("- `demo` changed", body)
        self.assertIn("actions/runs/7", body)

    def test_a_waiting_change_refreshes_the_same_issue_and_reminds(self) -> None:
        self.issues = [{"number": 5, "title": NOTICE.issue_title(JOB)}]
        self.assertEqual(NOTICE.changed(JOB, "new"), "issue-refreshed")
        self.assertEqual(self.sent("issue", "create"), [])
        self.assertEqual(self.sent("issue", "edit")[0][0][2], "5")
        self.assertIn("PR 생성 대기", self.sent("issue", "comment")[0][1])

    def test_an_open_pull_request_is_named_and_a_fork_is_ignored(self) -> None:
        self.pulls = [{"number": 3, "isCrossRepository": True}]
        self.assertIsNone(NOTICE.open_pull_request(JOB))
        self.pulls.append({"number": 9, "isCrossRepository": False})
        self.assertEqual(NOTICE.open_pull_request(JOB), 9)
        NOTICE.changed(JOB, "new")
        self.assertIn("PR #9", self.sent("issue", "create")[0][1])

    def test_no_change_closes_only_this_jobs_issue(self) -> None:
        self.assertEqual(NOTICE.unchanged(JOB), "nothing-to-do")
        self.issues = [{"number": 4, "title": NOTICE.issue_title("model-table-renew")}]
        self.assertEqual(NOTICE.unchanged(JOB), "nothing-to-do")
        self.issues.append({"number": 5, "title": NOTICE.issue_title(JOB)})
        self.assertEqual(NOTICE.unchanged(JOB), "issue-closed")
        self.assertEqual([call[0][2] for call in self.sent("issue", "close")], ["5"])

    def test_a_failed_run_opens_or_comments_on_the_issue(self) -> None:
        self.assertEqual(NOTICE.failed(JOB), "issue-created")
        self.issues = [{"number": 5, "title": NOTICE.issue_title(JOB)}]
        self.assertEqual(NOTICE.failed(JOB), "issue-commented")

    def test_an_oversized_summary_still_fits_an_issue(self) -> None:
        self.assertLess(len(NOTICE.changed_body(JOB, "x" * 200_000, None)), 65_536)

    def test_weekly_workflows_push_a_branch_and_never_create_a_pull_request(self) -> None:
        for job, (branch, _) in NOTICE.JOBS.items():
            text = (WORKFLOWS / f"{job}.yml").read_text(encoding="utf-8")
            workflow = yaml.safe_load(text)
            self.assertEqual(workflow["permissions"],
                             {"contents": "write", "issues": "write", "pull-requests": "read"}, job)
            (only,) = workflow["jobs"].values()
            self.assertEqual(only["env"]["BRANCH"], branch)
            for action in ("open-pr", "changed", "unchanged", "failed"):
                self.assertIn(f"scripts/sync-notice.py {action} --job {job}", text)
            self.assertEqual(only["steps"][-1]["if"], "failure()")
            for step in only["steps"]:
                if "| tee" in step.get("run", ""):
                    self.assertEqual(step.get("shell"), "bash", "tee hides a failure without pipefail")

    def test_no_workflow_creates_or_approves_a_pull_request(self) -> None:
        for path in WORKFLOWS.glob("*.yml"):
            text = path.read_text(encoding="utf-8")
            for command in ("gh pr create", "gh pr review", "gh pr merge"):
                self.assertNotIn(command, text, path.name)


if __name__ == "__main__":
    unittest.main()
