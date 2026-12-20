"""CI pipeline helpers: change classification, runner-loss retry and Windows test shards."""
from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]


def load(name: str):
    path = ROOT / "scripts/ci" / name
    spec = importlib.util.spec_from_file_location(name.replace("-", "_").removesuffix(".py"), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CLASSIFY = load("classify-changes.py")
RETRY = load("retry-runner-loss.py")


class ChangeClassification(unittest.TestCase):
    compiled = CLASSIFY.compiled_markdown(ROOT)

    def classify(self, *paths, event="pull_request"):
        return CLASSIFY.classify(event, list(paths), self.compiled)

    def test_pushes_and_empty_diffs_run_every_lane(self) -> None:
        for event in ("push", "workflow_dispatch"):
            self.assertEqual(self.classify("docs/a.md", event=event)["platform"], "full")
            self.assertEqual(self.classify("docs/a.md", event=event)["scope"], "product")
        self.assertEqual(self.classify()["scope"], "product")
        self.assertEqual(self.classify()["platform"], "full")

    def test_documentation_only_changes_keep_the_documentation_lane(self) -> None:
        result = self.classify("README.md", "docs/guides/x.md", "docs/site/page.html", ".github/workflows/ci.yml")
        self.assertEqual((result["scope"], result["platform"]), ("documentation", "skip"))

    def test_markdown_that_builds_read_is_product_and_platform(self) -> None:
        self.assertIn("docs/decisions/host-memory-off.md", self.compiled)
        for path in ("harness/skills/x/SKILL.md", "tests/fixtures/managed-blocks/a.md",
                     "docs/decisions/host-memory-off.md", "crates/hive-cli/src/a.md"):
            with self.subTest(path=path):
                result = self.classify(path)
                self.assertEqual((result["scope"], result["platform"]), ("product", "full"))

    def test_rust_install_and_platform_harness_paths_run_windows_and_macos(self) -> None:
        for path in ("crates/hive-cli/src/main.rs", "Cargo.lock", "rust-toolchain.toml", "vendor/x/lib.rs",
                     "scripts/install.ps1", "scripts/install.sh", "scripts/qualify-interactive-cli.py",
                     "scripts/test_artifacts.py", "tests/conformance/integration/test_project_sync.py",
                     "tests/conformance/support/harness.py", "tests/conformance/__init__.py",
                     "harness/manifest.toml", "schemas/run-status.schema.json", "packaging/npm/x.json",
                     "scripts/ci/classify-changes.py", ".config/nextest.toml", "copier.yml",
                     "requirements-conformance.txt", ".gitattributes", "a-new-top-level-file.txt"):
            with self.subTest(path=path):
                self.assertEqual(self.classify(path)["platform"], "full")

    def test_linux_only_product_paths_skip_windows_and_macos(self) -> None:
        result = self.classify("scripts/check-plan-state.py", "tests/conformance/documentation/test_plan_state.py",
                               ".github/workflows/release.yml", "website/index.html", "docs/plans/data.json",
                               "scripts/update-matrix/run.py", "tests/conformance/lanes.toml", "docs/a.md")
        self.assertEqual((result["scope"], result["platform"]), ("product", "skip"))
        self.assertIn("Linux-only", result["reason"])

    def test_ci_workflow_with_product_changes_runs_every_platform(self) -> None:
        result = self.classify(".github/workflows/ci.yml", "scripts/check-plan-state.py")
        self.assertEqual((result["scope"], result["platform"]), ("product", "full"))

    def test_command_line_writes_github_outputs(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            paths = Path(directory) / "paths.txt"
            output = Path(directory) / "output"
            paths.write_text("scripts/check-plan-state.py\n", encoding="utf-8")
            CLASSIFY.main(["--event", "pull_request", "--paths-from", str(paths), "--github-output", str(output)])
            self.assertEqual(output.read_text(encoding="utf-8"), "scope=product\nplatform=skip\n")


def job(identifier, name, conclusion):
    return {"id": identifier, "name": name, "conclusion": conclusion}


class RunnerLossRetry(unittest.TestCase):
    # Shapes copied from CI runs 50138293605 and 50075663542 (2026-12-17).
    lost = "The job was not acquired by Runner of type hosted even after multiple attempts"
    superseded = "Canceling since a higher priority waiting request for ci-CI-pull_request-x exists"
    by_person = "The run was canceled by @maintainer."

    def run_record(self, attempt=1, conclusion="failure"):
        return {"id": 10, "status": "completed", "conclusion": conclusion, "run_attempt": attempt}

    def lost_macos_jobs(self):
        return [job(1, "Rust (Linux build and lint)", "success"),
                job(2, "Transfer producer (macos-latest)", "cancelled"),
                job(3, "Transfer ${{ matrix.producer }} to ${{ matrix.os }}", "skipped"),
                job(4, "Protected merge gate", "failure")]

    def test_runner_loss_alone_is_retried(self) -> None:
        rerun, reason = RETRY.decide(self.run_record(), self.lost_macos_jobs(), {2: [self.lost]}, 10)
        self.assertTrue(rerun)
        self.assertIn("Transfer producer (macos-latest)", reason)

    def test_real_failures_are_never_retried(self) -> None:
        jobs = self.lost_macos_jobs() + [job(5, "Contract and Copier conformance", "failure")]
        self.assertEqual(RETRY.decide(self.run_record(), jobs, {2: [self.lost]}, 10),
                         (False, "job failure: Contract and Copier conformance"))
        jobs = self.lost_macos_jobs() + [job(6, "Rust (Linux full · shard 1/4)", "timed_out")]
        self.assertFalse(RETRY.decide(self.run_record(), jobs, {2: [self.lost]}, 10)[0])

    def test_superseded_or_person_cancelled_runs_are_left_alone(self) -> None:
        jobs = self.lost_macos_jobs() + [job(7, "Platform smoke (windows-latest)", "cancelled")]
        for message in (self.superseded, self.by_person):
            with self.subTest(message=message):
                rerun, reason = RETRY.decide(self.run_record(), jobs, {2: [self.lost], 7: [message]}, 10)
                self.assertFalse(rerun)
                self.assertIn("another reason", reason)
        self.assertEqual(RETRY.decide(self.run_record(), self.lost_macos_jobs(), {2: [self.lost]}, 11),
                         (False, "superseded by run 11"))

    def test_attempt_limit_and_finished_runs(self) -> None:
        self.assertTrue(RETRY.decide(self.run_record(attempt=2), self.lost_macos_jobs(), {2: [self.lost]}, 10)[0])
        self.assertFalse(RETRY.decide(self.run_record(attempt=3), self.lost_macos_jobs(), {2: [self.lost]}, 10)[0])
        self.assertFalse(RETRY.decide(self.run_record(conclusion="success"), [], {}, 10)[0])
        running = dict(self.run_record(), status="in_progress")
        self.assertFalse(RETRY.decide(running, self.lost_macos_jobs(), {2: [self.lost]}, 10)[0])
        self.assertEqual(RETRY.decide(self.run_record(), [job(4, "Protected merge gate", "failure")], {}, 10),
                         (False, "no job lost its runner"))

    def test_workflow_only_reacts_to_finished_ci_runs(self) -> None:
        workflow = yaml.safe_load((ROOT / ".github/workflows/ci-runner-retry.yml").read_text(encoding="utf-8"))
        self.assertEqual(workflow[True]["workflow_run"], {"workflows": ["CI"], "types": ["completed"]})
        self.assertEqual(workflow["permissions"]["actions"], "write")
        retry = workflow["jobs"]["retry"]
        self.assertIn("run_attempt < 3", retry["if"])
        self.assertIn("scripts/ci/retry-runner-loss.py", str(retry["steps"]))


class UnittestShards(unittest.TestCase):
    shard = load("unittest-shard.py")

    def test_every_test_runs_in_exactly_one_shard(self) -> None:
        tests = self.shard.flatten(unittest.defaultTestLoader.loadTestsFromName(
            "tests.conformance.release.test_ci_pipeline.ChangeClassification"))
        self.assertGreater(len(tests), 3)
        chosen = [test.id() for index in (1, 2, 3) for test in self.shard.select(tests, index, 3)]
        self.assertEqual(sorted(chosen), sorted(test.id() for test in tests))
        self.assertEqual(len(chosen), len(set(chosen)))

    def test_import_failures_appear_in_every_shard(self) -> None:
        tests = self.shard.flatten(unittest.defaultTestLoader.loadTestsFromNames(["tests.conformance.no_such_module"]))
        for index in (1, 2):
            self.assertEqual(len(self.shard.select(tests, index, 2)), 1)
        result = unittest.TestResult()
        unittest.TestSuite(self.shard.select(tests, 2, 2)).run(result)
        self.assertFalse(result.wasSuccessful())

    def test_command_line_runs_modules_from_the_repository_root(self) -> None:
        module = "tests.conformance.release.test_ci_pipeline.NextestFreeWorkflow"
        outputs = []
        for index in (1, 2):
            completed = subprocess.run(
                [sys.executable, str(ROOT / "scripts/ci/unittest-shard.py"), "--shard", f"{index}/2", module],
                cwd=ROOT, capture_output=True, text=True, timeout=120, check=False)
            self.assertEqual(completed.returncode, 0, completed.stderr)
            outputs.append(completed.stdout + completed.stderr)
        self.assertIn("shard 1/2: 1 of 2 tests", outputs[0])
        self.assertIn("shard 2/2: 1 of 2 tests", outputs[1])

    def test_shard_argument_is_bounded(self) -> None:
        self.assertEqual(self.shard.parse_shard("2/3"), (2, 3))
        for value in ("0/3", "4/3", "x/3", "3"):
            with self.subTest(value=value), self.assertRaises(Exception):
                self.shard.parse_shard(value)


class NextestFreeWorkflow(unittest.TestCase):
    """Target of the shard command-line test: exactly two quick tests."""

    def test_first(self) -> None:
        self.assertTrue(True)

    def test_second(self) -> None:
        self.assertTrue(True)


class WorkflowShape(unittest.TestCase):
    workflow = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))

    def test_platform_jobs_run_only_for_platform_relevant_changes(self) -> None:
        jobs = self.workflow["jobs"]
        self.assertEqual(jobs["changes"]["outputs"]["platform"], "${{ steps.classify.outputs.platform }}")
        self.assertIn("scripts/ci/classify-changes.py", jobs["changes"]["steps"][1]["run"])
        for job_id in ("conformance-windows", "platform-smoke", "transfer-produce"):
            with self.subTest(job=job_id):
                self.assertIn("needs.changes.outputs.platform == 'full'", jobs[job_id]["if"])
        for job_id in ("rust", "conformance", "copier"):
            with self.subTest(job=job_id):
                self.assertEqual(jobs[job_id]["if"], "needs.changes.outputs.scope == 'product'")

    def test_gate_requires_platform_lanes_unless_the_classifier_skipped_them(self) -> None:
        gate = self.workflow["jobs"]["protected-merge-gate"]["steps"][0]["run"]
        common = gate[:gate.index("full)")]
        full = gate[gate.index("full)"):gate.index("skip)")]
        skip = gate[gate.index("skip)"):]
        for result in ("CONFORMANCE_WINDOWS", "PLATFORM", "TRANSFER"):
            with self.subTest(result=result):
                self.assertIn(f'test "${result}_RESULT" = success', full)
                self.assertIn(f'test "${result}_RESULT" = skipped', skip)
                self.assertNotIn(f"${result}_RESULT", common.replace("grep '_RESULT='", ""))
        for result in ("RUST", "CONFORMANCE", "COPIER"):
            self.assertIn(f'test "${result}_RESULT" = success', common)

    def test_windows_conformance_shards_cover_every_slice_once(self) -> None:
        job = self.workflow["jobs"]["conformance-windows"]
        matrix = job["strategy"]["matrix"]
        self.assertEqual(matrix["shard"], list(range(1, matrix["total"][0] + 1)))
        self.assertFalse(job["strategy"]["fail-fast"])
        self.assertIn("--shard ${{ matrix.shard }}/${{ matrix.total }}", str(job["steps"]))

    def test_upgrade_contract_conformance_runs_on_windows_and_macos(self) -> None:
        modules = ("tests.conformance.contracts.test_upgrade_contract",
                   "tests.conformance.contracts.test_static_contracts")
        windows = str(self.workflow["jobs"]["conformance-windows"]["steps"])
        smoke = self.workflow["jobs"]["platform-smoke"]
        self.assertIn("macos-latest", smoke["strategy"]["matrix"]["os"])
        steps = smoke["steps"]
        build = next(index for index, step in enumerate(steps)
                     if "cargo build -p hive-cli" in str(step.get("run", "")))
        macos = [(index, step) for index, step in enumerate(steps)
                 if all(module in str(step.get("run", "")) for module in modules)]
        self.assertEqual(len(macos), 1)
        index, step = macos[0]
        self.assertGreater(index, build)
        self.assertEqual(step["if"], "runner.os == 'macOS'")
        self.assertEqual(step["env"]["HIVE_BIN"], "${{ github.workspace }}/target/debug/hive")
        for module in modules:
            with self.subTest(module=module):
                self.assertIn(module, windows)
                self.assertIn(module.replace(".", "/") + ".py", CLASSIFY.PLATFORM_TEST_MODULES)

    def test_rust_caches_are_saved_only_by_branch_pushes(self) -> None:
        caches = [step for job in self.workflow["jobs"].values() for step in job.get("steps", [])
                  if str(step.get("uses", "")).startswith("Swatinem/rust-cache@")]
        self.assertGreaterEqual(len(caches), 6)
        for step in caches:
            self.assertRegex(step["uses"], r"@[0-9a-f]{40}$")
            self.assertIn("github.event_name == 'push'", step["with"]["save-if"])
        self.assertNotIn("actions/cache@", (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
