"""The ready set names every open item once, with the reason it can or cannot start."""

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
from unittest import mock

from tests.conformance.documentation import test_plan_state

SCRIPT = Path(__file__).resolve().parents[3] / "scripts/plan-ready.py"
SPEC = importlib.util.spec_from_file_location("plan_ready", SCRIPT)
ready = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ready)


def item(ident, metadata, title="work"):
    return f"- [ ] [{ident}] {title}\n  - {metadata}\n"


class PlanReadyTests(test_plan_state.PlanFixture):
    def groups(self, items, ledger=None):
        self.fragment(items)
        return ready.classify(ready.load_plan(self.root), ledger or {})

    def ids(self, groups):
        return {name: [entry["id"] for entry in entries] for name, entries in groups.items() if entries}

    def run_script(self, *arguments):
        return subprocess.run([sys.executable, str(SCRIPT), "--root", str(self.root), *arguments],
                              capture_output=True, encoding="utf-8", check=False)

    def test_each_open_item_lands_in_one_group_with_its_reason(self):
        done = self.evidence()
        groups = self.groups(
            f"- [x] [A-001] done\n  - state: complete; evidence: {done}\n"
            + item("A-002", "state: agent-owned; depends: A-001")
            + item("A-003", "state: agent-owned; depends: A-001,A-002")
            + item("A-004", "state: awaiting-external-evidence; owner: local-pc; reason: real session check")
            + item("A-005", "state: awaiting-user-authority; depends: A-003; owner: maintainer; reason: stable approval")
            + item("A-006", "state: blocked; owner: host; reason: outage"))
        self.assertEqual(self.ids(groups), {"ready": ["A-002"], "waiting_items": ["A-003"],
                                            "waiting_evidence": ["A-004", "A-006"], "user": ["A-005"]})
        self.assertEqual(groups["waiting_items"][0]["waits_for"], [{"id": "A-002", "state": "agent-owned"}])
        self.assertEqual(groups["waiting_evidence"][0]["reason"], "real session check")
        self.assertEqual(groups["user"][0]["reason"], "stable approval")

    def test_completion_only_prerequisite_does_not_block_the_start(self):
        first = item("A-001", "state: awaiting-external-evidence; owner: local-pc; reason: 24-hour measurement")
        old = self.groups(first + item("A-002", "state: agent-owned; depends: A-001"))
        self.assertEqual(self.ids(old)["waiting_items"], ["A-002"])
        new = self.groups(first + item("A-002", "state: agent-owned; completes-after: A-001"))
        self.assertEqual(self.ids(new)["ready"], ["A-002"])
        self.assertEqual(new["ready"][0]["completes_after"],
                         [{"id": "A-001", "state": "awaiting-external-evidence"}])

    def test_reopened_item_is_work_and_blocks_its_dependents(self):
        old = self.evidence()
        groups = self.groups(
            item("A-001", f"state: reopened; reopened-evidence: {old}; reason: failed ([record](../../research/evidence.md))")
            + item("A-002", "state: agent-owned; depends: A-001"))
        self.assertEqual(self.ids(groups), {"ready": ["A-001"], "waiting_items": ["A-002"]})

    def test_running_and_finished_tasks_are_not_ready(self):
        items = "".join(item(f"A-00{number}", "state: agent-owned") for number in range(1, 7))
        groups = self.groups(items, {
            "A-001": {"record": "reserved", "outcome": "running"},
            "A-002": {"record": "done", "outcome": "done"},
            "A-003": {"record": "trimmed", "outcome": "done"},
            "A-004": {"record": "done", "outcome": "failed"},
            "A-005": {"record": "done", "outcome": "never-started"},
            "A-006": {"record": "unknown", "outcome": None}})
        self.assertEqual(self.ids(groups), {"in_ledger": ["A-001", "A-002", "A-003"],
                                            "ready": ["A-004", "A-005", "A-006"]})
        self.assertIn("running", groups["in_ledger"][0]["reason"])
        self.assertIn("failed", groups["ready"][0]["reason"])

    def test_ledger_is_read_for_agent_work_only_and_fails_as_a_whole(self):
        self.assertEqual(ready.read_ledger(self.root, ["A-001"], lambda root, ident: {"record": ident}),
                         {"A-001": {"record": "A-001"}})

        def broken(root, ident):
            if ident == "A-002":
                raise ready.LedgerError("no answer")
            return {"record": "unknown", "outcome": None}

        with self.assertRaises(ready.LedgerError):
            ready.read_ledger(self.root, ["A-001", "A-002"], broken)

    def test_unusable_ledger_answers_are_errors_not_empty_records(self):
        with mock.patch.object(ready, "hive_command", return_value=None), self.assertRaises(ready.LedgerError):
            ready.slot_status(self.root, "A-001")
        good = {"data": {"task": {"record": "done", "outcome": "done"}}}
        for code, output in ((3, json.dumps(good)), (0, "not json"), (0, "{}"), (0, '{"data":{"task":null}}')):
            answer = subprocess.CompletedProcess([], code, stdout=output, stderr="")
            with self.subTest(output=output), mock.patch.object(ready, "hive_command", return_value="hive"), \
                    mock.patch.object(ready.subprocess, "run", return_value=answer), \
                    self.assertRaises(ready.LedgerError):
                ready.slot_status(self.root, "A-001")
        answer = subprocess.CompletedProcess([], 0, stdout=json.dumps(good), stderr="")
        with mock.patch.object(ready, "hive_command", return_value="hive"), \
                mock.patch.object(ready.subprocess, "run", return_value=answer):
            self.assertEqual(ready.slot_status(self.root, "A-001"), good["data"]["task"])

    def test_command_prints_both_formats_and_never_writes(self):
        self.fragment(item("A-001", "state: agent-owned", "첫 작업")
                      + item("A-002", "state: agent-owned; depends: A-001"))
        before = {path: path.read_bytes() for path in self.root.rglob("*.md")}
        result = self.run_script("--no-ledger", "--output", "json")
        self.assertEqual((result.returncode, result.stderr), (0, ""))
        payload = json.loads(result.stdout)
        self.assertEqual(payload["ledger"]["status"], "skipped")
        self.assertEqual(payload["counts"], {"ready": 1, "waiting_items": 1, "waiting_evidence": 0,
                                             "user": 0, "in_ledger": 0})
        human = self.run_script("--no-ledger").stdout
        self.assertIn("지금 시작 가능: 1개\n- A-001 첫 작업", human)
        self.assertIn("먼저 완료: A-001(agent-owned)", human)
        self.assertIn("주의: 작업자 자리 기록 미확인", human)
        self.assertEqual(before, {path: path.read_bytes() for path in self.root.rglob("*.md")})

    def test_cycle_missing_id_and_bad_arguments_fail(self):
        for items, message in (
            (item("A-001", "state: agent-owned; depends: A-002")
             + item("A-002", "state: agent-owned; completes-after: A-001"), "dependency cycle"),
            (item("A-001", "state: agent-owned; depends: A-009"), "unknown dependency"),
        ):
            with self.subTest(message=message):
                self.fragment(items)
                result = self.run_script("--no-ledger")
                self.assertEqual(result.returncode, 1)
                self.assertIn(message, json.loads(result.stdout)["message"])
        self.assertEqual(self.run_script("--output", "yaml").returncode, 2)
