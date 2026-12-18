"""Small isolated checks; no use of the shared source tests/work or build tree."""
from datetime import timedelta
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from scripts import test_artifacts as a


class ArtifactTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="hive-artifact-check-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        (self.root / "hive-source.json").write_text('{}', encoding="utf-8")
        (self.root / "tests/work/old").mkdir(parents=True)
        (self.root / "tests/work/old/data").write_text("synthetic", encoding="utf-8")
        (self.root / "tests/results").mkdir()
        (self.root / "tests/results/evidence.md").write_text("# Synthetic evidence\n", encoding="utf-8")
        self.git("init", "-q")
        self.git("add", "hive-source.json", "tests/results/evidence.md")
        self.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "fixture")
        self.manager = a.Manager(self.root)
        self.snapshot = [{"pid": os.getpid(), "parent": 0, "name": "python", "start": "own-start", "command": "test_artifacts_checks", "image": ""}]
        self.process_patch = patch.object(a, "processes", side_effect=lambda: self.snapshot)
        self.process_patch.start()
        self.addCleanup(self.process_patch.stop)

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, capture_output=True, check=True)

    def review(self, **changes):
        item = {"path": "tests/work/old", "state": "completed", "owner": "fixture", "reason": "verified finished", "report": "tests/results/evidence.md"}
        item.update(changes)
        self.manager.review([item])

    def scan(self):
        return self.manager.scan(selected=["tests/work/old"])[0]

    def test_unknown_is_not_a_delete_candidate(self):
        self.assertEqual("review", self.scan()["status"])
        self.assertEqual("unowned-artifact", self.scan()["reason"])

    def test_directory_allocation_size_does_not_invalidate_unchanged_files(self):
        original_stat = Path.stat
        allocation = {"bytes": 4096}

        def directory_size(path, *args, **kwargs):
            info = original_stat(path, *args, **kwargs)
            if stat.S_ISDIR(info.st_mode):
                return SimpleNamespace(st_mode=info.st_mode, st_size=allocation["bytes"],
                                       st_mtime_ns=info.st_mtime_ns, st_ino=info.st_ino,
                                       st_file_attributes=getattr(info, "st_file_attributes", 0))
            return info

        with patch.object(Path, "stat", directory_size):
            self.review()
            first = self.manager.inventory("tests/work/old")
            allocation["bytes"] = 0
            self.assertEqual(first, self.manager.inventory("tests/work/old"))
            self.assertEqual("eligible", self.scan()["status"])

    def test_same_size_file_edit_still_blocks_cleanup(self):
        self.review()
        target = self.root / "tests/work/old/data"
        before = target.stat()
        target.write_text("different", encoding="utf-8")
        self.assertEqual(before.st_size, target.stat().st_size)
        os.utime(target, ns=(before.st_atime_ns, before.st_mtime_ns + 1_000_000_000))
        rows = self.manager.cleanup(apply=True, selected=["tests/work/old"])
        self.assertEqual("review", rows[0]["status"])
        self.assertEqual("different", target.read_text(encoding="utf-8"))

    def test_previous_inventory_format_requires_explicit_review(self):
        self.review()
        record = self.manager.records()[0]
        record["inventory"].pop("inventory_schema_version")
        self.manager.save(record)
        self.assertEqual("inventory format changed; explicit review required", self.scan()["reason"])
        self.assertTrue((self.root / "tests/work/old/data").exists())

    def cache_fixture(self):
        paths = ["target/debug/" + name for name in ("deps", "build", "incremental")]
        frozen = {}
        for name in ("hive-qualified.exe", "hive-qualified.pdb", "hive-qualified.d", "hive-0132-acceptance.exe"):
            path = self.root / "target/debug" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            payload = ("frozen " + name).encode()
            path.write_bytes(payload)
            frozen[path] = (payload, path.stat().st_mtime_ns)
        for relative in paths:
            path = self.root / relative
            path.mkdir()
            (path / "generated").write_bytes(b"rebuildable")
            self.review(path=relative)
        return paths, frozen

    def test_reviewed_cache_subtrees_preserve_frozen_originals_in_place(self):
        paths, frozen = self.cache_fixture()
        head = self.git("rev-parse", "HEAD").stdout
        evidence = (self.root / "tests/results/evidence.md").read_bytes()
        rows = self.manager.cleanup(apply=True, selected=paths)
        self.assertEqual(["removed"] * 3, [r["status"] for r in rows])
        self.assertTrue((self.root / "target/debug").is_dir())
        for path, (payload, modified) in frozen.items():
            self.assertEqual(payload, path.read_bytes())
            self.assertEqual(modified, path.stat().st_mtime_ns)
        self.assertEqual(head, self.git("rev-parse", "HEAD").stdout)
        self.assertEqual(evidence, (self.root / "tests/results/evidence.md").read_bytes())
        self.assertFalse((self.root / "tests/results/cleanup").exists())

    def test_live_shared_build_blocks_cache_subtree_cleanup(self):
        paths, frozen = self.cache_fixture()
        self.snapshot.append({"pid": 999, "parent": 0, "name": "cargo.exe", "start": "live",
                              "command": "cargo test", "image": "cargo"})
        rows = self.manager.cleanup(apply=True, selected=paths)
        self.assertEqual(["active"] * 3, [r["status"] for r in rows])
        self.assertTrue(all((self.root / p / "generated").exists() for p in paths))
        self.assertTrue(all(p.exists() for p in frozen))

    def test_daily_preview_and_apply_preserve_unreviewed_files(self):
        self.review()
        self.assertEqual("attention-required", self.manager.daily()["status"])
        self.assertTrue((self.root / "tests/work/old/data").exists())
        evidence_before = {p.relative_to(self.root).as_posix(): p.read_bytes()
                           for p in (self.root / "tests/results").rglob("*") if p.is_file()}
        head_before = self.git("rev-parse", "HEAD").stdout
        result = self.manager.daily(apply=True)
        self.assertEqual("ok", result["status"])
        self.assertEqual("removed", result["cleanup"][0]["status"])
        reports = list((self.root / ".agents/work/test-artifacts/cleanup").glob("*.md"))
        self.assertEqual(1, len(reports))
        self.assertEqual(evidence_before, {p.relative_to(self.root).as_posix(): p.read_bytes()
                                          for p in (self.root / "tests/results").rglob("*") if p.is_file()})
        self.assertEqual(head_before, self.git("rev-parse", "HEAD").stdout)
        self.assertEqual("ok", self.manager.daily(apply=True)["status"])
        self.assertEqual(reports, list((self.root / ".agents/work/test-artifacts/cleanup").glob("*.md")))
        (self.root / "tests/work/unknown").mkdir()
        sentinel = self.root / "tests/work/unknown/keep"
        sentinel.write_text("keep", encoding="utf-8")
        self.assertEqual("attention-required", self.manager.daily(apply=True)["status"])
        self.assertEqual("keep", sentinel.read_text(encoding="utf-8"))

    def test_daily_storage_budget_applies_even_to_retained_artifacts(self):
        self.review(state="retained", task="specific rerun", review_at=(a.now() + timedelta(hours=2)).isoformat())
        result = self.manager.daily(apply=True, max_bytes=1)
        self.assertEqual("attention-required", result["status"])
        self.assertTrue(result["storage"]["over_budget"])
        self.assertTrue((self.root / "tests/work/old/data").exists())
        with self.assertRaises(a.ArtifactError):
            self.manager.daily(max_bytes=0)

    def test_storage_totals_ignore_overlap_and_report_unknown_measurements(self):
        rows = [{"path": "tests/work", "bytes": None},
                {"path": "tests/work/a", "bytes": 10},
                {"path": "tests/work/a/nested", "bytes": 6},
                {"path": "target/debug", "bytes": 20},
                {"path": "target/debug/deps", "bytes": 15},
                {"path": "tests/work/b", "bytes": None}]
        result = a.storage_summary(rows, 30)
        self.assertEqual(30, result["bytes"])
        self.assertFalse(result["over_budget"])
        self.assertEqual(["tests/work/b"], result["unmeasured_paths"])

    def test_cancelled_zero_exit_never_authorizes_cleanup(self):
        run = a.Run("cancelled fixture", ["synthetic"], root=self.root, paths=["tests/work/old"])
        run.finish(0, status="cancelled")
        self.assertEqual("review", self.manager.records()[0]["state"])

    def test_test_children_disable_incremental_builds_unless_explicit(self):
        command = [sys.executable, "-c", "import os; print('OK incremental=' + os.environ['CARGO_INCREMENTAL'])"]
        for override, expected in ((None, "0"), ("1", "1")):
            env = dict(os.environ)
            env.pop("CARGO_INCREMENTAL", None)
            if override:
                env["CARGO_INCREMENTAL"] = override
            run = a.Run("bounded build cache", command, root=self.root)
            self.assertEqual(0, run.execute(command, env=env))
            self.assertIn("OK incremental=" + expected, run.output)
            self.assertEqual(expected, run.data["cargo_incremental"])
            run.finish(0)

    def test_completed_committed_evidence_is_eligible_preview_does_not_delete(self):
        self.review()
        rows = self.manager.cleanup()
        self.assertEqual("eligible", rows[0]["status"])
        self.assertTrue((self.root / "tests/work/old/data").exists())

    def test_uncommitted_or_changed_evidence_prevents_deletion(self):
        self.review()
        (self.root / "tests/results/evidence.md").write_text("changed", encoding="utf-8")
        self.assertEqual("review", self.scan()["status"])
        with self.assertRaises(a.ArtifactError):
            self.review()

    def test_missing_evidence_prevents_deletion(self):
        with self.assertRaises(a.ArtifactError):
            self.review(report="tests/results/missing.md")

    def test_plain_markdown_with_json_array_is_valid_reviewed_evidence(self):
        report = self.root / "tests/results/evidence.md"
        report.write_bytes(b"# Evidence\n\n```json\n[]\n```\n")
        self.git("add", "tests/results/evidence.md")
        self.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "review")
        self.review()
        self.assertEqual("eligible", self.scan()["status"])

    def test_live_process_preserved(self):
        self.review()
        self.snapshot.append({"pid": 999, "parent": 0, "name": "hive.exe", "start": "abc", "command": "hive --target " + str(self.root / "tests/work/old"), "image": "hive"})
        self.assertEqual("active", self.scan()["status"])

    def test_unavailable_relevant_process_identity_preserved(self):
        self.review()
        self.snapshot.append({"pid": 999, "parent": 0, "name": "hive.exe", "start": "abc", "command": "", "image": ""})
        self.assertEqual("process-identity-unavailable", self.scan()["reason"])

    def test_process_snapshot_failure_aborts(self):
        self.review()
        with patch.object(a, "processes", side_effect=OSError("unavailable")):
            with self.assertRaises(OSError):
                self.manager.cleanup(apply=True)

    def test_reuse_requires_concrete_task_and_within_72_hours(self):
        with self.assertRaises(a.ArtifactError):
            self.review(state="retained", review_at=(a.now() + timedelta(hours=73)).isoformat(), task="rerun")
        with self.assertRaises(a.ArtifactError):
            self.review(state="retained", review_at=(a.now() + timedelta(hours=2)).isoformat())
        self.review(state="retained", review_at=(a.now() + timedelta(hours=2)).isoformat(), task="rerun")
        self.assertEqual("retained", self.scan()["status"])

    def test_expired_review_is_not_deletion_permission(self):
        self.review(state="review", review_at=(a.now() + timedelta(hours=2)).isoformat())
        record = self.manager.records()[0]
        record["review_at"] = (a.now() - timedelta(seconds=1)).isoformat()
        self.manager.save(record)
        self.assertEqual("expired-review-required", self.scan()["reason"])

    def test_parent_reservation_preserves_children(self):
        self.review()
        self.review(path="tests/work", state="retained", task="concurrent acceptance", review_at=(a.now() + timedelta(hours=2)).isoformat())
        self.assertEqual("retained", self.scan()["status"])

    def test_explicit_release_removes_parent_hold_not_child_evidence_gate(self):
        self.review(path="tests/work", state="retained", task="acceptance", review_at=(a.now() + timedelta(hours=2)).isoformat())
        self.review(path="tests/work", state="released")
        self.assertEqual("review", self.scan()["status"])
        self.review()
        self.assertEqual("eligible", self.scan()["status"])

    def test_exact_hold_exception_keeps_siblings_and_requires_completion(self):
        (self.root / "tests/work/other").mkdir()
        self.review(path="tests/work", state="retained", task="acceptance", review_at=(a.now() + timedelta(hours=2)).isoformat(), excluded_paths=["tests/work/old"])
        self.assertEqual("review", self.scan()["status"])
        self.review()
        self.assertEqual("eligible", self.scan()["status"])
        self.assertEqual("retained", self.manager.scan(selected=["tests/work/other"])[0]["status"])
        with self.assertRaises(a.ArtifactError):
            self.review(path="tests/work", state="retained", task="acceptance", review_at=(a.now() + timedelta(hours=2)).isoformat(), excluded_paths=["target/debug"])

    def test_paths_outside_owned_roots_and_root_deletion_refused(self):
        for path in ("tests/work", "tests/work/../fixtures", "target", "target/unknown", "target/release-copy", "C:/tmp", "/tmp", "tests/work//old"):
            with self.subTest(path=path), self.assertRaises(a.ArtifactError):
                self.manager.target(path)

    def test_named_build_profiles_require_review_and_preserve_siblings(self):
        for relative in a.BUILD_ROOTS:
            path = self.root / relative
            path.mkdir(parents=True)
            (path / "compiled.bin").write_bytes(b"synthetic build")
            self.assertEqual("review", self.manager.scan(selected=[relative])[0]["status"])
            self.review(path=relative)
            self.snapshot.append({"pid": 999, "parent": 0, "name": "cargo.exe", "start": "build", "command": "cargo test", "image": ""})
            self.assertEqual("active", self.manager.scan(selected=[relative])[0]["status"])
            self.snapshot.pop()
            self.assertEqual("removed", self.manager.cleanup(apply=True, selected=[relative])[0]["status"])
        self.assertTrue((self.root / "tests/work/old/data").is_file())

    def test_completed_build_subdirectory_still_needs_shared_review(self):
        path = self.root / "target/release/deps"
        path.mkdir(parents=True)
        run = a.Run("shared build", ["synthetic"], root=self.root, paths=["target/release/deps"])
        run.finish(0)
        self.assertEqual("review", self.manager.records()[0]["state"])

    def test_symlink_escape_refused(self):
        alias = self.root / "tests/work/old/alias"
        try:
            alias.symlink_to(self.root / "hive-source.json")
        except OSError as error:
            if os.name == "nt" and error.winerror == 1314:
                self.skipTest("Windows symlink privilege unavailable; junction checked separately")
            raise
        with self.assertRaises(a.ArtifactError):
            self.review()

    @unittest.skipUnless(os.name == "nt", "Windows junction contract")
    def test_junction_descendant_refused(self):
        alias = self.root / "tests/work/old/alias"
        result = subprocess.run(["pwsh", "-NoProfile", "-Command", "New-Item -ItemType Junction -Path $env:FIXTURE_ALIAS -Target $env:FIXTURE_ROOT | Out-Null"], env={**os.environ, "FIXTURE_ALIAS": str(alias), "FIXTURE_ROOT": str(self.root)}, capture_output=True)
        self.assertEqual(0, result.returncode, result.stderr)
        try:
            with self.assertRaises(a.ArtifactError):
                self.review()
        finally:
            alias.unlink() if alias.is_symlink() else os.rmdir(alias)

    def test_tracked_content_refused(self):
        self.review()
        self.git("add", "tests/work/old/data")
        self.assertEqual("tracked content refused", self.scan()["reason"])

    def test_concurrent_lock_refused(self):
        with self.manager.lock():
            with self.assertRaises(a.ArtifactError):
                with self.manager.lock():
                    self.fail("acquired twice")

    def test_fresh_state_change_prevents_delete(self):
        self.review()
        original = self.manager.scan
        calls = 0
        def changing(**kwargs):
            nonlocal calls
            calls += 1
            rows = original(**kwargs)
            if calls == 2:
                rows[0]["fingerprint"] = "different"
            return rows
        with patch.object(self.manager, "scan", side_effect=changing), patch.object(self.manager, "remove") as remove:
            rows = self.manager.cleanup(apply=True)
            remove.assert_not_called()
        self.assertEqual("cleanup-failed", rows[0]["status"])

    def test_partial_delete_failure_is_not_success(self):
        self.review()
        def partial(_):
            (self.root / "tests/work/old/data").unlink()
            raise PermissionError("locked remainder")
        with patch.object(self.manager, "remove", side_effect=partial):
            self.assertEqual("cleanup-failed", self.manager.cleanup(apply=True)[0]["status"])

    def test_new_live_process_retains_exact_reason_without_delete_failure(self):
        self.review()
        original = self.manager.scan
        calls = 0

        def changing(**kwargs):
            nonlocal calls
            calls += 1
            rows = original(**kwargs)
            if calls == 2:
                rows[0].update(status="active", reason="process-identity-unavailable")
            return rows

        with patch.object(self.manager, "scan", side_effect=changing), patch.object(self.manager, "remove") as remove:
            row = self.manager.cleanup(apply=True)[0]
            remove.assert_not_called()
        self.assertEqual("active", row["status"])
        self.assertEqual("process-identity-unavailable", row["reason"])
        self.assertTrue((self.root / "tests/work/old/data").exists())

    def test_actual_bounded_cleanup_and_external_sentinel(self):
        self.review()
        sentinel = self.root / "keep"
        sentinel.write_text("unchanged", encoding="utf-8")
        self.assertEqual("removed", self.manager.cleanup(apply=True)[0]["status"])
        self.assertFalse((self.root / "tests/work/old").exists())
        self.assertEqual("unchanged", sentinel.read_text(encoding="utf-8"))

    def test_shared_active_owner_prevents_completed_owner_cleanup(self):
        run = a.Run("fixture", ["synthetic"], root=self.root, paths=["tests/work/old"])
        self.review()
        self.assertEqual("active", self.scan()["status"])
        run.finish(1)
        self.assertEqual("review", self.scan()["status"])

    def test_pid_reuse_or_lost_process_never_becomes_completed(self):
        a.Run("fixture", ["synthetic"], root=self.root, paths=["tests/work/old"])
        self.snapshot[0]["start"] = "reused"
        self.assertEqual("stale-or-reused-process-identity", self.scan()["reason"])

    def test_report_failure_leaves_active_reservation(self):
        run = a.Run("fixture", ["synthetic"], root=self.root, paths=["tests/work/old"])
        with patch.object(run, "write", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                run.finish(0)
        self.assertEqual("active", self.manager.records()[0]["state"])

    def test_report_success_failure_cancelled_and_command_exit_code(self):
        for code, status in ((0, "passed"), (1, "failed"), (130, "cancelled")):
            run = a.Run("fixture", ["synthetic"], root=self.root)
            actual = run.execute([sys.executable, "-c", f"print('Ran 3 tests'); print('OK (skipped=1)'); raise SystemExit({code})"])
            self.assertEqual(code, actual)
            report = run.finish(code, status=status)
            text = (self.root / report).read_text(encoding="utf-8")
            self.assertIn(f'"status": "{status}"', text)
            self.assertIn("skipped=1", text)
            self.assertNotIn(str(self.root), text)

    def finished(self, code, command=("synthetic",), lanes=None, status=None):
        run = a.Run("fixture", list(command), root=self.root)
        if lanes is not None:
            run.data["lanes"] = lanes
        report = run.finish(code, status=status)
        return run, report

    def test_pass_after_failure_on_the_same_source_is_recorded_as_flaky(self):
        _, failed = self.finished(1)
        run, report = self.finished(0)
        self.assertEqual("passed", run.data["status"])
        self.assertEqual(0, run.data["exit_code"])
        flaky = run.data["flaky"]
        self.assertEqual("failed-then-passed-on-rerun", flaky["kind"])
        self.assertEqual([failed], [item["report"] for item in flaky["earlier_failures"]])
        text = (self.root / report).read_text(encoding="utf-8")
        self.assertIn('"flaky"', text)
        self.assertIn("## 불안정 시험", text)

    def test_no_flaky_record_without_a_matching_earlier_failure(self):
        self.finished(130, status="cancelled")  # cancelled is not a failure
        self.finished(1, command=("other",))  # another command
        run, report = self.finished(0)
        self.assertNotIn("flaky", run.data)
        self.assertNotIn("## 불안정 시험", (self.root / report).read_text(encoding="utf-8"))
        self.finished(1)
        (self.root / "hive-source.json").write_text('{"changed": true}', encoding="utf-8")
        run, _ = self.finished(0)
        self.assertNotIn("flaky", run.data, "a different source is a fix, not a flaky pass")
        failed_again, _ = self.finished(1)
        self.assertNotIn("flaky", failed_again.data, "a failure is never marked flaky")

    def test_lane_that_failed_in_another_command_and_passed_now_is_flaky(self):
        self.finished(1, command=("lanes", "--all"),
                      lanes=[{"name": "security", "status": "passed"}, {"name": "documentation", "status": "failed"}])
        run, _ = self.finished(0, command=("lanes", "--lane", "documentation"),
                               lanes=[{"name": "documentation", "status": "passed"}])
        self.assertEqual(["documentation"], run.data["flaky"]["lanes"])
        other, _ = self.finished(0, command=("lanes", "--lane", "security"),
                                 lanes=[{"name": "security", "status": "passed"}])
        self.assertNotIn("flaky", other.data)

    def test_flaky_check_errors_are_recorded_without_changing_the_result(self):
        run = a.Run("fixture", ["synthetic"], root=self.root)
        with patch.object(a.Run, "earlier_reports", side_effect=OSError("unreadable history")):
            run.finish(0)
        self.assertEqual("passed", run.data["status"])
        self.assertIn("unreadable history", run.data["flaky_check_error"])
        self.assertNotIn("flaky", run.data)

    def test_result_index_marks_flaky_passes_and_ci_attempt_is_recorded(self):
        with patch.dict(os.environ, {"GITHUB_ACTIONS": "true", "GITHUB_RUN_ATTEMPT": "2"}):
            failed = a.Run("fixture", ["synthetic"], root=self.root, keep_evidence=True)
            failed.finish(1)
            passed = a.Run("fixture", ["synthetic"], root=self.root, keep_evidence=True)
            passed.finish(0)
        self.assertEqual(2, passed.data["ci_run_attempt"])
        self.assertTrue(passed.data["flaky"])
        a.result_index(self.root)
        index = (self.root / "tests/results/INDEX.md").read_text(encoding="utf-8")
        self.assertIn("[passed (flaky)]", index)
        self.assertIn("[failed]", index)
        with patch.dict(os.environ, {"GITHUB_ACTIONS": "true", "GITHUB_RUN_ATTEMPT": "1"}):
            self.assertNotIn("ci_run_attempt", a.Run("fixture", ["first"], root=self.root).data)

    def test_inventory_refusal_preserves_result_without_cleanup_authority(self):
        run = a.Run("fixture", ["synthetic"], root=self.root, paths=["tests/work/old"], keep_evidence=True)
        for reason in ("linked descendant refused", "special file refused"):
            with self.subTest(reason=reason), patch.object(run.manager, "inventory", side_effect=a.ArtifactError(reason)):
                report = run.finish(0)
            self.assertIn('"status": "passed"', (self.root / report).read_text(encoding="utf-8"))
            record = self.manager.records()[0]
            self.assertEqual("review", record["state"])
            self.assertIn(reason, record["reason"])
            self.assertNotIn("inventory", record)
        self.git("add", "tests/results")
        self.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "evidence")
        self.assertEqual("review", self.manager.cleanup(apply=True, selected=["tests/work/old"])[0]["status"])
        self.assertEqual("synthetic", (self.root / "tests/work/old/data").read_text(encoding="utf-8"))

    def test_inventory_io_failure_is_not_silenced(self):
        run = a.Run("fixture", ["synthetic"], root=self.root, paths=["tests/work/old"], keep_evidence=True)
        with patch.object(run.manager, "inventory", side_effect=OSError("disk unavailable")):
            with self.assertRaisesRegex(OSError, "disk unavailable"):
                run.finish(0)
        self.assertEqual("active", self.manager.records()[0]["state"])

    def test_windows_process_snapshot_uses_utf8_with_replacement(self):
        result = subprocess.CompletedProcess(
            args=["pwsh"],
            returncode=0,
            stdout='[{"ProcessId":7,"ParentProcessId":1,"Name":"hive","CreationDate":"now","CommandLine":"한글","ExecutablePath":""}]',
            stderr="",
        )
        self.process_patch.stop()
        self.addCleanup(self.process_patch.start)
        with patch.object(a.os, "name", "nt"), patch.object(a.subprocess, "run", return_value=result) as invoke:
            self.assertEqual(a.processes()[0]["command"], "한글")
        self.assertEqual(invoke.call_args.kwargs["encoding"], "utf-8")
        self.assertEqual(invoke.call_args.kwargs["errors"], "replace")

    def test_attachment_shape_preserved_and_private_values_redacted(self):
        run = a.Run("fixture", ["synthetic"], root=self.root)
        source = self.root / "tests/work/old/receipt.json"
        source.write_text(json.dumps({"status": "passed", "calls": 3, "token": "never-export", "path": str(self.root / "tests/work/old")}), encoding="utf-8")
        target = run.archive_json(source)
        result = json.loads(target.read_text(encoding="utf-8"))
        self.assertEqual("passed", result["status"])
        self.assertEqual(3, result["calls"])
        self.assertNotIn("never-export", target.read_text(encoding="utf-8"))
        self.assertNotIn(str(self.root), target.read_text(encoding="utf-8"))

    def test_cli_check_flags_unknown_artifacts(self):
        self.assertEqual(1, a.cli(["check", "--root", str(self.root)]))

    def test_new_bytes_after_completion_need_new_review(self):
        self.review()
        (self.root / "tests/work/old/new").write_text("new owner", encoding="utf-8")
        self.assertEqual("artifact changed since completion review", self.scan()["reason"])

    def test_missing_or_changed_attachment_blocks_cleanup(self):
        run = a.Run("fixture", ["synthetic"], root=self.root, keep_evidence=True)
        receipt = self.root / "tests/work/old/receipt.json"
        receipt.write_text('{"status":"passed"}', encoding="utf-8")
        attachment = run.archive_json(receipt)
        report = run.finish(0)
        self.git("add", "tests/results")
        self.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "evidence")
        self.review(report=report)
        attachment.write_text('{"status":"failed"}', encoding="utf-8")
        self.assertEqual("review", self.scan()["status"])

    def test_operator_resolves_terminal_run_but_not_live_owner(self):
        run = a.Run("fixture", ["synthetic"], root=self.root, paths=["tests/work/old"])
        run.finish(1)
        self.review()
        self.assertEqual("eligible", self.scan()["status"])

    def test_shared_build_is_not_automatically_released(self):
        (self.root / "target/debug").mkdir(parents=True)
        run = a.Run("fixture", ["synthetic"], root=self.root, paths=["target/debug"])
        run.finish(0)
        self.assertEqual("review", self.manager.scan(selected=["target/debug"])[0]["status"])

    def test_legacy_archive_does_not_invent_success_and_keeps_original(self):
        source = self.root / "tests/work/old/result.json"
        source.write_text('{"elapsed":1.5}', encoding="utf-8")
        report = a.archive_legacy(self.root, "tests/work/old/result.json", purpose="synthetic", limit="Original measurement only")
        text = (self.root / report).read_text(encoding="utf-8")
        self.assertIn("not specified in original", text)
        self.assertTrue(source.is_file())
        self.assertIn(a.sha(source), text)

    def test_escaped_paths_and_embedded_credentials_redacted(self):
        raw = repr(str(self.root / "tests/work/old")) + ' {"token": "not-for-export"} Bearer another-secret'
        result = a.clean_text(raw, self.root)
        self.assertNotIn("not-for-export", result)
        self.assertNotIn("another-secret", result)
        self.assertNotIn(str(self.root).replace("\\", "\\\\"), result)
        self.assertEqual(["--authorization-token", "<redacted>"], a.scrub(["--authorization-token", "never-keep"]))
        self.assertNotIn("header-secret", a.clean_text("Authorization: Bearer header-secret"))

    def test_lock_excludes_another_process(self):
        with self.manager.lock():
            command = [sys.executable, "-B", str(a.ROOT / "scripts/test-artifacts.py"), "cleanup", "--root", str(self.root), "--apply"]
            result = subprocess.run(command, capture_output=True, text=True)
        self.assertEqual(2, result.returncode)
        self.assertIn("already in progress", result.stderr)
        self.assertTrue((self.root / "tests/work/old/data").exists())

    @unittest.skipUnless(os.name == "nt", "Windows file sharing contract")
    def test_real_locked_file_retained_and_retry_possible(self):
        import ctypes
        from ctypes import wintypes
        api = ctypes.WinDLL("kernel32", use_last_error=True)
        api.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
        api.CreateFileW.restype = wintypes.HANDLE
        api.CloseHandle.argtypes = [wintypes.HANDLE]
        api.CloseHandle.restype = wintypes.BOOL
        self.review()
        handle = api.CreateFileW(str(self.root / "tests/work/old/data"), 0x80000000, 1, None, 3, 0, None)
        self.assertNotEqual(ctypes.c_void_p(-1).value, handle)
        try:
            rows = self.manager.cleanup(apply=True)
            self.assertEqual("cleanup-failed", rows[0]["status"])
            self.assertTrue((self.root / "tests/work/old/data").exists())
        finally:
            api.CloseHandle(handle)
        # A fresh explicit review is necessary if a partial deletion changed metadata.
        self.review()
        self.assertEqual("removed", self.manager.cleanup(apply=True)[0]["status"])

    def test_run_defaults_to_work_runs_and_opt_in_writes_results_runs(self):
        default_run = a.Run("default run", ["synthetic"], root=self.root, paths=["tests/work/old"])
        source = self.root / "tests/work/old/receipt.json"
        source.write_text('{"status":"passed"}', encoding="utf-8")
        default_attachment = default_run.archive_json(source)
        default_report = default_run.finish(0)
        self.assertTrue(default_report.startswith("tests/work/runs/"))
        self.assertTrue((self.root / default_report).is_file())
        self.assertTrue(default_attachment.relative_to(self.root).as_posix().startswith("tests/work/runs/"))
        self.assertFalse((self.root / "tests/results/runs").exists())
        self.assertEqual("review", self.manager.records()[0]["state"])

        tracked_run = a.Run("tracked run", ["synthetic"], root=self.root, paths=["tests/work/old"], keep_evidence=True)
        tracked_attachment = tracked_run.archive_json(source)
        tracked_report = tracked_run.finish(0)
        self.assertTrue(tracked_report.startswith("tests/results/runs/"))
        self.assertTrue((self.root / tracked_report).is_file())
        self.assertTrue(tracked_attachment.relative_to(self.root).as_posix().startswith("tests/results/runs/"))
        tracked_records = [r for r in self.manager.records() if r.get("run") == tracked_run.id]
        self.assertEqual("completed", tracked_records[0]["state"])

    def test_cli_run_keep_evidence_opt_in(self):
        code = a.cli(["run", "--root", str(self.root), "--purpose", "default cli", "--command", sys.executable, "-c", "print('OK')"])
        self.assertEqual(0, code)
        self.assertEqual(1, len(list((self.root / "tests/work/runs").glob("*.md"))))
        self.assertFalse((self.root / "tests/results/runs").exists())
        self.assertFalse((self.root / "tests/results/INDEX.md").exists())

        code = a.cli(["run", "--root", str(self.root), "--purpose", "tracked cli", "--keep-evidence", "--command", sys.executable, "-c", "print('OK')"])
        self.assertEqual(0, code)
        self.assertEqual(1, len(list((self.root / "tests/results/runs").glob("*.md"))))
        self.assertTrue((self.root / "tests/results/INDEX.md").is_file())


if __name__ == "__main__":
    unittest.main()
