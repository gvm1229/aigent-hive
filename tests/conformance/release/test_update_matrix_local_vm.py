"""Update-matrix cells in a disposable macOS virtual machine: proof, host runner, joined verdict."""

from __future__ import annotations

import copy
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
HERE = ROOT / "scripts/update-matrix"
FAKE_TART = ROOT / "tests/fixtures/update-matrix-fake-tart.py"


def load(name: str):
    if str(HERE) not in sys.path:
        sys.path.insert(0, str(HERE))
    spec = importlib.util.spec_from_file_location(f"local_vm_{name}", HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


place = load("place")
matrix = load("matrix")
local_vm = load("local_vm")
joined = load("joined")

# Invented values: nothing here is a measurement of a Tart machine.
VM = {"hv_vmm_present": "1", "hw_model": "TestVM1,1", "cpu_brand": "Test CPU (VM)", "platform_model": "TestVM1,1",
      "platform_manufacturer": "Test", "virtio_classes": ["TestVirtIODisk"]}
REAL = {"hv_vmm_present": "0", "hw_model": "Mac14,2", "cpu_brand": "Apple M2", "platform_model": "Mac14,2",
        "platform_manufacturer": "Apple Inc.", "virtio_classes": []}
PINS = place.load_settings()["pins"]
TOOLS = {key: PINS[key] for key in ("node", "npm", "python")}
SETTINGS = {"schema_version": 1, "state": "measured", "pins": PINS, "real_mac": REAL,
            "vm": {**VM, "os_version": "15.8.3", "local_accounts": 2},
            "comparison": {"github_run": "1", "cells": ["0.17.0-test.37", "0.13.1"]}}
NOW = 1_800_000_000
FACTS = {"platform": "darwin", "machine": "arm64", "hardware": VM, "os_version": "15.8.3", "tools": TOOLS,
         "dedicated_user": True, "local_accounts": 2, "github_variables": [], "credential_variables": [],
         "foreign_mount_types": [], "shared_folder": False, "home_traces": [], "unexpected_home_entries": 0,
         "host_apps": [], "free_gib": 60, "boot_time": NOW - 120}
REQUEST = {"nonce": "a" * 64, "os": "macos", "version": "0.11.0", "package_version": "0.17.0-test.38"}
COMMIT = "c" * 40


def changed(value: dict, path: str, new) -> dict:
    result = copy.deepcopy(value)
    *parents, last = path.split(".")
    target = result
    for key in parents:
        target = target[key]
    target[last] = new
    return result


class Proof(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.mark()

    def mark(self, written: int = NOW - 60, **changes):
        marker = {**REQUEST, "commit": COMMIT, "clone": "hive-matrix-0.11.0-aaaaaaaa", **changes}
        (self.root / place.MARKER).write_text(json.dumps(marker), encoding="utf-8")
        os.utime(self.root / place.MARKER, (written, written))

    def failed(self, facts=FACTS, settings=SETTINGS) -> dict:
        return place.failures(facts, settings, REQUEST, self.root, NOW)

    def test_only_the_complete_proof_passes(self):
        self.assertEqual(self.failed(), {})

    def test_every_single_condition_refuses_alone_and_is_named(self):
        cases = {
            "platform": [("platform", "win32"), ("platform", "linux"), ("machine", "x86_64")],
            "virtual-machine": [("hardware.hv_vmm_present", "0"), ("hardware.hv_vmm_present", None)],
            "hardware": [("hardware.cpu_brand", "Apple M2"), ("hardware.virtio_classes", None),
                         ("hardware.hw_model", "Mac14,2")],
            "os-version": [("os_version", "15.8.4"), ("os_version", None)],
            "tools": [("tools.node", "v24.25.0"), ("tools.npm", None), ("tools.python", "3.13.18")],
            "dedicated-user": [("dedicated_user", False)],
            "accounts": [("local_accounts", 3), ("local_accounts", None)],
            "no-github-variables": [("github_variables", ["GITHUB_ACTIONS"])],
            "no-credential-variables": [("credential_variables", ["NPM_TOKEN"])],
            "no-shared-folders": [("foreign_mount_types", ["virtiofs"]), ("foreign_mount_types", None),
                                  ("shared_folder", True)],
            "clean-home": [("home_traces", [".hive"]), ("home_traces", None), ("unexpected_home_entries", 1)],
            "no-host-apps": [("host_apps", ["Claude"])],
            "free-disk": [("free_gib", 19), ("free_gib", None)],
        }
        for condition, changes in cases.items():
            for key, value in changes:
                with self.subTest(condition=condition, key=key, value=value):
                    names = set(self.failed(changed(FACTS, key, value)))
                    self.assertIn(condition, names)
                    self.assertLessEqual(names, {condition, "hardware"})
        self.assertEqual(set(cases) | {"measured", "clone-marker"}, set(place.CONDITIONS))

    def test_unmeasured_or_useless_expected_values_refuse(self):
        self.assertIn("measured", self.failed(settings=changed(SETTINGS, "state", "not-measured")))
        for key, value in (("vm.hw_model", None), ("vm.virtio_classes", []), ("vm.hw_model", "Mac14,2"),
                           ("vm.hv_vmm_present", "0"), ("real_mac.hv_vmm_present", "1"), ("real_mac.cpu_brand", None),
                           ("vm", None), ("real_mac", {**VM, "hv_vmm_present": "0", "hw_model": "Other"})):
            with self.subTest(key=key, value=value):
                self.assertIn("measured", self.failed(settings=changed(SETTINGS, key, value)))

    def test_the_marker_belongs_to_one_run_of_one_fresh_clone(self):
        cases = {"in the image": {"written": NOW - 9000}, "future": {"written": NOW + 900},
                 "other nonce": {"nonce": "b" * 64}, "no nonce": {"nonce": "x"}, "other cell": {"version": "0.13.1"},
                 "other package": {"package_version": "0.17.0-test.39"}, "no commit": {"commit": "HEAD"},
                 "other clone": {"clone": "base"}}
        for name, options in cases.items():
            with self.subTest(name):
                self.mark(**options)
                self.assertEqual(set(self.failed()), {"clone-marker"})
        self.mark()
        self.assertEqual(set(self.failed(changed(FACTS, "boot_time", None))), {"clone-marker"})
        self.mark(written=NOW - 60)
        self.assertEqual(set(self.failed(changed(FACTS, "boot_time", NOW - 9000))), {"clone-marker"})
        (self.root / place.MARKER).unlink()
        self.assertEqual(set(self.failed()), {"clone-marker"})

    def test_a_second_cell_in_the_same_clone_is_refused(self):
        now = int(time.time())
        facts = {**FACTS, "boot_time": now - 60}
        self.mark(written=now)
        where = place.require_local_vm(REQUEST, facts=facts, settings=SETTINGS, root=self.root)
        self.assertEqual((where["kind"], where["commit"]), ("local-vm", COMMIT))
        self.assertEqual(place.receipt_problems(where, SETTINGS), [])
        self.assertNotIn(REQUEST["nonce"], json.dumps(where))
        self.mark(written=now)
        with self.assertRaises(place.Refused) as refused:
            place.require_local_vm(REQUEST, facts=facts, settings=SETTINGS, root=self.root)
        self.assertEqual(set(refused.exception.failures), {"clone-marker"})

    def test_a_real_mac_is_refused_by_many_facts(self):
        facts = {**FACTS, "hardware": REAL, "dedicated_user": False, "home_traces": [".hive", ".claude"],
                 "host_apps": ["Claude"], "local_accounts": 1}
        self.assertLessEqual({"virtual-machine", "hardware", "dedicated-user", "clean-home", "no-host-apps", "accounts"},
                             set(self.failed(facts)))
        # Even expected values copied from that Mac do not let it in.
        self.assertIn("measured", self.failed(facts, changed(SETTINGS, "vm", {**SETTINGS["vm"], **REAL})))

    def test_facts_are_read_from_system_output_without_personal_data(self):
        answers = {
            "kern.hv_vmm_present": "1", "hw.model": "TestVM1,1", "machdep.cpu.brand_string": "Test CPU (VM)",
            "kern.boottime": "{ sec = 1800000000, usec = 5 } Fri", "-productVersion": "15.8.3",
            "UniqueID": "_www 70\nroot 0\nadmin 501\nhivematrix 502",
            "IOPlatformExpertDevice": '"IOPlatformSerialNumber" = "SECRET1"\n"model" = <"TestVM1,1">\n"manufacturer" = <"Test">',
            "-w0": "+-o disk <class TestVirtIODisk, id 0x1>\n+-o other <class IOThing, id 0x2>",
        }
        mounts = ("/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\ndevfs on /dev (devfs, local, nobrowse)\n"
                  "map auto_home on /System/Volumes/Data/home (autofs, automounted, nobrowse)\n"
                  "share on /Volumes/My Shared Files (virtiofs, nodev)")

        def run(*command):
            return mounts if command == ("/sbin/mount",) else answers.get(command[-1])

        facts = place.collect(run, {"HOME": "/Users/someone", "NPM_TOKEN": "x", "CI": "true"},
                              lambda: ("someone", str(self.root)), lambda path: path.endswith((".codex", "Claude.app")))
        self.assertEqual(facts["hardware"], VM)
        self.assertEqual((facts["os_version"], facts["local_accounts"], facts["boot_time"]), ("15.8.3", 2, 1800000000))
        self.assertEqual(facts["foreign_mount_types"], ["virtiofs"])
        self.assertEqual((facts["home_traces"], facts["host_apps"]), ([".codex"], ["Claude"]))
        self.assertEqual((facts["github_variables"], facts["credential_variables"]), (["CI"], ["NPM_TOKEN"]))
        self.assertFalse(facts["dedicated_user"])
        text = json.dumps(facts)
        self.assertNotIn("SECRET1", text)
        self.assertNotIn("someone", text)
        self.assertEqual(place.mount_types("strange line"), ["unreadable"])
        self.assertIsNone(place.mount_types(None))

    def test_the_probe_also_runs_from_standard_input(self):
        result = subprocess.run([sys.executable, "-", "probe"], input=(HERE / "place.py").read_text(encoding="utf-8"),
                                capture_output=True, text=True, encoding="utf-8", cwd=self.root, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(set(json.loads(result.stdout)), set(FACTS))

    def test_recording_two_probes_asks_for_a_new_comparison(self):
        probe = {"hardware": VM, "os_version": "15.8.3", "local_accounts": 2}
        saved = place.record(probe, {"hardware": REAL}, SETTINGS)
        self.assertIsNone(place.settings_problem(saved))
        self.assertIsNone(saved["comparison"])
        with self.assertRaises(SystemExit):
            place.record({**probe, "hardware": REAL}, {"hardware": REAL}, SETTINGS)


class CellDriver(unittest.TestCase):
    """The real command on this computer, which is never a disposable machine."""

    def run_cell(self, *extra: str, **variables: str):
        with tempfile.TemporaryDirectory() as folder:
            return subprocess.run(
                [sys.executable, str(HERE / "run_cell.py"), "--scope", "nightly", "--registry", "public-test", "--os", "macos",
                 "--version", "0.11.0", "--package-version", "0.17.0-test.38", "--product-version", "0.17.0",
                 "--work", f"{folder}/work", "--npm-cache", f"{folder}/cache", "--receipt", f"{folder}/r.json", *extra],
                capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
                env={**os.environ, "RUNNER_TEMP": folder, **variables})

    def test_the_local_option_is_refused_and_names_the_conditions(self):
        result = self.run_cell("--place", "local-vm", "--clone-nonce", "a" * 64, GITHUB_ACTIONS="true",
                               RUNNER_ENVIRONMENT="github-hosted")
        self.assertEqual(result.returncode, 2)
        for name in ("dedicated-user", "clone-marker", "no-github-variables"):
            self.assertIn(name + ":", result.stderr)

    def test_the_variables_of_github_on_a_pc_do_not_start_a_cell(self):
        with self.assertRaises(place.Refused) as refused:
            place.require_github({"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted"}, lambda: False)
        self.assertEqual(set(refused.exception.failures), {"runner-account"})
        with self.assertRaises(place.Refused):
            place.require_github({}, lambda: True)
        where = place.require_github({"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted",
                                      "GITHUB_SHA": COMMIT, "GITHUB_RUN_ID": "7"}, lambda: True)
        self.assertEqual((where["kind"], where["commit"], where["run_id"]), ("github-hosted", COMMIT, "7"))


class HostRunner(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.state, self.output = self.folder / "state", self.folder / "out"
        (self.state / "machines/base").mkdir(parents=True)
        self.output.mkdir()
        self.archive = self.folder / "commit.tar"
        self.archive.write_bytes(b"commit")
        self.stop = threading.Event()
        self.request = {"commit": COMMIT, "package_version": "0.17.0-test.38", "cells": ["0.11.0", "0.13.1"],
                        "scope": "test-release", "base_image": "base", "boot_timeout": 20, "boot_poll": 0.02,
                        "cell_timeout": 60}

    def run_cells(self, mode: str, parallel: int = 1) -> list[dict]:
        tart = local_vm.Tart([sys.executable, str(FAKE_TART), str(self.state), mode], self.stop)
        return local_vm.run_cells(tart, self.request, self.archive, self.output, parallel)

    def calls(self) -> list[list[str]]:
        return [json.loads(line) for line in (self.state / "calls.jsonl").read_text(encoding="utf-8").splitlines()]

    def left(self) -> list[str]:
        return sorted(path.name for path in (self.state / "machines").iterdir())

    def test_each_cell_gets_its_own_clone_and_only_receipt_and_log_come_out(self):
        with mock.patch.dict(os.environ, {"GH_TOKEN": "do-not-pass"}):
            tart = local_vm.Tart(["tart"], self.stop)
            self.assertNotIn("GH_TOKEN", tart.env)
            results = self.run_cells("pass")
        self.assertEqual([(r["passed"], r["problems"]) for r in results], [(True, []), (True, [])])
        self.assertEqual(self.left(), ["base"])
        self.assertEqual(sorted(path.relative_to(self.output).as_posix() for path in self.output.rglob("*") if path.is_file()),
                         ["receipt-macos-0.11.0/receipt-macos-0.11.0.json", "receipt-macos-0.11.0/run.log",
                          "receipt-macos-0.13.1/receipt-macos-0.13.1.json", "receipt-macos-0.13.1/run.log"])
        markers = [json.loads(path.read_text(encoding="utf-8")) for path in self.state.glob("marker-*.json")]
        self.assertEqual(len({marker["nonce"] for marker in markers}), 2)
        self.assertEqual({marker["commit"] for marker in markers}, {COMMIT})
        for call in self.calls():
            self.assertNotIn("do-not-pass", " ".join(call))
            if call[0] == "run":
                self.assertEqual(call[1:-1], ["--no-graphics", "--no-audio", "--no-clipboard"])
        cell = next(call for call in self.calls() if "--clone-nonce" in call)
        self.assertEqual(cell[cell.index("--product-version") + 1], "0.17.0")
        self.assertIn("-i", cell)

    def test_a_commit_larger_than_one_exec_can_carry_arrives_whole(self):
        self.request["cells"] = ["0.11.0"]
        self.archive.write_bytes(os.urandom(1024) * (40 * 1024) + b"end")
        self.assertEqual(self.run_cells("pass")[0]["problems"], [])
        arrived = next(self.state.glob("commit-*.tar"))
        self.assertEqual(arrived.read_bytes(), self.archive.read_bytes())

    @unittest.skipUnless(Path("/usr/bin/shasum").is_file(), "the guest's own commands exist only on a Mac")
    def test_the_guest_unpacks_only_the_archive_of_the_host(self):
        (self.folder / "file").write_text("content", encoding="utf-8")
        subprocess.run(["tar", "-cf", str(self.archive), "-C", str(self.folder), "file"], check=True)
        data, guest = self.archive.read_bytes(), self.folder / "guest"
        for given, passes in ((data, True), (data[:-512], False)):
            with self.subTest(passes=passes):
                for part in (given[:700], given[700:]):
                    subprocess.run(["/bin/sh", "-c", local_vm.ADD_PART, "sh", str(guest)], input=part, check=True)
                result = subprocess.run(["/bin/sh", "-c", local_vm.UNPACK, "sh", str(guest), hashlib.sha256(data).hexdigest()],
                                        capture_output=True, check=False)
                self.assertEqual((result.returncode == 0, (guest / "source/file").is_file()), (passes, passes))
                shutil.rmtree(guest)

    def test_the_clone_is_deleted_after_every_kind_of_failure(self):
        self.request["cells"] = ["0.11.0"]
        for mode, text in (("cell-fails", "verdict fail"), ("clone-fails", "no space left"), ("no-agent", "guest agent"),
                           ("loses-part", "differs from the one of the host")):
            with self.subTest(mode):
                self.request["boot_timeout"] = 1 if mode == "no-agent" else 20
                self.output = self.folder / mode
                self.output.mkdir()
                result = self.run_cells(mode)[0]
                self.assertFalse(result["passed"])
                self.assertIn(text, result["problems"][0])
                self.assertEqual(self.left(), ["base"])
        self.assertTrue((self.folder / "cell-fails/receipt-macos-0.11.0/receipt-macos-0.11.0.json").is_file())

    def test_a_stop_deletes_the_clone_and_starts_no_other_cell(self):
        def press():
            deadline = time.monotonic() + 30
            while not (self.state / "cell-started").exists() and time.monotonic() < deadline:
                time.sleep(0.02)
            self.stop.set()

        thread = threading.Thread(target=press)
        thread.start()
        started = time.monotonic()
        results = self.run_cells("hangs")
        thread.join()
        self.assertLess(time.monotonic() - started, 50)
        self.assertEqual([r["passed"] for r in results], [False, False])
        self.assertIn("not started", results[1]["problems"][0])
        self.assertEqual(self.left(), ["base"])

    def test_a_clone_that_stays_is_reported(self):
        self.request["cells"] = ["0.11.0"]
        result = self.run_cells("undeletable")[0]
        self.assertFalse(result["passed"])
        self.assertIn("tart delete hive-matrix-0.11.0-", result["problems"][0])

    def test_never_more_than_two_machines_and_never_over_a_leftover(self):
        for name in ("someone", "other"):
            (self.state / "machines" / name).mkdir()
        (self.state / "someone.running").touch()
        with self.assertRaisesRegex(local_vm.Failed, "at most 2"):
            self.run_cells("pass", parallel=2)
        (self.state / "machines/hive-matrix-old").mkdir()
        with self.assertRaisesRegex(local_vm.Failed, "hive-matrix-old"):
            self.run_cells("pass")
        self.request["base_image"] = "missing"
        with self.assertRaisesRegex(local_vm.Failed, "downloads none"):
            self.run_cells("pass")
        self.assertNotIn("clone", [call[0] for call in self.calls()])

    def test_arguments_are_checked_and_other_computers_refused(self):
        good = ["--commit", COMMIT, "--package-version", "0.17.0-test.38", "--cells", "0.11.0", "--base-image", "base",
                "--output", str(self.folder / "new")]
        self.assertEqual((local_vm.parse(good).parallel, local_vm.parse(good).cells), (1, ["0.11.0"]))
        for option, value in (("--commit", "HEAD"), ("--package-version", "latest"), ("--cells", "0.11.0,0.11.0"),
                              ("--cells", "9.9.9"), ("--base-image", "hive-matrix-x"), ("--base-image", "--dir=/"),
                              ("--output", str(self.folder)), ("--parallel", "3")):
            with self.subTest(option=option, value=value), mock.patch("sys.stderr"), self.assertRaises(SystemExit):
                local_vm.parse([*good, f"{option}={value}"])
        with mock.patch.object(local_vm.sys, "platform", "linux"), self.assertRaisesRegex(SystemExit, "Apple silicon"):
            local_vm.main(good)


INTEGRITY = "sha512-" + "A" * 86 + "=="
DIGEST = "d" * 64
SCOPE = "test-release"


def receipt(os_name: str, version: str, kind: str, **changes) -> dict:
    where = {"kind": kind, "commit": COMMIT, "scripts_sha256": DIGEST}
    if kind == "local-vm":
        where.update(os_version="15.8.3", tools=TOOLS, clone="hive-matrix-x", nonce_sha256=version.encode().hex().ljust(64, "0"),
                     proof={"conditions": {name: True for name in place.CONDITIONS}, "hardware": VM})
    else:
        where["run_id"] = "7"
    runs = [{"id": run.id, "status": "pass", "reason": None, "installed_binary_sha256": os_name}
            for run in matrix.runs_for(SCOPE, os_name, version, "public-test")]
    return {"schema_version": 3, "place": where, "scope": SCOPE, "registry": "public-test", "os": os_name,
            "platform_package": os_name, "version": version, "verdict": "pass", "problems": [], "runs": runs,
            "candidate": {"package_version": "0.17.0-test.38", "umbrella_integrity": INTEGRITY,
                          "platform_integrity": os_name, "binary_sha256": os_name}, **changes}


def plan_entry(os_name: str, version: str) -> dict:
    return {"os": os_name, "version": version, "bundle": matrix.bundle(version),
            "runs": len(matrix.runs_for(SCOPE, os_name, version, "public-test"))}


def github_job(attempt: int, planned: dict, **changes) -> dict:
    return {"attempt": attempt, "id": attempt * 10, "name": joined.job_name(planned), "conclusion": "cancelled",
            "runner_id": 0, "runner_name": "", "steps": 0, "messages": [joined.NO_RUNNER], **changes}


class JoinedVerdict(unittest.TestCase):
    def setUp(self):
        self.cell = plan_entry("macos", "0.11.0")
        self.planned = [plan_entry("linux", "0.11.0"), plan_entry("macos", "0.13.1"), self.cell]
        self.github = [receipt("linux", "0.11.0", "github-hosted"), receipt("macos", "0.13.1", "github-hosted")]
        self.local = [receipt("macos", "0.11.0", "local-vm")]
        self.evidence = {"run_id": "7", "path": joined.WORKFLOW, "status": "completed", "head_sha": COMMIT, "attempts": 2,
                         "url": "https://example.invalid/7",
                         "jobs": [github_job(1, self.cell), github_job(2, self.cell)]}

    def verdict(self, settings=SETTINGS, expected=INTEGRITY) -> tuple[bool, str]:
        return joined.verdict(self.planned, self.github, self.local, self.evidence, settings, DIGEST, expected)

    def refused(self, text: str, **options):
        passed, summary = self.verdict(**options)
        self.assertFalse(passed, summary)
        self.assertIn(text, summary)

    def test_a_cell_that_never_started_may_come_from_the_virtual_machine(self):
        passed, summary = self.verdict()
        self.assertTrue(passed, summary)
        self.assertIn("| macos | 0.11.0 | C | pass 25 | pass | 로컬 VM |", summary)
        self.assertIn("https://example.invalid/7/job/10", summary)
        self.assertIn("증명하지 않는 것", summary)

    def test_the_normal_verdict_never_takes_a_local_receipt(self):
        passed, summary = joined.aggregate.summarize(self.planned, self.github + self.local, INTEGRITY)
        self.assertFalse(passed)
        self.assertIn("합친 판정", summary)

    def test_a_cell_that_ran_on_github_cannot_be_replaced(self):
        for changes, text in (({"conclusion": "failure", "runner_id": 5, "steps": 3}, "결과 failure"),
                              ({"conclusion": "success", "runner_id": 5, "steps": 3}, "결과 success"),
                              ({"runner_id": 5}, "시작함"), ({"steps": 2}, "시작함"),
                              ({"messages": ["The operation was canceled."]}, "실행기 부족이 아님")):
            with self.subTest(changes):
                # An early attempt counts as much as the last one.
                self.evidence["jobs"][0] = github_job(1, self.cell, **changes)
                self.refused(text)
        self.evidence["jobs"] = [github_job(2, self.cell)]
        self.refused("기록 0개")
        self.evidence["jobs"] = [github_job(1, self.cell), github_job(2, self.cell)]
        self.github.append(receipt("macos", "0.11.0", "github-hosted", verdict="fail"))
        self.refused("영수증이 이미 있는 칸")

    def test_missing_failed_or_foreign_receipts_never_pass(self):
        good = self.local[0]
        failed = copy.deepcopy(good)
        failed["runs"][3]["status"] = "fail"
        failed["verdict"] = "fail"
        short = copy.deepcopy(good)
        short["runs"].pop()
        cases = {
            "통과한 영수증이 아님": failed, "실행 목록이 계획과 다름": short,
            "커밋이 서로 다름": changed(good, "place.commit", "e" * 40),
            "행렬 도구가 서로 다름": changed(good, "place.scripts_sha256", "e" * 64),
            "작업마다 다른 후보 바이트": changed(good, "candidate.umbrella_integrity", INTEGRITY.replace("A", "B")),
            "macos 묶음의 바이트가 서로 다름": changed(good, "candidate.platform_integrity", "other"),
            "every condition": changed(good, "place.proof.conditions.clean-home", False),
            "measured virtual machine": changed(good, "place.proof.hardware.hw_model", "Mac14,2"),
            "pinned versions": changed(good, "place.tools.node", "v1"),
            "로컬 VM 영수증이 아님": changed(good, "place.kind", "github-hosted"),
        }
        for text, bad in cases.items():
            with self.subTest(text):
                self.local = [bad]
                self.refused(text)
        self.local = [good]
        self.github.pop(0)
        self.refused("영수증 없음")

    def test_only_planned_macos_cells_of_the_same_run(self):
        self.local = [receipt("linux", "0.16.1", "local-vm")]
        self.refused("macOS 칸이 아님")
        self.refused("계획에 없는 칸")
        self.setUp()
        self.github[0]["place"]["run_id"] = "8"
        self.refused("이 GitHub 실행의 영수증이 아님")
        self.setUp()
        del self.github[0]["place"]
        self.refused("이 GitHub 실행의 영수증이 아님")
        self.setUp()
        self.evidence["status"] = "in_progress"
        self.refused("끝난 갱신 행렬 실행이 아님")

    def test_nothing_is_joined_before_the_comparison(self):
        self.refused("비교 결과", settings=changed(SETTINGS, "comparison", None))
        self.refused("시험판 칸", settings=changed(SETTINGS, "comparison.cells", ["0.13.1", "0.11.0"]))
        self.refused("not measured", settings=changed(SETTINGS, "state", "not-measured"))

    def test_the_stable_scope_needs_the_integrity_of_the_release(self):
        for one in self.github + self.local:
            one["scope"] = "stable-full"
        self.assertTrue(self.verdict()[0])
        self.refused("기대 integrity 필요", expected=None)

    def test_two_local_receipts_of_one_cell_are_an_error(self):
        with tempfile.TemporaryDirectory() as folder:
            for name in ("first", "second"):
                (Path(folder) / name).mkdir()
                (Path(folder) / name / "receipt-macos-0.11.0.json").write_text(json.dumps(self.local[0]), encoding="utf-8")
            with self.assertRaisesRegex(SystemExit, "more than one"):
                joined.load_local(Path(folder))

    def test_the_comparison_names_every_different_run(self):
        mine, theirs = self.local, [receipt("macos", "0.11.0", "github-hosted")]
        del theirs[0]["place"]  # run 52126482772 is older than the place part
        self.assertEqual(joined.compare(theirs, mine, SETTINGS), [])
        theirs[0]["runs"][2].update(status="not-applicable", reason="x")
        self.assertEqual(len(joined.compare(theirs, mine, SETTINGS)), 1)
        self.assertIn("후보의 binary_sha256", "\n".join(
            joined.compare([changed(theirs[0], "candidate.binary_sha256", "z")], mine, SETTINGS)))
        self.assertIn("GitHub 영수증 없음", "\n".join(joined.compare([], mine, SETTINGS)))

    def test_jobs_of_every_attempt_are_read_with_the_reason_of_a_cancellation(self):
        def call(*args):
            target = args[1]
            if target.endswith("/runs/7"):
                return json.dumps({"id": 7, "run_attempt": 2, "path": joined.WORKFLOW, "status": "completed",
                                   "head_sha": COMMIT, "html_url": "https://example.invalid/7"})
            if "/attempts/" in target:
                return json.dumps({"total_count": 1, "jobs": [{"id": 3, "name": joined.job_name(self.cell), "steps": [],
                                                              "conclusion": "cancelled", "runner_id": 0, "runner_name": ""}]})
            if target.endswith("/annotations"):
                return json.dumps([{"message": joined.NO_RUNNER}])
            self.assertEqual(args[:2], ("run", "download"))
            return ""

        with tempfile.TemporaryDirectory() as folder:
            evidence = joined.fetch("7", Path(folder) / "out", call=call)
        self.assertIsNone(joined.started_problem(self.cell, evidence))
        self.assertEqual([job["attempt"] for job in evidence["jobs"]], [1, 2])


class Contract(unittest.TestCase):
    def test_the_document_and_the_data_file_agree_with_the_tools(self):
        text = (ROOT / "docs/architecture/update-matrix.md").read_text(encoding="utf-8")
        for name in (*place.CONDITIONS, place.VM_USER, place.TOOLS, "local_vm.py", "joined.py compare", "joined.py verdict"):
            self.assertTrue(name in text, f"update-matrix.md does not name {name}")
        settings = place.load_settings()
        if settings["state"] == "not-measured":
            self.assertEqual((settings["vm"], settings["real_mac"], settings["comparison"]), (None, None, None))
        else:
            self.assertIsNone(place.settings_problem(settings))

    def test_the_digest_covers_the_scripts_and_ignores_line_endings(self):
        self.assertRegex(place.scripts_digest(), r"^[0-9a-f]{64}$")


if __name__ == "__main__":
    unittest.main()
