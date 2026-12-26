"""Pure helpers and workflow shape of the OV170-089 update matrix."""

from __future__ import annotations

import hashlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

import yaml

ROOT = Path(__file__).resolve().parents[3]
HERE = ROOT / "scripts/update-matrix"


def load(name: str):
    if str(HERE) not in sys.path:
        sys.path.insert(0, str(HERE))
    spec = importlib.util.spec_from_file_location(f"update_matrix_{name}", HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


matrix = load("matrix")
stale = load("stale_state")
structure = load("structure")
replay = load("agent_replay")
aggregate = load("aggregate")
identity = load("identity")
request = load("request")
nightly_issue = load("nightly_issue")
run_cell = load("run_cell")


class VersionPlan(unittest.TestCase):
    def test_fallback_lists_the_25_stable_versions_below_0_17_0(self):
        versions = matrix.load_fallback()
        self.assertEqual(len(versions), 25)
        self.assertEqual((versions[0], versions[-1]), ("0.8.0", "0.16.1"))
        data = json.loads((HERE / "stable-versions.json").read_text(encoding="utf-8"))
        self.assertEqual(data["untagged"], ["0.8.0"])

    def test_npm_list_is_filtered_to_older_stable_versions(self):
        published = ["0.7.0-test.1", "0.8.0", "0.9.0-test.3", *matrix.load_fallback()[1:], "0.17.0-test.14", "0.17.0"]

        def runner(*_args, **_kwargs):
            return subprocess.CompletedProcess([], 0, stdout=json.dumps(published), stderr="")

        versions, origin = matrix.load_versions("npm", runner)
        self.assertEqual((versions, origin), (matrix.load_fallback(), "npm"))

    def test_npm_list_losing_a_version_is_refused_and_npm_failure_falls_back(self):
        def short(*_args, **_kwargs):
            return subprocess.CompletedProcess([], 0, stdout=json.dumps(["0.9.0"]), stderr="")

        with self.assertRaises(SystemExit):
            matrix.load_versions("npm", short)

        def broken(*_args, **_kwargs):
            raise OSError("npm missing")

        versions, origin = matrix.load_versions("npm", broken)
        self.assertEqual(versions, matrix.load_fallback())
        self.assertTrue(origin.startswith("fallback"))

    def test_bundles_follow_the_design_table(self):
        groups = {v: matrix.bundle(v) for v in matrix.load_fallback()}
        self.assertEqual([v for v, g in groups.items() if g == "A"], ["0.8.0", "0.9.0", "0.9.1", "0.9.2", "0.9.3", "0.9.4"])
        self.assertEqual([v for v, g in groups.items() if g == "B"], ["0.9.5", "0.10.0", "0.10.1"])
        self.assertEqual(groups["0.10.2"], "C")
        self.assertEqual(groups["0.13.1"], "C")
        self.assertEqual(groups["0.14.0"], "D")
        self.assertEqual(matrix.bundle("0.17.0-test.13"), "T")
        # Maintainer decision 2026-12-15: B, two C parents (unproved and proved) and D; A is left
        # to the rescue guidance.
        self.assertEqual(matrix.REPRESENTATIVES, ("0.10.1", "0.11.0", "0.13.1", "0.16.1"))
        self.assertEqual([matrix.bundle(v) for v in matrix.REPRESENTATIVES], ["B", "C", "C", "D"])

    def test_design_blocks_are_limited_to_bundle_a_and_bundle_d_progress(self):
        self.assertIsNotNone(matrix.expected_old_update_block("0.9.4", "clean"))
        self.assertIsNotNone(matrix.expected_old_update_block("0.15.2", "tampered-progress"))
        self.assertIsNone(matrix.expected_old_update_block("0.15.2", "clean"))
        self.assertIsNone(matrix.expected_old_update_block("0.12.0", "tampered-progress"))
        self.assertFalse(matrix.supports_channel("0.9.4"))
        self.assertTrue(matrix.supports_channel("0.9.5"))

    def test_old_updater_refusing_its_own_crash_leftovers_needs_the_rescue(self):
        # OV170-089: 0.10.1 (Windows), 0.13.1 and 0.16.1 (macOS) old updaters stopped on their own
        # interrupted setup before downloading; only that case goes to the rescue.
        self.assertIsNotNone(matrix.old_updater_refused_own_leftovers("crash-leftovers", 2, True))
        self.assertIsNotNone(matrix.old_updater_refused_own_leftovers("crash-leftovers", 5, True))
        # The candidate was installed: its failure is the new release's and still fails.
        self.assertIsNone(matrix.old_updater_refused_own_leftovers("crash-leftovers", 5, False))
        # A refusal that exits 0 counts too while the old program is still installed
        # (0.13.1 Windows direct updater, run 51522050474).
        self.assertIsNotNone(matrix.old_updater_refused_own_leftovers("crash-leftovers", 0, True))
        self.assertIsNone(matrix.old_updater_refused_own_leftovers("crash-leftovers", 0, False))
        for state in matrix.STALE_STATES + (matrix.CLEAN,):
            if state != "crash-leftovers":
                self.assertIsNone(matrix.old_updater_refused_own_leftovers(state, 2, True))

    def test_program_only_update_after_a_crash_is_finished_by_the_next_command(self):
        # OV170-374: 0.10.1 saw no install record and replaced only the program (macOS).
        said = "Aigent Hive update complete: 0.17.0. No authenticated user projection was present; no user files"
        self.assertTrue(matrix.old_updater_saw_no_host("crash-leftovers", 0, said))
        self.assertFalse(matrix.old_updater_saw_no_host("crash-leftovers", 5, said))
        self.assertFalse(matrix.old_updater_saw_no_host("crash-leftovers", 0, "Refreshed: antigravity."))
        self.assertFalse(matrix.old_updater_saw_no_host(matrix.CLEAN, 0, said))

    def test_local_registry_cannot_prove_old_release_binaries(self):
        self.assertFalse(matrix.provable("old-update", "verdaccio"))
        self.assertFalse(matrix.provable("agent-replay", "verdaccio"))
        self.assertTrue(matrix.provable("rescue-npx", "verdaccio"))
        self.assertTrue(all(matrix.provable(path, "public-test") for path in matrix.PATHS))
        discovery = (ROOT / "crates/hive-cli/src/update_discovery.rs").read_text(encoding="utf-8")
        self.assertIn('REGISTRY_METADATA_URL: &str = "https://registry.npmjs.org/aigent-hive"', discovery)

    def test_tier_sizes(self):
        versions = matrix.load_fallback()

        def plan(scope, previous=None):
            jobs = matrix.jobs(scope, "public-test", versions, previous)
            return len(jobs), sum(job["runs"] for job in jobs), {job["os"] for job in jobs}

        # A full job: 7 clean runs, 7 stale states for each install kind, 4 Codex/Claude cells.
        full = 7 + 2 * 7 + 4
        self.assertEqual(plan("pr"), (4, 4 + 7 + 4, {"linux"}))
        # OV170-362: 0.16.1 adds two Korean direct installs per system, a numbered test adds one.
        korean = 3 * 2
        self.assertEqual(plan("nightly"), (12, 12 * full + korean, {"linux", "windows", "macos"}))
        jobs, runs, _ = plan("test-release", "0.17.0-test.13")
        self.assertEqual((jobs, runs), (15, 12 * full + korean + 3 * (5 + 2 + 1)))
        self.assertEqual(plan("stable-full"), (12, 12 * full + korean, {"linux", "windows", "macos"}))
        with self.assertRaises(SystemExit):
            matrix.jobs("test-release", "public-test", versions)

    def test_explicit_version_list_still_runs_any_old_stable(self):
        versions = matrix.load_fallback()
        jobs = matrix.jobs("stable-full", "public-test", ["0.9.4", "0.12.0"], explicit=True)
        self.assertEqual(sorted({job["version"] for job in jobs}), ["0.12.0", "0.9.4"])
        self.assertEqual(len(jobs), 6)
        self.assertEqual(matrix.jobs("stable-full", "public-test", ["0.9.4"]), [])
        self.assertTrue(matrix.runs_for("nightly", "windows", "0.12.0", "public-test"))
        self.assertIn("0.12.0", versions)

    def test_full_job_covers_every_path_install_and_stale_state(self):
        runs = matrix.full_runs("public-test", "0.15.2")
        clean = {(r.path, r.install) for r in runs if r.state == "clean"}
        self.assertEqual(clean, {(p, i) for p in ("old-update", "agent-replay", "rescue-npx") for i in matrix.INSTALLS}
                         | {("npm-first-run", "npm")})
        self.assertEqual({r.state for r in runs if r.state != "clean"}, set(matrix.STALE_STATES))
        stale_runs = [r for r in runs if r.state != "clean" and r.host == matrix.DEFAULT_HOST]
        # OV170-224: every stale state runs for the direct install as well as for npm.
        self.assertEqual({(r.install, r.state) for r in stale_runs},
                         {(i, state) for i in matrix.INSTALLS for state in matrix.STALE_STATES})
        self.assertEqual(len(stale_runs), len(matrix.INSTALLS) * len(matrix.STALE_STATES))
        self.assertTrue(all(r.path == "old-update" for r in stale_runs))
        self.assertTrue(all(r.path == "rescue-npx" for r in matrix.full_runs("verdaccio", "0.15.2") if r.state != "clean"))
        self.assertEqual(len({r.id for r in runs}), len(runs))

    def test_a_direct_install_with_korean_settings_is_updated_on_every_system(self):
        """OV170-362: the whole matrix ran in English, so no cell saw that the installer accepted
        only the English `hive --version` sentence."""
        def korean(version, registry="public-test"):
            return [r.id for r in matrix.full_runs(registry, version) if r.language != matrix.DEFAULT_LANGUAGE]

        self.assertEqual(korean("0.16.1"), ["old-update.direct.clean.ko", "rescue-npx.direct.clean.ko"])
        self.assertEqual(korean("0.17.0-test.33"), ["old-update.direct.clean.ko"])
        # 0.13.1 always answers in English; a local registry never serves the direct installer.
        self.assertEqual(korean("0.13.1") + korean("0.16.1", "verdaccio"), [])
        planned = matrix.jobs("test-release", "public-test", matrix.load_fallback(), "0.17.0-test.33")
        for system in matrix.RUNNERS:
            self.assertTrue({("0.16.1"), ("0.17.0-test.33")} <= {j["version"] for j in planned if j["os"] == system})
        self.assertEqual(run_cell.user_answers("0.16.1", language="ko")["interface_language"], "ko")
        self.assertEqual(run_cell.user_answers("0.16.1")["interface_language"], "en")

    def test_codex_and_claude_run_the_representative_host_cells(self):
        self.assertEqual(matrix.HOSTS, ("antigravity", "codex", "claude"))
        self.assertEqual(set(matrix.PENDING_STATES), {"host-lock", "host-removed"})
        for registry, path in (("public-test", "old-update"), ("verdaccio", "rescue-npx")):
            extra = [r for r in matrix.full_runs(registry, "0.13.1") if r.host != matrix.DEFAULT_HOST]
            self.assertEqual({(r.host, r.state) for r in extra},
                             {(h, s) for h in ("codex", "claude") for s in ("clean", "host-removed")})
            self.assertTrue(all(r.path == path and r.install == "npm" for r in extra))
        # host-lock stays Antigravity only: Hive detects a held folder only for its stage.
        self.assertNotIn("host-lock", matrix.HOST_PROBE_STATES)
        source = (ROOT / "crates/hive-cli/src/user_install/pending_host.rs").read_text(encoding="utf-8")
        self.assertIn("host != SelectedHost::Antigravity", source)
        # Run ids stay unchanged for Antigravity and name the other host.
        self.assertEqual(matrix.Run("old-update", "npm", "clean").id, "old-update.npm.clean")
        self.assertEqual(matrix.Run("old-update", "npm", "host-removed", "codex").id, "old-update.npm.host-removed.codex")
        pr = matrix.runs_for("pr", "linux", matrix.STALE_PROBE, "public-test")
        self.assertEqual({r.id for r in pr if r.host != matrix.DEFAULT_HOST},
                         {f"old-update.npm.{s}.{h}" for h in ("codex", "claude") for s in ("clean", "host-removed")})
        self.assertEqual([r for r in matrix.runs_for("pr", "linux", "0.13.1", "public-test")
                          if r.host != matrix.DEFAULT_HOST], [])
        # A previous numbered test runs its clean paths and an open host app (OV170-340).
        numbered = matrix.full_runs("public-test", "0.17.0-test.13")
        self.assertTrue(all(r.host == matrix.DEFAULT_HOST for r in numbered))
        self.assertEqual([r.id for r in numbered if r.state != "clean"],
                         ["old-update.npm.host-lock", "old-update.direct.host-lock"])
        printed = subprocess.run([sys.executable, str(HERE / "matrix.py"), "runs", "--scope", "nightly", "--registry",
                                  "public-test", "--os", "windows", "--version", "0.16.1"],
                                 capture_output=True, text=True, check=True)
        listed = json.loads(printed.stdout)
        self.assertEqual(len(listed), 27)
        self.assertIn({"path": "old-update", "install": "npm", "state": "host-removed", "host": "claude", "language": "en",
                       "id": "old-update.npm.host-removed.claude"}, listed)


class HostAxisCell(unittest.TestCase):
    """OV170-224: Codex/Claude stand-ins and the pending-refresh recovery check of one cell."""

    def cell(self):
        cell = object.__new__(run_cell.Cell)
        cell.windows = os.name == "nt"
        cell.args = SimpleNamespace(product_version="0.17.0", package_version="0.17.0-test.28", version="0.16.1")
        return cell

    def stand_in(self, fake: Path, host: str, log: Path, *arguments: str) -> str:
        program = fake / (f"{host}.cmd" if os.name == "nt" else host)
        result = subprocess.run([str(program), *arguments], capture_output=True, text=True, check=True,
                                env={**os.environ, "HIVE_TEST_HOST_LOG": str(log)})
        return result.stdout

    def marketplace(self, user: Path, host: str, version: str) -> Path:
        root = user / ".hive/marketplaces" / host
        manifest = root / "plugins/aigent-hive" / {"codex": ".codex-plugin", "claude": ".claude-plugin"}[host] / "plugin.json"
        manifest.parent.mkdir(parents=True, exist_ok=True)
        manifest.write_text(json.dumps({"name": "aigent-hive", "version": version}), encoding="utf-8")
        skill = root / "plugins/aigent-hive/skills/product-update/SKILL.md"
        skill.parent.mkdir(parents=True, exist_ok=True)
        skill.write_text("# product-update\n", encoding="utf-8")
        return root

    def test_plugin_stand_in_keeps_the_version_it_last_added(self):
        cell = self.cell()
        for host, add, listing in (("codex", ["plugin", "add", "aigent-hive@aigent-hive", "--json"],
                                    lambda out: json.loads(out)["installed"][0]["version"]),
                                   ("claude", ["plugin", "update", "aigent-hive@aigent-hive", "--scope", "user"],
                                    lambda out: json.loads(out)[0]["version"])):
            with self.subTest(host=host), tempfile.TemporaryDirectory() as directory:
                work = Path(directory)
                fake, user, log = work / "fake-bin", work / "home", work / "host.jsonl"
                cell.install_host_stub(fake, host)
                self.assertTrue((fake / "agy.py").is_file(), "the Antigravity stand-in stays")
                self.assertFalse((fake / f"{'claude' if host == 'codex' else 'codex'}.py").exists())
                root = self.marketplace(user, host, "0.16.1")
                self.assertEqual(self.stand_in(fake, host, log, "plugin", "marketplace", "list", "--json").strip(),
                                 '{"marketplaces": []}' if host == "codex" else "[]")
                self.stand_in(fake, host, log, "plugin", "marketplace", "add", str(root), "--json")
                self.stand_in(fake, host, log, *add)
                self.assertEqual(listing(self.stand_in(fake, host, log, "plugin", "list", "--json")), "0.16.1")
                # Claude's manifest carries the package version (OV170-238), Codex's the product.
                candidate = "0.17.0-test.28" if host == "claude" else "0.17.0"
                self.marketplace(user, host, candidate)
                self.assertEqual(listing(self.stand_in(fake, host, log, "plugin", "list", "--json")), "0.16.1")
                self.assertEqual(cell.plugin_host_problems(work, user, "0.17.0", host),
                                 [f"{host} plugin reports 0.16.1, expected {candidate}"])
                self.stand_in(fake, host, log, *add)
                self.assertEqual(cell.host_problems(work, user, "0.17.0", host), [])
                self.assertIsNone(stale.apply_host_removed(fake, host))
                self.assertTrue((fake / "agy.py").is_file())

    def test_antigravity_stage_manifests_carry_the_package_version(self):
        cell = self.cell()
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            stage = work / "stage"
            (stage / "skills/product-update").mkdir(parents=True)
            (stage / "skills/product-update/SKILL.md").write_text("# product-update\n", encoding="utf-8")
            (work / "host.jsonl.antigravity.state").write_text(
                json.dumps({"plugin": True, "stage": str(stage)}), encoding="utf-8")
            for version, problems in (("0.17.0-test.28", []),
                                      ("0.17.0", ["host plugin plugin.json is 0.17.0, expected 0.17.0-test.28"])):
                (stage / "plugin.json").write_text(json.dumps({"version": version}), encoding="utf-8")
                self.assertEqual(cell.host_problems(work, work / "home", "0.17.0"), problems)

    def test_a_direct_install_counts_as_updated_only_with_the_candidate_program(self):
        cell = self.cell()
        with tempfile.TemporaryDirectory() as directory:
            native = Path(directory) / "hive"
            native.write_bytes(b"old release")
            run = SimpleNamespace(install="direct")
            cell.candidate = {"binary_sha256": run_cell.sha(native)}
            self.assertTrue(cell.candidate_installed(run, {"native": native}))
            native.write_bytes(b"still the old release")
            self.assertFalse(cell.candidate_installed(run, {"native": native}))
            native.unlink()
            self.assertFalse(cell.candidate_installed(run, {"native": native}))

    def test_a_failed_run_prints_each_command_with_its_exit_number_and_output_end(self):
        work = Path(tempfile.gettempdir()) / "matrix-work"
        record = {"update_attempts": 2, "events": [
            {"command": [str(work / "bin" / "hive"), "update", "--confirm"], "exit_code": 3,
             "stdout_tail": "", "stderr_tail": f"conflict at {work}/home/.hive\n"},
            {"command": ["node", "npx-cli.js", "-y", "aigent-hive@test", "update"], "exit_code": 0,
             "stdout_tail": "done\n", "stderr_tail": ""}]}
        self.assertEqual(run_cell.failure_trace(record, work), [
            "  update_attempts: 2",
            "  hive update --confirm -> exit 3: 'conflict at <work>/home/.hive'",
            "  node npx-cli.js -y aigent-hive@test update -> exit 0: 'done'"])

    def recovery(self, *, marked: bool, recovers: bool, state: str = "host-removed"):
        cell = self.cell()
        calls, reinstalled = [], []
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            user = work / "home"
            self.marketplace(user, "codex", "0.17.0")
            pending = {"schema_version": 1, "hosts": {"codex": {"reason": "executable is unavailable"}}}
            if marked:
                (user / ".hive/install").mkdir(parents=True)
                (user / run_cell.PENDING_RECORD).write_text(json.dumps(pending), encoding="utf-8")

            def invoke(record, command, env, cwd, **_):
                calls.append([str(part) for part in command])
                if recovers:
                    (user / run_cell.PENDING_RECORD).unlink()
                    (work / "host.jsonl.codex.state").write_text(json.dumps(
                        {"marketplace": True, "plugin": True, "version": "0.17.0"}), encoding="utf-8")
                return 0, "", ""

            cell.invoke = invoke
            cell.install_host_stub = lambda fake, host: reinstalled.append(host)
            run = matrix.Run("old-update", "npm", state, "codex")
            record = {"events": []}
            problems = cell.recovery_problems(run, {"user": user, "host": "codex"}, work, record, {}, ["hive"],
                                              structure.pending_refresh_hosts(user))
        return problems, calls, reinstalled, record

    def test_a_removed_host_is_pending_then_refreshed_by_the_next_command(self):
        problems, calls, reinstalled, record = self.recovery(marked=True, recovers=True)
        self.assertEqual(problems, [])
        self.assertEqual(reinstalled, ["codex"])
        self.assertEqual(calls[0][:4], ["hive", "knowledge", "subjects", "list"])
        self.assertEqual((record["pending_after_update"], record["pending_after_recovery"]), (["codex"], []))
        first_run = (ROOT / "crates/hive-cli/src/upgrade/first_run.rs").read_text(encoding="utf-8")
        self.assertIn('classify(&args("knowledge retrieve --query x")), Kind::Run', first_run)
        self.assertIn("retry_pending_hosts(&root)", first_run)
        interaction = (ROOT / "tests/conformance/contracts/test_update_interaction.py").read_text(encoding="utf-8")
        self.assertIn('self.hive("knowledge", "subjects", "list"', interaction)

    def test_a_locked_host_is_retried_without_reinstalling(self):
        problems, _, reinstalled, _ = self.recovery(marked=True, recovers=True, state="host-lock")
        self.assertEqual((problems, reinstalled), ([], []))

    def test_the_job_log_and_the_summary_name_every_violation(self):
        violations = [f"violation {number}" for number in range(6)]
        record = {"id": "old-update.npm.host-lock", "status": "fail", "reason": None, "violations": violations}
        self.assertEqual(run_cell.outcome_lines(record),
                         ["old-update.npm.host-lock: fail", *(f"  violation: {v}" for v in violations)])
        planned = [{"os": "linux", "version": "0.16.1", "bundle": "D", "runs": 1}]
        text = "\n".join(aggregate.judge(planned, [receipt("0.16.1", [record], verdict="fail")])["failures"])
        self.assertIn("; ".join(violations), text)

    def test_missing_record_or_failed_retry_fails_the_cell(self):
        problems, calls, _, _ = self.recovery(marked=False, recovers=False)
        self.assertEqual(calls, [])
        self.assertEqual(problems, [("no pending host refresh record for codex after the update "
                                     "(.hive/install/pending-host-refresh.json)")])
        problems, _, _, _ = self.recovery(marked=True, recovers=False)
        self.assertEqual(problems, ["pending host refresh for codex remains after the host is usable again",
                                    "after recovery: codex stand-in has no Hive marketplace and plugin after the update"])


class StaleStateHelpers(unittest.TestCase):
    def test_target_id_tamper_keeps_shape_and_changes_value(self):
        value = "sha256:" + "0123456789abcdef" * 4
        changed = stale.tamper_target_id(value)
        self.assertNotEqual(changed, value)
        self.assertTrue(changed.startswith("sha256:"))
        self.assertEqual(len(changed), len(value))
        document = {"phase": "collecting", "binding": {"target_id": value, "scope": "user"}}
        tampered = stale.tamper_progress(document)
        self.assertEqual(tampered["binding"]["scope"], "user")
        self.assertNotEqual(tampered["binding"]["target_id"], value)
        self.assertEqual(document["binding"]["target_id"], value)
        self.assertIsNone(stale.tamper_progress({"step": "language"}))

    def test_completed_progress_matches_the_macos_report(self):
        completed = stale.complete_progress({"phase": "collecting", "answers": {"language": "ko"}})
        self.assertEqual(completed, {"phase": "complete", "answers": {}})
        self.assertIsNone(stale.complete_progress({"step": "language"}))

    def test_crlf_is_single_and_binary_is_left_alone(self):
        self.assertEqual(stale.to_crlf(b"a\nb\r\nc"), b"a\r\nb\r\nc")
        self.assertTrue(stale.is_text("한국어\n".encode()))
        self.assertFalse(stale.is_text(b"\x00\x01"))
        with tempfile.TemporaryDirectory() as directory:
            project = Path(directory)
            (project / "AGENTS.md").write_bytes(b"one\ntwo\n")
            (project / "image.bin").write_bytes(b"\x00\n")
            self.assertIsNone(stale.apply_crlf(project))
            self.assertEqual((project / "AGENTS.md").read_bytes(), b"one\r\ntwo\r\n")
            self.assertEqual((project / "image.bin").read_bytes(), b"\x00\n")

    def test_progress_rewrite_reports_absence_exactly(self):
        with tempfile.TemporaryDirectory() as directory:
            user = Path(directory)
            self.assertEqual(stale.rewrite_progress(user, stale.complete_progress),
                             "this version left no setup progress record")
            path = user / stale.PROGRESS_PATHS[0]
            path.parent.mkdir(parents=True)
            path.write_text(yaml.safe_dump({"phase": "collecting", "binding": {"target_id": "sha256:aa"}}), encoding="utf-8")
            self.assertIsNone(stale.rewrite_progress(user, stale.tamper_progress))
            self.assertNotEqual(yaml.safe_load(path.read_text(encoding="utf-8"))["binding"]["target_id"], "sha256:aa")

    def test_kill_points_spread_over_the_measured_write(self):
        self.assertEqual(stale.kill_delays(10), [2.0, 5.0, 8.0])
        self.assertEqual(stale.kill_delays(0), [0.06, 0.15, 0.24])

    def test_host_removed_deletes_only_the_host_launchers(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = Path(directory)
            for name in ("agy", "agy.cmd", "agy.py", "other"):
                (fake / name).write_text("", encoding="utf-8")
            self.assertIsNone(stale.apply_host_removed(fake))
            self.assertEqual(sorted(p.name for p in fake.iterdir()), ["other"])
            self.assertEqual(stale.apply_host_removed(fake), "host stand-in was not installed")
            for name in ("agy", "codex", "codex.cmd", "codex.py", "claude"):
                (fake / name).write_text("", encoding="utf-8")
            self.assertIsNone(stale.apply_host_removed(fake, "codex"))
            self.assertEqual(sorted(p.name for p in fake.iterdir()), ["agy", "claude", "other"])

    def test_dev_ledger_done_seeds_the_real_pc_state(self):
        """OV170-099: development-build ledger (no package), no project.toml/lock, done marker."""
        with tempfile.TemporaryDirectory() as directory:
            user, project = Path(directory) / "home", Path(directory) / "project"
            config = project / ".hive/config"
            config.mkdir(parents=True)
            self.assertEqual(stale.apply_dev_ledger_done(user, project, "0.17.0"),
                             "project has no old base ledger file (already in the 0.17.0 structure)")
            base = {"schema_version": 1, "product_version": "0.16.1", "package_version": "0.16.1",
                    "files": [{"path": "AGENTS.md", "content": "한국어\n"}]}
            base["ledger_digest"] = "sha256:" + hashlib.sha256(stale.canonical_json(base)).hexdigest()
            (config / "project-base.json").write_bytes(stale.canonical_json(base) + b"\n")
            (project / ".hive/project.toml").write_text("schema_version = 1\n", encoding="utf-8")
            self.assertIsNone(stale.apply_dev_ledger_done(user, project, "0.17.0"))
            ledger = json.loads((config / "project-base.json").read_bytes())
            # The inventory stays the older release's; a current ledger is refused as a seed.
            self.assertEqual(ledger["files"], base["files"])
            self.assertIn("older release", stale.apply_dev_ledger_done(user, project, "0.17.0"))
            self.assertEqual(ledger["product_version"], "0.17.0")
            self.assertNotIn("package_version", ledger)
            unsigned = {key: value for key, value in ledger.items() if key != "ledger_digest"}
            self.assertEqual(ledger["ledger_digest"],
                             "sha256:" + hashlib.sha256(stale.canonical_json(unsigned)).hexdigest())
            self.assertFalse((project / ".hive/project.toml").exists())
            done = json.loads((user / ".hive/migrations/0.17.0.done").read_text(encoding="utf-8"))
            self.assertEqual(done["projects_migrated"], 0)


class StructureHelpers(unittest.TestCase):
    def test_old_paths_come_from_the_product_table(self):
        paths = structure.stored_paths()
        self.assertIn(".hive/config/project-base.json", paths)
        self.assertIn(".hive/config/role-seeds.yml", paths)
        self.assertEqual(len(structure.stored_entries()), len(paths))
        self.assertEqual(structure.user_answer_paths(), [".hive/config/role-seeds.yml", ".hive/config/knowledge-scope.yml"])

    def test_old_and_new_project_layouts(self):
        with tempfile.TemporaryDirectory() as directory:
            user, project = Path(directory) / "home", Path(directory) / "project"
            (project / ".hive/config").mkdir(parents=True)
            (project / ".hive/config/project-base.json").write_text("{}", encoding="utf-8")
            (user / ".hive/config").mkdir(parents=True)
            (user / structure.REGISTRY).write_text(yaml.safe_dump({"schema_version": 1, "projects": [
                {"id": "p", "root": str(project), "enabled": True, "language": "en", "visibility": "private"}]}),
                encoding="utf-8")
            found = structure.violations(user, "0.17.0")
            self.assertIn("missing first-run migration marker: .hive/migrations/0.17.0.done", found["user-root"])
            self.assertIn("old settings file remains: .hive/config/project-base.json", found[str(project)])
            self.assertIn("missing 0.17.0 file: .hive/project.toml", found[str(project)])
            (project / ".hive/config/project-base.json").unlink()
            (project / structure.SETTINGS).write_text(
                "[sections.roles]\ncontent = '''\nroles: []\n'''\n", encoding="utf-8")
            (project / structure.LOCK).write_text(
                "[[stored]]\npath = \".hive/config/project-base.json\"\ncontent = \"{}\"\n", encoding="utf-8")
            (user / ".hive/migrations").mkdir(parents=True)
            (user / structure.migration_marker("0.17.0")).write_text("", encoding="utf-8")
            self.assertEqual(structure.violations(user, "0.17.0"), {})
            before = {".hive/config/role-seeds.yml": b"roles: []\r\n"}
            self.assertEqual(structure.moved_settings_differences(before, project, normalize_newlines=True), [])
            self.assertEqual(structure.moved_settings_differences(before, project, normalize_newlines=False),
                             [".hive/config/role-seeds.yml"])

    def test_registered_project_needs_a_catalog_entry_and_card_when_the_wiki_is_on(self):
        with tempfile.TemporaryDirectory() as directory:
            user, project = Path(directory) / "home", Path(directory) / "project"
            project.mkdir()
            (user / ".hive/config").mkdir(parents=True)
            (user / structure.REGISTRY).write_text(yaml.safe_dump({"schema_version": 1, "projects": [
                {"id": "p", "root": str(project), "enabled": True}]}), encoding="utf-8")
            self.assertEqual(structure.catalog_violations(user), [], "no global Wiki, nothing to check")
            (user / structure.USER_SETUP).write_text("wiki: {enabled: true}\n", encoding="utf-8")
            self.assertEqual(structure.catalog_violations(user), ["registered project has no catalog entry: p"])
            identifier = "collection-" + "1" * 64
            (user / structure.COLLECTIONS).write_text(yaml.safe_dump({"collections": [
                {"collection_id": identifier, "source_project_id": "p"}]}), encoding="utf-8")
            self.assertEqual(structure.catalog_violations(user), ["catalog project has no card: p"])
            (user / structure.CARDS).mkdir(parents=True)
            (user / structure.CARDS / f"{identifier}.json").write_text("{}", encoding="utf-8")
            self.assertEqual(structure.catalog_violations(user), [])


    def test_a_start_from_the_same_product_needs_no_first_run_marker(self):
        with tempfile.TemporaryDirectory() as directory:
            user = Path(directory)
            self.assertEqual(structure.violations(user, "0.17.0", "0.17.0-test.19"), {})
            self.assertIn("missing first-run migration marker: .hive/migrations/0.17.0.done",
                          structure.violations(user, "0.17.0", "0.16.1")["user-root"])

    def test_a_host_with_a_pending_refresh_keeps_its_older_guidance_until_refreshed(self):
        with tempfile.TemporaryDirectory() as directory:
            user = Path(directory)
            (user / ".gemini").mkdir()
            (user / ".gemini/GEMINI.md").write_text(
                "<!-- AIGENT-HIVE:USER:START -->\n`hive knowledge remember --user-root u --output json`\n"
                "<!-- AIGENT-HIVE:USER:END -->\n", encoding="utf-8")
            self.assertEqual(len(structure.remember_scope_violations(user)), 1)
            (user / ".hive/install").mkdir(parents=True)
            (user / structure.PENDING_HOST_REFRESH).write_text(
                json.dumps({"schema_version": 1, "hosts": {"antigravity": {"reason": "agy is missing"}}}),
                encoding="utf-8")
            self.assertEqual(structure.remember_scope_violations(user), [])

class AgentReplay(unittest.TestCase):
    def test_every_historical_skill_names_one_global_update_command(self):
        for version in matrix.load_fallback():
            path = replay.skill_path(version)
            self.assertIsNotNone(path, version)
            self.assertEqual(replay.global_update_commands(path.read_text(encoding="utf-8")), ["hive update"], version)

    def test_followup_prefers_next_action_and_finds_rescue_lines(self):
        self.assertEqual(replay.find_followup('{"code":"x","next_action":"hive setup --progress clear"}'),
                         "hive setup --progress clear")
        self.assertEqual(replay.find_followup("Run `npx -y aigent-hive@latest update --confirm`."),
                         "npx -y aigent-hive@latest update --confirm")
        self.assertIsNone(replay.find_followup("nothing to do"))

    def test_channelize_targets_the_candidate_tag(self):
        self.assertEqual(replay.channelize("npx -y aigent-hive@latest update --confirm", "test", ["--channel", "test"]),
                         ["npx", "-y", "aigent-hive@test", "update", "--confirm", "--channel", "test"])
        self.assertEqual(replay.channelize("hive update", "latest", []), ["hive", "update"])

    def test_a_test_candidate_gets_the_test_channel_in_every_registry(self):
        from types import SimpleNamespace
        cell_module = load("run_cell")
        for registry, package, expected in (("public-test", "0.17.0-test.18", True),
                                            ("verdaccio", "0.17.0-test.18", True),
                                            ("verdaccio", "0.17.0", False)):
            cell = SimpleNamespace(args=SimpleNamespace(registry=registry, package_version=package, version="0.16.1"),
                                   node="node", npx_js="npx.js", tag="latest")
            cell.test_candidate = lambda cell=cell: cell_module.Cell.test_candidate(cell)
            with self.subTest(registry=registry, package=package):
                self.assertEqual(cell_module.Cell.channel_args(cell) == ["--channel", "test"], expected)
                self.assertEqual("--channel" in cell_module.Cell.rescue_command(cell), expected)
        # The exact 0.16.1 refusal the agent replay retries once with --confirm.
        self.assertEqual(cell_module.APPROVAL_REFUSAL,
                         "Software update approval is required. Run in a terminal or pass --confirm")

    def test_follow_up_options_are_added_once(self):
        self.assertEqual(
            replay.channelize("npx -y aigent-hive@latest update --confirm", "test", ["--channel", "test", "--confirm"]),
            ["npx", "-y", "aigent-hive@test", "update", "--confirm", "--channel", "test"])
        self.assertEqual(replay.channelize("hive update --channel test", "test", ["--channel", "test"]),
                         ["hive", "update", "--channel", "test"])

    def test_replay_follows_readme_once_and_never_repeats(self):
        calls = []

        def run(argv):
            calls.append(argv)
            return (0, "") if argv[0] == "npx" else (2, "refused: interactive terminal required")

        receipt = replay.replay("1. run only `hive update` in the terminal", run, tag="latest", channel_args=[],
                                readme=lambda: "# Hive\n\n`npx -y aigent-hive@latest update --confirm`\n")
        self.assertEqual(receipt["exit_code"], 0)
        self.assertEqual([s["source"] for s in receipt["steps"]], ["skill", "npm-readme"])
        calls.clear()
        receipt = replay.replay("`hive update`", run, tag="test", channel_args=[], readme=lambda: "`npx -y aigent-hive@latest update --confirm`",
                                followup_channel_args=["--channel", "test"])
        self.assertEqual(calls, [["hive", "update"], ["npx", "-y", "aigent-hive@test", "update", "--confirm", "--channel", "test"]])

        def loop(argv):
            return 2, '{"next_action":"hive update"}'

        receipt = replay.replay("`hive update`", loop, tag="latest", channel_args=[], readme=lambda: "")
        self.assertIn("repeat", receipt["steps"][-1]["error"])

        receipt = replay.replay("`hive update`", lambda argv: (2, "no"), tag="latest", channel_args=[], readme=lambda: "")
        self.assertEqual(receipt["steps"][-1]["source"], "none")


INTEGRITY = "sha512-" + "A" * 86 + "=="
OTHER = "sha512-" + "B" * 86 + "=="
BINARY = "a" * 64


def receipt(version, runs, *, integrity=INTEGRITY, package="0.17.0-test.15", verdict="pass", problems=()):
    return {"os": "linux", "version": version, "verdict": verdict, "problems": list(problems), "runs": runs,
            "candidate": {"package_version": package, "umbrella_integrity": integrity, "binary_sha256": BINARY}}


def passing(run_id, integrity=INTEGRITY, binary=BINARY):
    return {"id": run_id, "status": "pass", "installed_integrity": integrity, "installed_binary_sha256": binary}


class Verdict(unittest.TestCase):
    planned = [{"os": "linux", "version": "0.16.1", "bundle": "D", "runs": 2},
               {"os": "linux", "version": "0.15.2", "bundle": "D", "runs": 1}]

    def test_unprovable_missing_and_failed_runs_fail_the_verdict(self):
        receipts = [receipt("0.16.1", [passing("a"), {"id": "b", "status": "not-applicable", "reason": "x"}])]
        passed, text = aggregate.summarize(self.planned, receipts)
        self.assertFalse(passed)
        self.assertIn("영수증 없음", text)
        receipts.append(receipt("0.15.2", [{"id": "c", "status": "unprovable", "reason": "registry"}], verdict="fail"))
        self.assertFalse(aggregate.summarize(self.planned, receipts)[0])
        receipts[-1] = receipt("0.15.2", [passing("c")])
        passed, text = aggregate.summarize(self.planned, receipts, INTEGRITY, True)
        self.assertTrue(passed, text)
        self.assertIn(INTEGRITY, text)

    def test_newest_attempt_receipt_wins_and_earlier_jobs_are_kept(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            def put(name, data):
                (root / name).mkdir()
                (root / name / f"receipt-linux-{data['version']}.json").write_text(json.dumps(data), encoding="utf-8")
            put("update-matrix-receipt-linux-0.15.2-attempt-1", receipt("0.15.2", [passing("c")]))
            put("update-matrix-receipt-linux-0.16.1-attempt-1", receipt("0.16.1", [passing("a")], verdict="fail"))
            put("update-matrix-receipt-linux-0.16.1-attempt-2", receipt("0.16.1", [passing("a"), passing("b")]))
            loaded = aggregate.load(root)
        self.assertEqual([(r["version"], r["run_attempt"]) for r in loaded], [("0.15.2", 1), ("0.16.1", 2)])
        passed, text = aggregate.summarize(self.planned, loaded, INTEGRITY)
        self.assertTrue(passed, text)
        self.assertIn("| linux | 0.16.1 | D | pass 2 | pass | 2 |", text)

    def test_moved_tag_or_other_bytes_cannot_pass(self):
        mixed = [receipt("0.16.1", [passing("a"), passing("b")]),
                 receipt("0.15.2", [passing("c", OTHER)], integrity=OTHER, package="0.17.0-test.16")]
        passed, text = aggregate.summarize(self.planned, mixed)
        self.assertFalse(passed)
        self.assertIn("작업마다 다른 후보 바이트", text)
        same = [receipt("0.16.1", [passing("a"), passing("b")]), receipt("0.15.2", [passing("c")])]
        self.assertTrue(aggregate.summarize(self.planned, same)[0])
        self.assertFalse(aggregate.summarize(self.planned, same, OTHER)[0])
        self.assertFalse(aggregate.summarize(self.planned, same, None, True)[0])
        installed_other = [receipt("0.16.1", [passing("a"), passing("b", OTHER)]), receipt("0.15.2", [passing("c")])]
        self.assertFalse(aggregate.summarize(self.planned, installed_other, INTEGRITY)[0])
        other_binary = [receipt("0.16.1", [passing("a"), passing("b", binary="b" * 64)]), receipt("0.15.2", [passing("c")])]
        self.assertFalse(aggregate.summarize(self.planned, other_binary, INTEGRITY)[0])
        tag_moved = [receipt("0.16.1", [passing("a"), passing("b")],
                             problems=["npm test tag moved from 0.17.0-test.15 to 0.17.0-test.16 during the job"]),
                     receipt("0.15.2", [passing("c")])]
        passed, text = aggregate.summarize(self.planned, tag_moved, INTEGRITY)
        self.assertFalse(passed)
        self.assertIn("tag moved", text)
        no_candidate = [dict(receipt("0.16.1", [passing("a"), passing("b")]), candidate=None), receipt("0.15.2", [passing("c")])]
        self.assertFalse(aggregate.summarize(self.planned, no_candidate, INTEGRITY)[0])

    def test_expected_integrity_comes_from_one_agreeing_release_source(self):
        with tempfile.TemporaryDirectory() as directory:
            tarball = Path(directory) / "aigent-hive-0.17.0.tgz"
            tarball.write_bytes(b"release bytes")
            computed = aggregate.tarball_integrity(tarball)
            self.assertEqual(computed, identity.sri(b"release bytes"))
            saved = Path(directory) / "release.json"
            saved.write_text(json.dumps({"candidate": {"umbrella_integrity": computed}}), encoding="utf-8")
            self.assertEqual(aggregate.expected_integrity(computed, tarball, saved), computed)
            self.assertIsNone(aggregate.expected_integrity())
            with self.assertRaises(SystemExit):
                aggregate.expected_integrity(INTEGRITY, tarball)
            with self.assertRaises(SystemExit):
                aggregate.expected_integrity("sha256-abc")


class CandidateIdentity(unittest.TestCase):
    def test_binary_digest_and_lockfile_integrity(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            archive = root / "platform.tgz"
            with tarfile.open(archive, "w:gz") as tar:
                data = b"native binary"
                info = tarfile.TarInfo("package/bin/hive")
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
            self.assertEqual(identity.binary_sha256(archive.read_bytes(), "hive"), hashlib.sha256(b"native binary").hexdigest())
            self.assertEqual(identity.lockfile_integrity(root), (None, None))
            (root / ".package-lock.json").write_text(json.dumps({"packages": {"node_modules/aigent-hive": {
                "version": "0.17.0-test.15", "integrity": INTEGRITY}}}), encoding="utf-8")
            self.assertEqual(identity.lockfile_integrity(root), ("0.17.0-test.15", INTEGRITY))

    def test_installed_files_are_compared_with_the_candidate_tarball(self):
        files = {"package.json": b'{"version": "0.17.0-test.15"}', "bin/hive.cjs": b"entry"}
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w:gz") as tar:
            for name, data in files.items():
                info = tarfile.TarInfo("package/" + name)
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
        expected = identity.tarball_tree_sha256(buffer.getvalue())
        with tempfile.TemporaryDirectory() as directory:
            package = Path(directory) / "aigent-hive"
            self.assertIsNone(identity.installed_tree_sha256(package))
            for name, data in files.items():
                (package / name).parent.mkdir(parents=True, exist_ok=True)
                (package / name).write_bytes(data)
            (package / "node_modules/@aigent-hive/linux-x64").mkdir(parents=True)
            (package / "node_modules/@aigent-hive/linux-x64/hive").write_bytes(b"native")
            self.assertEqual(identity.installed_tree_sha256(package), expected)
            (package / "bin/hive.cjs").write_bytes(b"other")
            self.assertNotEqual(identity.installed_tree_sha256(package), expected)
        tree = receipt("0.16.1", [{**passing("a"), "installed_tree_sha256": "other"}])
        tree["candidate"]["umbrella_tree_sha256"] = expected
        errors, _ = aggregate.integrity_gate([tree], None, require_expected=False)
        self.assertTrue(any("npm 패키지 파일" in error for error in errors))


class Workflow(unittest.TestCase):
    def test_dispatch_inputs_jobs_and_strict_cells(self):
        workflow = yaml.safe_load((ROOT / ".github/workflows/update-matrix.yml").read_text(encoding="utf-8"))
        trigger = workflow.get("on") or workflow.get(True)
        inputs = trigger["workflow_dispatch"]["inputs"]
        self.assertEqual(inputs["scope"]["options"], list(matrix.SCOPES))
        self.assertEqual(sorted(inputs["registry"]["options"]), sorted(matrix.REGISTRIES))
        self.assertEqual(set(workflow["jobs"]), {"plan", "candidate", "cell", "verdict", "report"})
        cell = workflow["jobs"]["cell"]
        self.assertFalse(cell["strategy"]["fail-fast"])
        self.assertNotIn("continue-on-error", cell)
        run_step = next(s for s in cell["steps"] if s.get("name") == "Run every planned update path")
        self.assertIn("scripts/update-matrix/run_cell.py", run_step["run"])
        self.assertNotIn("${{", run_step["run"])
        verdict = next(s for s in workflow["jobs"]["verdict"]["steps"] if s.get("id") == "judge")["run"]
        self.assertIn("scripts/update-matrix/aggregate.py", verdict)
        self.assertIn("--require-expected", verdict)
        self.assertIn("--release-tarball", verdict)
        self.assertIn("--expected-integrity", verdict)
        self.assertTrue({"expected_integrity", "release_run_id"} <= set(inputs))
        plan_check = workflow["jobs"]["plan"]["steps"][3]
        self.assertEqual(plan_check["id"], "request")
        self.assertIn("scripts/update-matrix/request.py", plan_check["run"])
        self.assertEqual(trigger["push"]["branches"], ["test/update-matrix-run/**"])
        text = (ROOT / ".github/workflows/update-matrix.yml").read_text(encoding="utf-8")
        self.assertNotRegex(text, r"\$\{\{[^}]*secrets\.")
        later = {name: job for name, job in workflow["jobs"].items() if name != "plan"}
        self.assertNotIn("self-hosted", text)
        self.assertNotIn("inputs.", yaml.safe_dump(later))
        self.assertIn("--trigger", verdict)
        self.assertIn("--request-commit", verdict)

    def test_nightly_schedule_skips_quietly_and_reports_failures(self):
        workflow = yaml.safe_load((ROOT / ".github/workflows/update-matrix.yml").read_text(encoding="utf-8"))
        trigger = workflow.get("on") or workflow.get(True)
        self.assertEqual(len(trigger["schedule"]), 1)
        self.assertEqual(len(trigger["schedule"][0]["cron"].split()), 5)
        jobs = workflow["jobs"]
        self.assertEqual(jobs["plan"]["outputs"]["skip"], "${{ steps.request.outputs.skip }}")
        for name in ("cell", "verdict"):
            self.assertIn("needs.plan.outputs.skip != 'true'", jobs[name]["if"])
        planning = next(s for s in jobs["plan"]["steps"] if s.get("id") == "plan")
        self.assertEqual(planning["if"], "steps.request.outputs.skip != 'true'")
        marker = next(s for s in jobs["verdict"]["steps"] if "update-matrix-nightly-" in str(s.get("with", {}).get("name")))
        self.assertEqual(marker["with"]["name"], "update-matrix-nightly-${{ needs.plan.outputs.package_version }}")
        self.assertIn("needs.plan.outputs.scope == 'nightly'", marker["if"])
        self.assertTrue(marker["with"]["overwrite"])
        self.assertEqual(request.marker_name("0.17.0-test.23"), "update-matrix-nightly-0.17.0-test.23")
        report = jobs["report"]
        self.assertIn("github.event_name == 'schedule'", report["if"])
        self.assertIn("needs.plan.outputs.skip != 'true'", report["if"])
        self.assertIn("scripts/update-matrix/nightly_issue.py", report["steps"][-1]["run"])
        writers = [name for name, job in jobs.items() if (job.get("permissions") or {}).get("issues") == "write"]
        self.assertEqual(writers, ["report"])
        self.assertEqual(workflow["permissions"], {"contents": "read"})

    def test_cell_driver_refuses_to_run_outside_a_hosted_runner(self):
        result = subprocess.run([sys.executable, str(HERE / "run_cell.py"), "--scope", "pr", "--registry", "public-test",
                                 "--os", "linux", "--version", "0.16.1", "--package-version", "0.17.0-test.14",
                                 "--product-version", "0.17.0"], capture_output=True, text=True, check=False,
                                env={"PATH": "", "SYSTEMROOT": __import__("os").environ.get("SYSTEMROOT", "")})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("GitHub-hosted runner", result.stderr)


TAG = "0.17.0-test.14"


class Request(unittest.TestCase):
    ok = {"scope": "pr", "package_version": TAG}

    def write(self, root: Path, data) -> Path:
        path = root / "request.json"
        path.write_text(data if isinstance(data, str) else json.dumps(data), encoding="utf-8")
        return path

    def push(self, root: Path, data, ref="refs/heads/test/update-matrix-run/a"):
        env = {"GITHUB_REF": ref, "GITHUB_SHA": "abc123"}
        return request.resolve("push", self.write(root, data), env, lambda: TAG)

    def test_push_file_resolves_like_dispatch_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            pushed = self.push(Path(tmp), {**self.ok, "versions": "0.15.2,0.16.1"})
        env = {"INPUT_SCOPE": "pr", "INPUT_REGISTRY": "public-test", "INPUT_PACKAGE_VERSION": TAG,
               "INPUT_VERSIONS": "0.15.2,0.16.1", "GITHUB_SHA": "abc123"}
        dispatched = request.resolve("workflow_dispatch", Path("unused"), env, lambda: TAG)
        same = [k for k in request.KEYS + ("product_version",)]
        self.assertEqual({k: pushed[k] for k in same}, {k: dispatched[k] for k in same})
        self.assertEqual(pushed["registry"], "public-test")
        self.assertEqual((pushed["trigger"], pushed["request_commit"]), ("push", "abc123"))
        self.assertEqual(len(pushed["request_sha256"]), 64)
        self.assertEqual(dispatched["trigger"], "workflow_dispatch")

    def test_unknown_keys_bad_values_and_wrong_branch_are_refused(self):
        bad = [{**self.ok, "secret": "x"}, {**self.ok, "scope": "all"}, {**self.ok, "registry": "npm"},
               {**self.ok, "package_version": "0.17"}, {**self.ok, "versions": "0.16.1;rm"},
               {**self.ok, "runs": 3}, {"package_version": TAG}, [self.ok], "{not json",
               {**self.ok, "package_version": "0.17.0-test.15"}, {**self.ok, "candidate_run_id": "5"},
               {"scope": "stable-full", "package_version": TAG},
               {**self.ok, "expected_integrity": "sha512-short"}]
        with tempfile.TemporaryDirectory() as tmp:
            for data in bad:
                with self.subTest(data=data), self.assertRaises(request.RequestError):
                    self.push(Path(tmp), data)
            with self.assertRaises(request.RequestError):
                self.push(Path(tmp), self.ok, ref="refs/heads/develop")
            with self.assertRaises(request.RequestError):
                request.resolve("push", Path(tmp) / "missing.json",
                                {"GITHUB_REF": "refs/heads/test/update-matrix-run/a"}, lambda: TAG)

    def test_stable_gate_still_needs_release_bytes_whatever_the_trigger(self):
        full = {"scope": "stable-full", "package_version": TAG, "expected_integrity": INTEGRITY}
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(self.push(Path(tmp), full)["expected_integrity"], INTEGRITY)
        passed, text = aggregate.summarize(Verdict.planned, [receipt("0.16.1", [passing("a"), passing("b")]),
                                                             receipt("0.15.2", [passing("c")])],
                                           None, True, {"trigger": "push", "request_commit": "abc123"})
        self.assertFalse(passed)
        self.assertIn("시작: push, 요청 커밋 abc123", text)


def required_identity() -> str:
    spec = importlib.util.spec_from_file_location("branch_policy_identity", ROOT / "scripts/branch-policy.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.REQUIRED_IDENTITY


IDENTITY = required_identity()


class Fake:
    """Stands in for subprocess.run and records each command."""

    def __init__(self, *replies):
        self.replies = list(replies)
        self.calls = []

    def __call__(self, command, **kwargs):
        self.calls.append((command, kwargs.get("input")))
        code, out = self.replies.pop(0) if self.replies else (0, "{}")
        return subprocess.CompletedProcess(command, code, stdout=out, stderr="boom" if code else "")


class Nightly(unittest.TestCase):
    env = {"GITHUB_SHA": "abc123", "GITHUB_REPOSITORY": "owner/repo"}

    def test_schedule_runs_the_nightly_tier_on_the_test_tag(self):
        resolved = request.resolve("schedule", Path("unused"), self.env, lambda: TAG, lambda version, repo: None)
        self.assertEqual((resolved["scope"], resolved["registry"], resolved["package_version"]), ("nightly", "public-test", TAG))
        self.assertEqual((resolved["trigger"], resolved["skip"], resolved["product_version"]), ("schedule", "false", "0.17.0"))

    def test_schedule_skips_a_judged_version_or_a_tag_that_is_not_a_numbered_test(self):
        judged = request.resolve("schedule", Path("unused"), self.env, lambda: TAG, lambda version, repo: "4242")
        self.assertEqual(judged["skip"], "true")
        self.assertIn("run 4242", judged["skip_reason"])
        for tag in ("0.17.0", "", "0.17.0-test.23\nextra=1"):
            with self.subTest(tag=tag):
                skipped = request.resolve("schedule", Path("unused"), self.env, lambda: tag, lambda version, repo: None)
                self.assertEqual((skipped["skip"], skipped["scope"]), ("true", ""))
                self.assertNotIn("\n", skipped["skip_reason"])
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "request.json"
            path.write_text(json.dumps({"scope": "pr", "package_version": TAG}), encoding="utf-8")
            pushed = request.resolve("push", path, {"GITHUB_REF": "refs/heads/test/update-matrix-run/a"}, lambda: TAG)
        self.assertEqual(pushed["skip"], "false")

    def test_verified_run_reads_only_an_unexpired_marker_and_a_failed_lookup_runs(self):
        name = request.marker_name(TAG)
        listing = {"artifacts": [{"name": name + "x", "expired": False, "workflow_run": {"id": 1}},
                                 {"name": name, "expired": True, "workflow_run": {"id": 2}},
                                 {"name": name, "expired": False, "workflow_run": {"id": 3}}]}
        fake = Fake((0, json.dumps(listing)))
        self.assertEqual(request.verified_run(TAG, "owner/repo", fake), "3")
        self.assertIn(f"name={name}", fake.calls[0][0])
        self.assertIsNone(request.verified_run(TAG, "owner/repo", Fake((1, ""))))
        self.assertIsNone(request.verified_run(TAG, "owner/repo", Fake((0, "not json"))))
        self.assertIsNone(request.verified_run(TAG, "", Fake()))

    def test_start_nightly_pushes_only_the_request_file_on_the_base(self):
        with tempfile.TemporaryDirectory() as tmp:
            origin, work = Path(tmp) / "origin.git", Path(tmp) / "work"
            run = lambda *args, cwd=work: subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()
            subprocess.run(["git", "init", "-q", "--bare", str(origin)], check=True)
            subprocess.run(["git", "init", "-q", "-b", "develop", str(work)], check=True)
            name, email = IDENTITY.rstrip(">").split(" <")
            run("config", "user.name", name)
            run("config", "user.email", email)
            (work / "kept.txt").write_text("kept\n", encoding="utf-8")
            run("add", "kept.txt")
            run("commit", "-q", "-m", "base")
            run("remote", "add", "origin", str(origin))
            run("push", "-q", "origin", "develop")
            before = run("status", "--porcelain")
            old_root = request.ROOT
            request.ROOT = work
            try:
                with self.assertRaises(request.RequestError):
                    request.start_nightly("origin", "develop", False, lambda: "0.17.0")
                branch = request.start_nightly("origin", "develop", False, lambda: TAG,
                                               now=request.datetime(2026, 12, 18, 3, 4, 5))
            finally:
                request.ROOT = old_root
            self.assertEqual(branch, f"test/update-matrix-run/nightly-{TAG}-20261218-030405")
            pushed = run("rev-parse", branch, cwd=origin)
            self.assertEqual(run("diff", "--name-only", f"{pushed}^", pushed, cwd=origin), ".github/update-matrix-request.json")
            body = json.loads(run("show", f"{pushed}:.github/update-matrix-request.json", cwd=origin))
            self.assertEqual(body, {"scope": "nightly", "package_version": TAG})
            self.assertEqual(run("log", "-1", "--format=%an <%ae>", pushed, cwd=origin), IDENTITY)
            self.assertEqual(run("status", "--porcelain"), before)
            self.assertEqual(run("rev-parse", "HEAD"), run("rev-parse", "develop", cwd=origin))
            with tempfile.TemporaryDirectory() as check:
                (Path(check) / "request.json").write_bytes(run("show", f"{pushed}:.github/update-matrix-request.json", cwd=origin).encode() + b"\n")
                resolved = request.resolve("push", Path(check) / "request.json",
                                           {"GITHUB_REF": "refs/heads/" + branch, "GITHUB_SHA": pushed}, lambda: TAG)
            self.assertEqual(resolved["scope"], "nightly")


class NightlyIssue(unittest.TestCase):
    record = {"passed": False, "package_version": TAG, "counts": {"fail": 1, "pass": 160},
              "failures": ["- windows 0.11.0 `old-update`: fail — C:\\Users\\someone\\AppData\\hive.exe exit 1",
                           "- linux 0.16.1 `rescue-npx`: fail — /home/someone/.hive/x token=ghp_" + "a" * 36 + " ```",
                           *[f"- macos 0.13.1 `run-{n}`: fail — {'x' * 400}" for n in range(60)]]}

    def test_body_hides_paths_and_secrets_and_is_bounded(self):
        text = nightly_issue.body(self.record, "https://github.com/o/r/actions/runs/9", "9", "", "https://doc")
        self.assertNotIn("someone", text)
        self.assertNotIn("ghp_", text)
        self.assertIn("<path>", text)
        self.assertIn("<redacted>", text)
        self.assertEqual(text.count("```"), 2)
        self.assertIn("나머지 12줄", text)
        self.assertTrue(all(len(line) <= nightly_issue.MAX_CHARS for line in text.splitlines()))
        self.assertIn("gh run rerun 9 --failed", text)
        self.assertIn("https://github.com/o/r/actions/runs/9", nightly_issue.sanitize("see https://github.com/o/r/actions/runs/9"))
        self.assertEqual(nightly_issue.sanitize("~/.hive/migrations/0.17.0.done"), "~/.hive/migrations/0.17.0.done")
        planless = nightly_issue.body(None, "u", "9", TAG, "d")
        self.assertIn("계획 단계 실패", planless)
        self.assertIn(TAG, planless)

    def test_one_open_issue_is_updated_or_created(self):
        open_issue = Fake((0, "{}"), (0, json.dumps([{"number": 7, "pull_request": {}}, {"number": 5}, {"number": 3}])),
                          (0, "{}"), (0, "{}"))
        self.assertEqual(nightly_issue.publish("o/r", "body", "url", open_issue), "updated #3")
        self.assertEqual(open_issue.calls[2][0][2:5], ["repos/o/r/issues/3", "-X", "PATCH"])
        self.assertEqual(json.loads(open_issue.calls[2][1]), {"body": "body"})
        self.assertIn("url", json.loads(open_issue.calls[3][1])["body"])
        none_open = Fake((22, ""), (0, "[]"), (0, json.dumps({"number": 11})))
        self.assertEqual(nightly_issue.publish("o/r", "body", "url", none_open), "created #11")
        self.assertEqual(json.loads(none_open.calls[2][1])["labels"], ["update-matrix"])
        with self.assertRaises(SystemExit):
            nightly_issue.publish("o/r", "body", "url", Fake((0, "{}"), (1, "")))

    def test_failures_json_feeds_the_issue(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            plan = root / "plan.json"
            plan.write_text(json.dumps({"include": Verdict.planned}), encoding="utf-8")
            (root / "receipts").mkdir()
            out = root / "result.json"
            code = aggregate.main(["--plan", str(plan), "--receipts", str(root / "receipts"), "--failures-json", str(out)])
            record = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual(code, 1)
        self.assertFalse(record["passed"])
        self.assertTrue(any("영수증 없음" in line for line in record["failures"]))


if __name__ == "__main__":
    unittest.main()
