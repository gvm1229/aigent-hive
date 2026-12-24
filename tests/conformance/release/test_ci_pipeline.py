"""CI pipeline helpers: change classification, runner-loss retry and Windows test shards."""
from __future__ import annotations

import contextlib
import importlib.util
import hashlib
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

import yaml

ROOT = Path(__file__).resolve().parents[3]


def load(name: str, folder: str = "scripts/ci"):
    path = ROOT / folder / name
    spec = importlib.util.spec_from_file_location(name.replace("-", "_").removesuffix(".py"), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CLASSIFY = load("classify-changes.py")
RETRY = load("retry-runner-loss.py")
MAC = load("mac-local-checks.py", "scripts")
LANES = load("test-lanes.py", "scripts")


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
                     "scripts/test-lanes.py", "scripts/ci/cargo-shard-runner.py", "harness/manifest.toml", "schemas/run-status.schema.json", "packaging/npm/x.json",
                     "scripts/ci/classify-changes.py", ".config/nextest.toml", "copier.yml",
                     "requirements-conformance.txt", ".gitattributes", "a-new-top-level-file.txt"):
            with self.subTest(path=path):
                self.assertEqual(self.classify(path)["platform"], "full")

    def test_linux_only_product_paths_skip_windows_and_macos(self) -> None:
        result = self.classify("scripts/check-plan-state.py", "tests/conformance/documentation/test_plan_state.py",
                               ".github/workflows/release.yml", "website/index.html", "docs/plans/data.json",
                               "scripts/update-matrix/run.py", "tests/conformance/lanes.toml",
                               "tests/conformance/lane-times.json", "docs/a.md")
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

    def test_an_empty_shard_passes_only_on_request_and_never_without_tests(self) -> None:
        module = "tests.conformance.release.test_ci_pipeline.NextestFreeWorkflow"
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()), \
                mock.patch.object(sys, "path", list(sys.path)):
            self.assertEqual(self.shard.main(["--shard", "3/3", module]), 1)
            self.assertEqual(self.shard.main(["--allow-empty", "--shard", "3/3", module]), 0)
            self.assertEqual(self.shard.main(["--allow-empty", "--shard", "1/1", "tests.conformance"]), 1)

    def test_shard_argument_is_bounded(self) -> None:
        self.assertEqual(self.shard.parse_shard("2/3"), (2, 3))
        for value in ("0/3", "4/3", "x/3", "3"):
            with self.subTest(value=value), self.assertRaises(Exception):
                self.shard.parse_shard(value)


class CargoShards(unittest.TestCase):
    runner = load("cargo-shard-runner.py")

    def run_shard(self, shard, listing, *options, codes=()):
        started = []
        results = iter(codes)

        def run(command, **_):
            if "--list" in command:
                return subprocess.CompletedProcess(command, 0, stdout=listing)
            started.append(command)
            return subprocess.CompletedProcess(command, next(results, 0))

        with mock.patch.dict(os.environ, HIVE_TEST_SHARD=shard), \
                mock.patch.object(self.runner.subprocess, "run", side_effect=run), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return self.runner.main(["binary", *options]), started

    def test_every_rust_test_runs_in_exactly_one_shard(self) -> None:
        names = [f"module::test_{number}" for number in range(11)]
        listing = "".join(f"{name}: test\n" for name in reversed(names)) + "speed: benchmark\n"
        chosen = []
        for index in (1, 2, 3):
            code, started = self.run_shard(f"{index}/3", listing)
            self.assertEqual(code, 0)
            for command in started:
                self.assertEqual(command[:2], ["binary", "--exact"])
                chosen += command[2:]
        self.assertEqual(sorted(chosen), sorted(names))

    def test_long_name_lists_are_split_without_loss(self) -> None:
        names = [f"test_{number:04}" for number in range(100)]
        batches = self.runner.batches(names, 200)
        self.assertGreater(len(batches), 1)
        self.assertEqual([name for batch in batches for name in batch], names)
        self.assertTrue(all(sum(len(name) + 3 for name in batch) <= 200 for batch in batches))

    def test_failures_bad_shards_and_filters_never_pass(self) -> None:
        with mock.patch.object(self.runner, "batches", return_value=[["a"], ["b"]]):
            self.assertEqual(self.run_shard("1/1", "a: test\nb: test\n", codes=(101, 0))[0], 101)
        self.assertEqual(self.run_shard("1/1", "a: test\n", "a_filter"), (2, []))
        for shard in ("", "0/2", "3/2", "x/2"):
            with self.subTest(shard=shard), self.assertRaises(ValueError):
                self.run_shard(shard, "a: test\n")


class SharedHive(unittest.TestCase):
    shared = load("shared-hive.py")

    def test_only_the_binary_of_this_commit_and_system_with_the_described_bytes_is_installed(self) -> None:
        shared = self.shared
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            built = root / "target" / "debug" / shared.NAME
            built.parent.mkdir(parents=True)
            built.write_bytes(b"binary one")
            folder = root / "target" / "shared-hive"
            with mock.patch.dict(os.environ, {"GITHUB_SHA": "a" * 40}):
                record = shared.pack(folder, root=root)
                self.assertEqual(record["commit"], "a" * 40)
                built.unlink()
                self.assertEqual(shared.install(folder, root=root).read_bytes(), b"binary one")
                (folder / shared.NAME).write_bytes(b"binary two")
                with self.assertRaisesRegex(shared.SharedHiveError, "SHA-256"):
                    shared.install(folder, root=root)
                (folder / shared.NAME).write_bytes(b"binary one")
                for key, value in (("system", "Other"), ("schema_version", 2), ("file", "other"), ("commit", "")):
                    with self.subTest(key=key):
                        (folder / shared.RECORD).write_text(json.dumps({**record, key: value}), encoding="utf-8")
                        with self.assertRaisesRegex(shared.SharedHiveError, key):
                            shared.install(folder, root=root)
                (folder / shared.RECORD).write_text(json.dumps(record), encoding="utf-8")
                shared.install(folder, root=root)
            with mock.patch.dict(os.environ, {"GITHUB_SHA": "b" * 40}), \
                    self.assertRaisesRegex(shared.SharedHiveError, "commit"):
                shared.install(folder, root=root)
            environment = {key: value for key, value in os.environ.items() if key != "GITHUB_SHA"}
            with mock.patch.dict(os.environ, environment, clear=True), \
                    self.assertRaisesRegex(shared.SharedHiveError, "GITHUB_SHA"):
                shared.install(folder, root=root)
            (folder / shared.RECORD).unlink()
            with mock.patch.dict(os.environ, {"GITHUB_SHA": "a" * 40}), self.assertRaises(shared.SharedHiveError):
                shared.install(folder, root=root)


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
        for job_id in ("conformance-windows", "platform-smoke", "platform-unit", "transfer-produce"):
            with self.subTest(job=job_id):
                self.assertIn("needs.changes.outputs.platform == 'full'", jobs[job_id]["if"])
        for job_id in ("rust", "conformance", "copier"):
            with self.subTest(job=job_id):
                self.assertEqual(jobs[job_id]["if"], "needs.changes.outputs.scope == 'product'")

    def test_linux_shards_hold_every_module_of_every_lane_exactly_once(self) -> None:
        lanes = LANES.load_manifest()
        LANES.validate_manifest(lanes)
        times = LANES.load_times("posix")
        job = self.workflow["jobs"]["conformance"]
        self.assertFalse(job["strategy"]["fail-fast"])
        self.assertEqual(set(job["strategy"]["matrix"]), {"include"})
        run = []
        for row in job["strategy"]["matrix"]["include"]:
            shards = LANES.split_modules(lanes[row["lane"]]["modules"], row["total"], times)
            run += shards[row["shard"] - 1]
        self.assertEqual(sorted(run), sorted(LANES.expected_modules()))
        command = next(step["run"] for step in job["steps"] if "test-lanes.py" in str(step.get("run")))
        self.assertIn("--lane ${{ matrix.lane }} --shard ${{ matrix.shard }}/${{ matrix.total }}", command)

    def test_rust_shards_cover_every_slice_once(self) -> None:
        for job_id, triple in (("rust", "X86_64_UNKNOWN_LINUX_GNU"), ("platform-unit", "X86_64_PC_WINDOWS_MSVC")):
            with self.subTest(job=job_id):
                job = self.workflow["jobs"][job_id]
                matrix = job["strategy"]["matrix"]
                self.assertEqual(matrix["shard"], list(range(1, matrix["total"][0] + 1)))
                self.assertFalse(job["strategy"]["fail-fast"])
                step = next(step for step in job["steps"] if "cargo test" in str(step.get("run")))
                self.assertEqual(step["env"]["HIVE_TEST_SHARD"], "${{ matrix.shard }}/${{ matrix.total }}")
                self.assertIn("cargo-shard-runner.py", step["env"][f"CARGO_TARGET_{triple}_RUNNER"])

    def test_conformance_jobs_test_the_one_binary_the_build_job_made(self) -> None:
        jobs = self.workflow["jobs"]
        build = str(jobs["build"]["steps"])
        self.assertIn("cargo build --bin hive --all-features --locked", build)
        self.assertIn("scripts/ci/shared-hive.py pack", build)
        self.assertEqual((jobs["build"]["runs-on"], jobs["conformance"]["runs-on"]), ("ubuntu-latest",) * 2)
        self.assertEqual(jobs["build"]["if"], "needs.changes.outputs.scope == 'product'")
        steps = str(jobs["conformance"]["steps"])
        self.assertEqual(jobs["conformance"]["needs"], ["changes", "build"])
        self.assertIn("scripts/ci/shared-hive.py install", steps)
        self.assertNotIn("cargo build", steps)
        # Windows builds in each job: the wait for a shared build costs more than it saves.
        self.assertIn("cargo build --bin hive --all-features --locked", str(jobs["conformance-windows"]["steps"]))
        gate = jobs["protected-merge-gate"]["steps"][0]["run"]
        self.assertIn('test "$BUILD_RESULT" = success', gate[:gate.index("full)")])

    def test_the_rust_cache_generation_changes_with_the_cargo_profiles(self) -> None:
        # The cache key of Swatinem/rust-cache does not include Cargo.toml profile settings. After
        # a profile change, give RUST_CACHE_GENERATION in ci.yml a new value and record both here.
        profiles = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["profile"]
        digest = hashlib.sha256(json.dumps(profiles, sort_keys=True).encode()).hexdigest()[:16]
        self.assertEqual((self.workflow["env"]["RUST_CACHE_GENERATION"], digest), ("2", "366ce9a564d0fbca"))

    def test_the_gate_waits_for_every_other_job(self) -> None:
        jobs = self.workflow["jobs"]
        # transfer-consume needs transfer-produce, so its result covers both.
        self.assertEqual(set(jobs["protected-merge-gate"]["needs"]),
                         set(jobs) - {"protected-merge-gate", "transfer-produce"})

    def test_gate_requires_platform_lanes_unless_the_classifier_skipped_them(self) -> None:
        gate = self.workflow["jobs"]["protected-merge-gate"]["steps"][0]["run"]
        common = gate[:gate.index("full)")]
        full = gate[gate.index("full)"):gate.index("skip)")]
        skip = gate[gate.index("skip)"):]
        for result in ("CONFORMANCE_WINDOWS", "PLATFORM", "PLATFORM_UNIT", "TRANSFER"):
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

    def test_upgrade_contract_conformance_runs_on_windows_and_the_mac(self) -> None:
        windows = str(self.workflow["jobs"]["conformance-windows"]["steps"])
        mac = dict(MAC.steps())["contracts"]
        for module in ("tests.conformance.contracts.test_upgrade_contract",
                       "tests.conformance.contracts.test_static_contracts"):
            with self.subTest(module=module):
                self.assertIn(module, windows)
                self.assertIn(module, mac)
                self.assertIn(module.replace(".", "/") + ".py", CLASSIFY.PLATFORM_TEST_MODULES)

    def test_everyday_ci_never_waits_for_a_mac(self) -> None:
        for job_id, job in self.workflow["jobs"].items():
            with self.subTest(job=job_id):
                self.assertNotIn("macos-", str([job["runs-on"], job.get("strategy")]))
                self.assertNotIn("macOS", str([step.get("if", "") for step in job["steps"]]))

    def test_every_former_macos_check_still_has_an_owner(self) -> None:
        mac = " ".join(" ".join(command) for _, command in MAC.steps())
        for kept in ("update_bridge", "clippy", "--locked workspace", "produce --multi",
                     "consume --multi", "--require-cross-os"):
            with self.subTest(kept=kept):
                self.assertIn(kept, mac)
        path = ROOT / ".github/workflows/macos-hosted-checks.yml"
        hosted = yaml.safe_load(path.read_text(encoding="utf-8"))
        runs = " ".join(str(step.get("run", "")) for step in hosted["jobs"]["macos"]["steps"])
        for kept in ("qualify-interactive-cli.py", "posix-legacy-ci.py npm-retired direct",
                     "--legacy-version 0.13.2-test.1 direct", "native-core-removal.py npm"):
            with self.subTest(kept=kept):
                self.assertIn(kept, runs)
        for script in ("qualify-interactive-cli.py", "posix-legacy-ci.py", "native-core-removal.py"):
            with self.subTest(refused=script):
                self.assertNotIn(script, mac)

    def test_mac_checks_refuse_other_systems_and_say_so(self) -> None:
        for arguments in ([], ["--only", "no-such-step"]):
            with self.subTest(arguments=arguments), \
                    mock.patch.object(MAC.platform, "system", return_value="Linux"), \
                    contextlib.redirect_stdout(io.StringIO()) as printed:
                self.assertEqual(MAC.main(arguments), 2)
                self.assertIn("mac-local-checks: FAIL", printed.getvalue())

    def test_a_check_that_did_not_run_is_never_a_pass(self) -> None:
        clean = {"rev-parse": "a" * 40, "status": ""}
        with mock.patch.object(MAC.platform, "system", return_value="Darwin"), \
                mock.patch.object(MAC, "output", side_effect=lambda *command: clean[command[1]]), \
                mock.patch.object(MAC, "fetch_windows_transfer", return_value="no archive"), \
                contextlib.redirect_stdout(io.StringIO()) as printed:
            self.assertEqual(MAC.main(["--only", "transfer-from-windows"]), 1)
        self.assertIn("NOT RUN transfer-from-windows (no archive)", printed.getvalue())
        self.assertIn("**FAIL**", printed.getvalue())

    def test_release_builds_the_arm64_mac_package_on_intel_and_the_mac_runs_it(self) -> None:
        path = ROOT / ".github/workflows/release.yml"
        unix = yaml.safe_load(path.read_text(encoding="utf-8"))["jobs"]["unix"]
        row = next(row for row in unix["strategy"]["matrix"]["include"]
                   if row["target"] == "aarch64-apple-darwin")
        self.assertEqual(row["runner"], "macos-15-intel")
        moved = {"Qualify exact and grounded source graph questions": "candidate-source-graph",
                 "Verify native runtime": "candidate-version",
                 "Qualify every public stable predecessor": "candidate-predecessors"}
        steps = {step.get("name"): step for step in unix["steps"]}
        on_mac = dict(MAC.candidate_steps(Path("work"), "0.17.0", "0.17.0-test.28"))
        for name, owner in moved.items():
            with self.subTest(step=name):
                self.assertIn("matrix.target != 'aarch64-apple-darwin'", steps[name]["if"])
                self.assertIn(owner, on_mac)
        self.assertIn("--require-graphify-preview", on_mac["candidate-source-graph"])
        for name in ("Verify native architecture", "Apply and verify explicit macOS ad-hoc signature",
                     "Generate GitHub artifact attestations"):
            with self.subTest(kept=name):
                self.assertNotIn("aarch64", str(steps[name].get("if", "")))

    def candidate(self, folder: Path, recorded: str | None = None) -> None:
        archive = folder / "aigent-hive-0.17.0-aarch64-apple-darwin.tar.gz"
        with tarfile.open(archive, "w:gz") as made:
            item = tarfile.TarInfo("aigent-hive-0.17.0-aarch64-apple-darwin/hive")
            item.size = 4
            made.addfile(item, io.BytesIO(b"hive"))
        digest = recorded or hashlib.sha256(archive.read_bytes()).hexdigest()
        Path(f"{archive}.sha256").write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
        (folder / "aigent-hive-darwin-arm64-0.17.0-test.28.tgz").write_bytes(b"npm")

    def test_mac_checks_only_an_authentic_candidate_of_this_commit(self) -> None:
        with tempfile.TemporaryDirectory() as made, \
                mock.patch.object(MAC, "output", return_value="a" * 40), \
                mock.patch.object(MAC.subprocess, "run") as run:
            work = Path(made)
            with self.assertRaisesRegex(ValueError, "was built from"):
                MAC.fetch_candidate("7", "b" * 40, work)
            run.assert_not_called()
            self.candidate(work, "0" * 64)
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                MAC.fetch_candidate("7", "a" * 40, work)
            self.candidate(work)
            self.assertEqual(MAC.fetch_candidate("7", "a" * 40, work), ("0.17.0", "0.17.0-test.28"))
            self.assertEqual((work / MAC.CANDIDATE).read_bytes(), b"hive")
            verified = [call.args[0] for call in run.call_args_list if "attestation" in call.args[0]]
            self.assertEqual(len(verified), 2)
            home = MAC.isolated_home(work)
            self.assertTrue(Path(home["HOME"]).is_relative_to(work))
            self.assertTrue(Path(home["CODEX_HOME"]).is_relative_to(work))

    def test_candidate_version_check_reads_the_shown_build(self) -> None:
        for shown, code in (("AIgent Hive v0.17.0-test #28 · developer test build", 0),
                            ("AIgent Hive v0.17.0-test #27 · developer test build", 1),
                            ("AIgent Hive v0.17.0 (released 2027-01-01)", 1)):
            script = ("import subprocess, types\nsubprocess.run = lambda command, **_: "
                      "types.SimpleNamespace(stdout={'--version': " + repr(shown)
                      + ", 'doctor': 'aigent-hive 0.17.0'}[command[1]])\n" + MAC.VERSION_CHECK)
            with self.subTest(shown=shown):
                done = subprocess.run([sys.executable, "-X", "utf8", "-c", script, "hive", "0.17.0",
                                       "0.17.0-test.28"], capture_output=True, check=False)
                self.assertEqual(done.returncode, code, done.stderr)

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
