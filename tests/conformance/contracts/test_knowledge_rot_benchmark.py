"""Contracts for the offline knowledge-rot benchmark runner (OV170-076 S1). No hive binary needed."""

from __future__ import annotations

import importlib.util
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts/benchmark-knowledge-rot.py"
FIXTURE = ROOT / "tests/fixtures/knowledge-rot"


def load_runner():
    spec = importlib.util.spec_from_file_location("benchmark_knowledge_rot", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


runner = load_runner()


class FixtureIntegrity(unittest.TestCase):
    def test_fixture_and_answer_key_are_consistent(self) -> None:
        self.assertEqual(runner.check_fixture(FIXTURE), [])

    def test_check_fixtures_cli_passes(self) -> None:
        process = subprocess.run([sys.executable, str(SCRIPT), "--check-fixtures"], cwd=ROOT,
                                 capture_output=True, encoding="utf-8", timeout=60)
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(json.loads(process.stdout)["status"], "passed")

    def test_answer_key_label_pointing_nowhere_is_reported(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            copy = Path(directory) / "knowledge-rot"
            shutil.copytree(FIXTURE, copy)
            queries = runner.read_jsonl(copy / "queries.jsonl")
            queries[0]["gold"] = ["p99-new"]
            with (copy / "queries.jsonl").open("w", encoding="utf-8", newline="\n") as handle:
                for query in queries:
                    handle.write(json.dumps(query, ensure_ascii=False) + "\n")
            problems = runner.check_fixture(copy)
            self.assertTrue(any("p99-new" in problem for problem in problems), problems)

    def test_digest_orders_files_by_case_sensitive_path(self) -> None:
        # Windows Path ordering ignores case; the digest must not depend on the platform.
        with tempfile.TemporaryDirectory() as directory:
            copy = Path(directory) / "knowledge-rot"
            (copy / "project").mkdir(parents=True)
            for name in ("events.jsonl", "queries.jsonl"):
                (copy / name).write_bytes(b"{}\n")
            (copy / "project/a.md").write_bytes(b"a\n")
            (copy / "project/B.md").write_bytes(b"b\n")
            expected = runner.hashlib.sha256()
            for relative in ("events.jsonl", "queries.jsonl", "project/B.md", "project/a.md"):
                expected.update(relative.encode("utf-8") + b"\0")
                expected.update(runner.hashlib.sha256((copy / relative).read_bytes()).digest())
            self.assertEqual(runner.fixture_digest(copy), "sha256:" + expected.hexdigest())

    def test_split_that_follows_language_is_reported(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            copy = Path(directory) / "knowledge-rot"
            shutil.copytree(FIXTURE, copy)
            queries = runner.read_jsonl(copy / "queries.jsonl")
            superseded = [query for query in queries if query["category"] == "superseded"]
            for query in superseded:
                query["split"] = "dev" if runner.query_language(query) == "ko" else "holdout"
            with (copy / "queries.jsonl").open("w", encoding="utf-8", newline="\n") as handle:
                for query in queries:
                    handle.write(json.dumps(query, ensure_ascii=False) + "\n")
            problems = runner.check_fixture(copy)
            self.assertTrue(any(problem.startswith("superseded/ko:") for problem in problems), problems)

    def test_digest_ignores_line_endings(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            copy = Path(directory) / "knowledge-rot"
            shutil.copytree(FIXTURE, copy)
            script = copy / "project/scripts/build.ps1"
            script.write_bytes(script.read_bytes().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))
            self.assertEqual(runner.fixture_digest(copy), runner.fixture_digest(FIXTURE))


class MetricMath(unittest.TestCase):
    EVENTS = {
        "new": {"labels": ["current", "contradicts:old"]},
        "old": {"labels": ["stale-superseded", "contradicts:new"]},
        "da": {"labels": ["current", "duplicate:d01"], "duplicate_group": "d01"},
        "db": {"labels": ["current", "duplicate:d01"], "duplicate_group": "d01"},
        "x": {"labels": ["dangling"]},
        "c": {"labels": ["current"]},
    }

    def scored(self, query: dict, returned: list[str]) -> dict:
        base = {"gold": [], "stale": [], "contradiction_pairs": []}
        return runner.score(base | query, returned, self.EVENTS)

    def test_tiny_example(self) -> None:
        superseded = self.scored({"gold": ["new"], "stale": ["old"], "contradiction_pairs": [["old", "new"]]},
                                 ["c", "old", "new"])
        duplicate = self.scored({"gold": ["da", "db"]}, ["da", "db", "x"])
        no_answer = self.scored({}, ["c"])
        silent = self.scored({}, [])
        self.assertEqual(superseded["reciprocal_rank"], 1 / 3)
        self.assertEqual(superseded["precision_at_5"], 1 / 5)
        self.assertTrue(superseded["stale_hit"] and superseded["contradiction"])
        # The second member of a duplicate group is not a second correct answer.
        self.assertEqual(duplicate["precision_at_5"], 1 / 5)
        self.assertEqual(duplicate["units"], 2)
        metrics = runner.aggregate([superseded, duplicate, no_answer, silent], [100, 50, 10, 0],
                                   [5.0, 6.0, 7.0, 8.0], ["superseded", "duplicate", "no-answer", "no-answer"])
        self.assertEqual(metrics["recall_at_5"], {"value": 1.0, "numerator": 2, "denominator": 2})
        self.assertEqual(metrics["stale_hit_rate"], {"value": 1.0, "numerator": 1, "denominator": 1})
        self.assertEqual(metrics["contradiction_rate"]["value"], 1.0)
        self.assertEqual(metrics["no_answer_injection_rate"], {"value": 0.5, "numerator": 1, "denominator": 2})
        self.assertEqual(metrics["mrr"]["value"], round((1 / 3 + 1) / 2, 4))
        self.assertEqual(metrics["precision_at_5"]["value"], 0.2)
        # 7 returns: old and x are stale; da/db collapse into one unit.
        self.assertEqual(metrics["stale_share"], {"value": round(2 / 7, 4), "numerator": 2, "denominator": 7})
        self.assertEqual(metrics["duplicate_rate"], {"value": round(1 / 7, 4), "numerator": 1, "denominator": 7})
        self.assertEqual(metrics["injection_precision"]["value"], round((1 / 3 + 2 / 3 + 0) / 3, 4))
        self.assertEqual(metrics["bytes_p95"], 100.0)
        self.assertEqual(metrics["count_max"], 3)

    def test_breakdown_by_category_and_language(self) -> None:
        queries = [
            {"query_id": "q1", "split": "dev", "category": "superseded", "long": "머리글 색", "gold": ["new"],
             "stale": ["old"], "contradiction_pairs": [["old", "new"]]},
            {"query_id": "q2", "split": "holdout", "category": "no-answer", "long": "header colour", "gold": [],
             "stale": [], "contradiction_pairs": []},
        ]
        rows = [{"query_id": query_id, "mode": mode, "returned": returned, "unmapped": 0, "bytes": 1,
                 "latency_ms": 1.0}
                for mode in ("retrieve", "hook") for query_id, returned in (("q1", ["old"]), ("q2", ["c"]))]
        metrics = runner.metrics_for(rows, queries, self.EVENTS)["hook"]
        self.assertEqual(sorted(metrics["by_category"]), ["no-answer", "superseded"])
        self.assertEqual(metrics["by_category"]["superseded"]["stale_hit_rate"]["value"], 1.0)
        self.assertEqual(metrics["by_language"]["en"]["no_answer_injection_rate"]["value"], 1.0)
        self.assertEqual(metrics["by_language"]["ko"]["recall_at_5"]["value"], 0.0)
        self.assertEqual(set(metrics["by_language"]["ko"]), {*runner.HEADLINE, "queries"})

    def test_compact_result_round_trips(self) -> None:
        result = {"schema_version": 2, "runs": [{"write": {"claims": {"a": "claim-1", "b": "claim-2"}},
                                                 "queries": [{"query_id": "q1", "returned": ["a"]},
                                                             {"query_id": "q2", "returned": []}]}]}
        text = runner.dump_result(result)
        self.assertEqual(json.loads(text), result)
        self.assertIn('{"query_id": "q1", "returned": ["a"]}', text)
        self.assertIn('"claims": {"a": "claim-1", "b": "claim-2"}', text)

    def test_empty_denominator_is_not_a_number(self) -> None:
        metrics = runner.aggregate([], [], [], [])
        self.assertIsNone(metrics["recall_at_5"]["value"])
        self.assertIsNone(metrics["bytes_p95"])


class Determinism(unittest.TestCase):
    def test_fingerprint_ignores_timing_and_location(self) -> None:
        first = {"runs": [{"metrics": {"hook": {"dev": {"recall_at_5": 0.5, "latency_ms_p95": 12.0}}},
                           "queries": [{"query_id": "q", "returned": ["a"], "latency_ms": 3.1}]}],
                 "elapsed_seconds": 10.0, "platform": {"os": "win32"}}
        second = json.loads(json.dumps(first))
        second["runs"][0]["metrics"]["hook"]["dev"]["latency_ms_p95"] = 99.0
        second["runs"][0]["queries"][0]["latency_ms"] = 42.0
        second["elapsed_seconds"] = 77.0
        second["platform"] = {"os": "linux"}
        self.assertEqual(runner.fingerprint(first), runner.fingerprint(second))
        second["runs"][0]["queries"][0]["returned"] = ["b"]
        self.assertNotEqual(runner.fingerprint(first), runner.fingerprint(second))

    def test_child_environment_hides_the_real_home(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory) / "home"
            env = runner.isolated_env(home, Path(directory) / "env")
            self.assertEqual(env["USERPROFILE"], str(home))
            self.assertEqual(env["HOME"], str(home))
            self.assertNotIn("HIVE_KNOWLEDGE_PROMPT_CONTEXT", env)
            self.assertFalse(any(key.upper().startswith("HIVE_") for key in env))


if __name__ == "__main__":
    unittest.main()
