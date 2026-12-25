from __future__ import annotations

import json
import hashlib
import runpy
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SOURCE_ROOT = Path(__file__).resolve().parents[3]
SCRIPT = SOURCE_ROOT / "scripts/check-test-release-gate.py"


class AutomaticTestReleaseGate(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        subprocess.run(["git", "config", "user.email", "test@example.invalid"], cwd=self.root, check=True)
        subprocess.run(["git", "config", "user.name", "Test"], cwd=self.root, check=True)
        (self.root / "crates/app").mkdir(parents=True)
        (self.root / "docs/plans/active").mkdir(parents=True)
        (self.root / "docs/state").mkdir(parents=True)
        (self.root / "crates/app/main.rs").write_text("fn main() {}\n", encoding="utf-8")
        self.make_plan()
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        subprocess.run(["git", "commit", "-qm", "base"], cwd=self.root, check=True)
        self.module = runpy.run_path(str(SCRIPT))
        self.module["git"].__globals__["ROOT"] = self.root
        self.base = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.root, check=True, capture_output=True, text=True).stdout.strip()
        registry = self.root / "docs/public-test-product.json"
        registry.write_text(json.dumps({
            "schema_version": 1,
            "product_version": "0.10.0",
            "accepted_package_version": "0.10.0-test.11",
            "accepted_source_commit": self.base,
            "product_tree_sha256": self.module["product_digest"](self.base),
        }), encoding="utf-8")
        self.module["read_registry"].__globals__["REGISTRY"] = registry
        stable_registry = self.root / "docs/public-stable-release.json"
        stable_registry.write_text(
            json.dumps({"stable_version": "0.10.0"}), encoding="utf-8"
        )
        self.module["read_stable_version"].__globals__["STABLE_REGISTRY"] = stable_registry
        self.intent = self.root / "docs/test-release-intent.json"
        self.module["read_intent"].__globals__["INTENT"] = self.intent

    def make_plan(self, version="0.10.1", scope="product"):
        evidence = self.root / "docs/evidence.md"
        evidence.write_text("Reviewed synthetic fixture evidence\n", encoding="utf-8")
        digest = hashlib.sha256(evidence.read_bytes()).hexdigest()
        (self.root / "docs/state/PLAN.md").write_text(
            f"> Product version: {version}\n\n## Active fragments\n\n"
            "| Fragment | Checklist | 범위 |\n| --- | --- | --- |\n"
            "| [work](../plans/active/work.md) | APP10-* | Product |\n", encoding="utf-8")
        (self.root / "docs/plans/active/work.md").write_text(
            f"> Plan version: {version}\n> Scope: {scope}\n"
            + "".join(f"> Host {host}: supported; evidence: [record](../../evidence.md)\n"
                      for host in ("Claude", "Codex", "Antigravity")) + "\n"
            "- [x] [APP10-001] done\n"
            f"  - state: complete; evidence: repo:docs/evidence.md#sha256:{digest}\n", encoding="utf-8")

    def commit(self, path: str, text: str) -> None:
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        subprocess.run(["git", "commit", "-qm", path], cwd=self.root, check=True)

    def verify(self, plan_ids: str = "APP10-001") -> dict[str, object]:
        return self.module["verify"]("0.10.1", "0.10.1-test.1", plan_ids, "HEAD")

    def receipt(self, package_version: str = "0.10.1-test.1") -> dict[str, object]:
        return {
            "schema_version": 1,
            "package_version": package_version,
            "product_digest": self.module["product_digest"]("HEAD"),
            "os": "Windows 11",
            "date": "2026-12-02",
            "fresh_install": {"result": "pass"},
            "update_from_previous": {"result": "pass", "from_package_version": "0.10.0-test.11"},
            "usage_monitor": {"result": "pass", "state": "running"},
            "claude_session": {"result": "pass", "note": "skills and hooks listed"},
            "hosts": {
                "claude": {"version": "2.1.0", "result": "pass"},
                "codex": {"version": "0.145.0", "result": "unverified", "reason": "no quota"},
                "antigravity": {"version": "1.5.21", "result": "pass"},
            },
        }

    def commit_receipt(self, receipt=None, package_version: str = "0.10.1-test.1", notes: bool = True) -> None:
        value = receipt if receipt is not None else self.receipt(package_version)
        product = package_version.split("-", 1)[0]
        if notes and not (self.root / f"docs/releases/{product}.md").is_file():
            self.commit(f"docs/releases/{product}.md", "# Notes\n\n- Codex stays unverified: no quota\n")
        self.commit(f"docs/releases/local-client/{package_version}.json", json.dumps(value))

    def test_release_notes_must_name_each_unverified_host(self) -> None:
        self.product_change()
        self.commit_receipt(notes=False)
        with self.assertRaisesRegex(self.module["GateError"], "release notes must name"):
            self.verify()
        self.commit("docs/releases/0.10.1.md", "# Notes\n\nNothing about the skipped host.\n")
        with self.assertRaisesRegex(self.module["GateError"], "release notes must name each unverified host"):
            self.verify()

    def product_change(self) -> None:
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")

    def test_completed_product_change_authorizes_automatic_test(self) -> None:
        self.product_change()
        self.commit_receipt()
        result = self.verify()
        self.assertEqual(result["status"], "authorized")
        self.assertEqual(result["product_paths"], ["crates/app/main.rs"])
        self.assertEqual(result["local_client_receipt"]["unverified_hosts"], {"codex": "no quota"})

    def test_publication_requires_a_local_real_client_receipt_first(self) -> None:
        self.product_change()
        with self.assertRaisesRegex(self.module["GateError"], "receipt is missing"):
            self.verify()

    def test_receipt_commit_does_not_change_the_product_digest(self) -> None:
        self.product_change()
        before = self.module["product_digest"]("HEAD")
        self.commit_receipt()
        self.assertEqual(self.module["product_digest"]("HEAD"), before)
        self.assertFalse(self.module["is_product_path"]("docs/releases/local-client/0.10.1-test.1.json"))

    def test_receipt_for_other_bytes_or_versions_is_refused(self) -> None:
        self.product_change()
        stale = self.receipt()
        stale["product_digest"] = "sha256:" + "0" * 64
        self.commit_receipt(stale)
        with self.assertRaisesRegex(self.module["GateError"], "other product bytes"):
            self.verify()
        other = self.receipt()
        other["package_version"] = "0.10.1-test.2"
        self.commit_receipt(other)
        with self.assertRaisesRegex(self.module["GateError"], "another package version"):
            self.verify()

    def test_receipt_with_a_failed_step_or_unexplained_host_is_refused(self) -> None:
        self.product_change()
        cases = [
            (("fresh_install",), {"result": "fail"}, "did not pass: fresh_install"),
            (("update_from_previous",), {"result": "unverified", "reason": "skipped"}, "did not pass"),
            (("usage_monitor",), {"result": "fail"}, "failed or is missing: usage_monitor"),
            (("claude_session",), {"result": "unverified"}, "without a reason: claude_session"),
            (("hosts", "codex"), {"result": "unverified"}, "without a reason: codex"),
            (("hosts", "claude"), {"result": "fail", "reason": "crash"}, "host failed: claude"),
        ]
        for keys, value, message in cases:
            with self.subTest(keys=keys):
                receipt = self.receipt()
                target = receipt
                for key in keys[:-1]:
                    target = target[key]
                target[keys[-1]] = value
                self.commit_receipt(receipt)
                with self.assertRaisesRegex(self.module["GateError"], message):
                    self.verify()
        receipt = self.receipt()
        for host in ("claude", "codex", "antigravity"):
            receipt["hosts"][host] = {"result": "unverified", "reason": "unavailable"}
        self.commit_receipt(receipt)
        with self.assertRaisesRegex(self.module["GateError"], "no passing host"):
            self.verify()
        receipt = self.receipt()
        del receipt["hosts"]["antigravity"]
        self.commit_receipt(receipt)
        with self.assertRaisesRegex(self.module["GateError"], "must name"):
            self.verify()

    def test_the_qualify_script_writes_the_reason_the_gate_reads(self) -> None:
        # An unverified Claude session needs `reason` (the gate's `has_reason`); the receipt
        # generator wrote `note` for test.17 and test.18, fixed by hand each time.
        source = (SOURCE_ROOT / "scripts/qualify-real-host-clients.py").read_text(encoding="utf-8")
        self.assertIn('report["claude_session"] = {"result": args.claude_session, "reason":', source)
        self.assertNotIn('"note": clean(args.claude_session_note)', source)

    def test_receipt_with_a_user_path_is_refused(self) -> None:
        self.product_change()
        receipt = self.receipt()
        receipt["hosts"]["codex"]["reason"] = "failed under C:\\Users\\someone\\.codex"
        self.commit_receipt(receipt)
        with self.assertRaisesRegex(self.module["GateError"], "local user path"):
            self.verify()

    def test_next_patch_product_can_start_at_test_one_from_the_accepted_baseline(self) -> None:
        self.make_plan(version="0.10.2")
        self.commit("crates/app/main.rs", "fn main() { println!(\"next patch\"); }\n")
        self.commit_receipt(package_version="0.10.2-test.1")
        result = self.module["verify"]("0.10.2", "0.10.2-test.1", "APP10-001", "HEAD")
        self.assertEqual(result["status"], "authorized")
        self.assertEqual(result["base_package_version"], "0.10.0-test.11")

    def test_unregistered_historical_completion_is_not_release_authority(self):
        self.commit("docs/plans/active/old.md", "- [x] [OLD10-001] historical completion\n")
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        with self.assertRaisesRegex(self.module["GateError"], "absent"):
            self.verify("OLD10-001")

    def test_source_only_criterion_is_not_product_authority(self):
        self.make_plan(scope="source")
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        with self.assertRaisesRegex(self.module["GateError"], "source-only"):
            self.verify()

    def test_uncommitted_plan_edit_is_not_bound_to_candidate(self):
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        p = self.root / "docs/plans/active/work.md"
        p.write_text(p.read_text(encoding="utf-8") + "uncommitted claim\n", encoding="utf-8")
        with self.assertRaisesRegex(self.module["GateError"], "candidate commit"):
            self.verify()

    def test_candidate_version_must_match_active_plan(self):
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        with self.assertRaisesRegex(self.module["GateError"], "active plan"):
            self.module["verify"]("0.10.2", "0.10.2-test.1", "APP10-001", "HEAD")

    def test_older_product_cannot_reuse_a_newer_accepted_baseline(self) -> None:
        registry = self.module["read_registry"].__globals__["REGISTRY"]
        value = json.loads(registry.read_text(encoding="utf-8"))
        value["product_version"] = "0.10.2"
        registry.write_text(json.dumps(value), encoding="utf-8")
        self.commit("crates/app/main.rs", "fn main() { println!(\"older\"); }\n")
        with self.assertRaisesRegex(self.module["GateError"], "older than"):
            self.verify()

    def test_public_stable_version_cannot_receive_another_test_number(self) -> None:
        self.commit("crates/app/main.rs", "fn main() { println!(\"reused stable\"); }\n")
        with self.assertRaisesRegex(self.module["GateError"], "newer than"):
            self.module["verify"]("0.10.0", "0.10.0-test.12", "APP10-001", "HEAD")

    def test_source_only_changes_never_create_a_numbered_test(self) -> None:
        for path in ("docs/note.md", ".agents/skills/example/SKILL.md", "tests/test_x.py", ".github/workflows/ci.yml"):
            with self.subTest(path=path):
                self.commit(path, "source-only\n")
                with self.assertRaisesRegex(self.module["GateError"], "shipped product bytes did not change"):
                    self.verify()

    def test_missing_or_incomplete_plan_id_refuses_product_change(self) -> None:
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        for value in ("", "APP10-002", "REL10-003", "bad"):
            with self.subTest(value=value), self.assertRaises(self.module["GateError"]):
                self.verify(value)

    def test_same_product_digest_refuses_duplicate_number(self) -> None:
        self.commit("docs/note.md", "no product change\n")
        with self.assertRaisesRegex(self.module["GateError"], "shipped product bytes did not change"):
            self.verify()

    def test_registry_digest_tamper_is_refused(self) -> None:
        registry = self.module["read_registry"].__globals__["REGISTRY"]
        value = json.loads(registry.read_text(encoding="utf-8"))
        value["product_tree_sha256"] = "sha256:" + "0" * 64
        registry.write_text(json.dumps(value), encoding="utf-8")
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        with self.assertRaisesRegex(self.module["GateError"], "registry digest is stale"):
            self.verify()

    def test_product_path_classifier_excludes_release_scaffolding(self) -> None:
        is_product = self.module["is_product_path"]
        self.assertTrue(is_product("crates/hive-cli/src/main.rs"))
        self.assertTrue(is_product("harness/directives/00-project-harness.md"))
        self.assertFalse(is_product("docs/releases/0.10.0.md"))
        self.assertFalse(is_product(".agents/skills/update-summary/SKILL.md"))
        self.assertFalse(is_product(".github/workflows/release.yml"))

    def test_automatic_intent_supplies_completed_plan_without_user_input(self) -> None:
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        self.intent.write_text(json.dumps({
            "schema_version": 1,
            "product_version": "0.10.1",
            "package_version": "0.10.1-test.1",
            "plan_ids": ["APP10-001"],
            "product_tree_sha256": self.module["product_digest"]("HEAD"),
        }), encoding="utf-8")
        self.commit_receipt()
        self.assertEqual(
            self.module["verify"]("0.10.1", "0.10.1-test.1", None, "HEAD")["status"],
            "authorized",
        )

    def test_automatic_intent_cannot_authorize_another_product_tree(self) -> None:
        self.commit("crates/app/main.rs", "fn main() { println!(\"new\"); }\n")
        self.intent.write_text(json.dumps({
            "schema_version": 1,
            "product_version": "0.10.1",
            "package_version": "0.10.1-test.1",
            "plan_ids": ["APP10-001"],
            "product_tree_sha256": "sha256:" + "0" * 64,
        }), encoding="utf-8")
        with self.assertRaisesRegex(self.module["GateError"], "does not match"):
            self.module["verify"]("0.10.1", "0.10.1-test.1", None, "HEAD")

    def candidate_receipt_setup(self) -> tuple[Path, Path, str]:
        """A Windows candidate check receipt from a CI run, bound to its run and artifacts."""
        self.product_change()
        self.commit("docs/releases/0.10.1.md", "# Notes\n\n- Codex stays unverified: no quota\n")
        head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.root, check=True,
                              capture_output=True, text=True).stdout.strip()
        dist = self.root / "dist"
        dist.mkdir()
        names = self.module["candidate_artifact_names"]("0.10.1", "0.10.1-test.1")
        for name in names:
            (dist / name).write_bytes(f"bytes of {name}".encode())
        receipt = self.receipt()
        receipt["candidate"] = {
            "run_id": "123", "source_commit": head,
            "artifacts": {name: self.module["file_digest"](dist / name) for name in names},
        }
        path = self.root / "windows-candidate-check.json"
        path.write_text(json.dumps(receipt), encoding="utf-8")
        return path, dist, head

    def verify_candidate(self, path: Path, dist: Path, head: str, run_id: str = "123") -> dict[str, object]:
        return self.module["verify_candidate_receipt"](
            path, head, "0.10.1", "0.10.1-test.1", self.module["product_digest"](head), run_id, dist
        )

    def test_windows_candidate_check_receipt_passes_without_a_committed_receipt(self) -> None:
        path, dist, head = self.candidate_receipt_setup()
        result = self.verify_candidate(path, dist, head)
        self.assertEqual(result["candidate_run_id"], "123")
        self.assertEqual(result["unverified_hosts"], {"codex": "no quota"})
        with self.assertRaisesRegex(self.module["GateError"], "receipt is missing"):
            self.module["verify_local_client_receipt"](
                head, "0.10.1", "0.10.1-test.1", self.module["product_digest"](head)
            )

    def test_windows_candidate_check_receipt_is_bound_to_its_run_commit_and_bytes(self) -> None:
        path, dist, head = self.candidate_receipt_setup()
        with self.assertRaisesRegex(self.module["GateError"], "another candidate run"):
            self.verify_candidate(path, dist, head, run_id="124")
        original = json.loads(path.read_text(encoding="utf-8"))
        zip_name, tgz_name = self.module["candidate_artifact_names"]("0.10.1", "0.10.1-test.1")
        cases = [
            (lambda r: r.pop("candidate"), "not bound to a candidate run"),
            (lambda r: r["candidate"].update(source_commit="0" * 40), "another commit"),
            (lambda r: r["candidate"]["artifacts"].pop(tgz_name), f"did not check {tgz_name}"),
            (lambda r: r["candidate"]["artifacts"].update({zip_name: "sha256:" + "0" * 64}), "other bytes"),
            (lambda r: r.update(product_digest="sha256:" + "0" * 64), "other product bytes"),
            (lambda r: r["fresh_install"].update(result="fail"), "did not pass: fresh_install"),
            # OV170-252: named in the notes with its reason, and still refused.
            (lambda r: r["hosts"]["claude"].update(result="unverified", reason="probe failed"),
             "did not pass for claude: probe failed"),
        ]
        self.commit("docs/releases/0.10.1.md", "# Notes\n\n- Codex and Claude stay unverified\n")
        head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.root, check=True,
                              capture_output=True, text=True).stdout.strip()
        original["candidate"]["source_commit"] = head
        for change, message in cases:
            with self.subTest(message=message):
                receipt = json.loads(json.dumps(original))
                change(receipt)
                path.write_text(json.dumps(receipt), encoding="utf-8")
                with self.assertRaisesRegex(self.module["GateError"], message):
                    self.verify_candidate(path, dist, head)
        path.write_text(json.dumps(original), encoding="utf-8")
        (dist / tgz_name).write_bytes(b"rebuilt")
        with self.assertRaisesRegex(self.module["GateError"], "other bytes"):
            self.verify_candidate(path, dist, head)
        (dist / tgz_name).unlink()
        with self.assertRaisesRegex(self.module["GateError"], "artifact is missing"):
            self.verify_candidate(path, dist, head)

    def test_candidate_receipt_options_go_together(self) -> None:
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--product-version", "0.10.1", "--package-version",
             "0.10.1-test.1", "--local-client-receipt-only", "--receipt-file", "x.json"],
            cwd=self.root, capture_output=True, text=True, check=False,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("go together", result.stderr)


class WindowsCandidateCheckScript(unittest.TestCase):
    """`qualify-real-host-clients.py` pieces the Windows candidate job relies on."""

    def setUp(self) -> None:
        self.module = runpy.run_path(str(SOURCE_ROOT / "scripts/qualify-real-host-clients.py"))

    def test_previous_release_is_the_newest_published_older_version(self) -> None:
        previous = self.module["previous_published"]
        versions = ["0.16.0", "0.16.1", "0.17.0-test", "0.17.0-test.9", "0.17.0-test.21",
                    "0.17.0-test.22", "0.17.0-test.24", "0.18.0", "not-a-version"]
        self.assertEqual(previous("0.17.0-test.23", versions), "0.17.0-test.22")
        self.assertEqual(previous("0.17.0-test.10", versions), "0.17.0-test.9")
        self.assertEqual(previous("0.17.0-test.1", versions), "0.17.0-test")
        self.assertEqual(previous("0.17.0", versions), "0.17.0-test.24")
        self.assertEqual(previous("0.17.0-test.1", ["0.16.1"]), "0.16.1")
        self.assertIsNone(previous("0.10.0", versions))

    def test_the_candidate_never_runs_against_the_real_user_folder(self) -> None:
        calls: list[tuple[list[str], dict[str, str]]] = []

        def run(command, environment, _cwd, _timeout):
            calls.append((command, environment))
            return {"code": 0, "stdout": '{"data": {"controller_alive": false}}', "stderr": ""}

        step = self.module["monitor_step"]
        with tempfile.TemporaryDirectory() as directory, mock.patch.dict(step.__globals__, {"run": run}):
            result = step(Path("hive"), Path(directory), str)
            self.assertEqual([command[command.index("--user-root") + 1] for command, _ in calls], [directory])
            self.assertIn(directory, (calls[0][1].get("USERPROFILE"), calls[0][1].get("HOME")))
        self.assertEqual((result["result"], result["scope"]), ("unverified", "throwaway-root"))
        self.assertTrue(result["reason"])

    def seed_with(self, known: str, other_code: str = "hive.invalid-input") -> tuple[str, dict, list[str]]:
        """Seed with a release that accepts only the usage settings name `known`."""
        tried: list[str] = []

        def hive_step(_hive, arguments, _root, _clean):
            text = Path(arguments[4]).read_text(encoding="utf-8")
            names = (("usage_monitor", "threshold_remaining_percent"), ("usage_guard", "stop_remaining_percent"))
            tried.append(next(group for group, percent in names
                              if f"\n{group}:\n  enabled: true\n  {percent}: 20\n" in text))
            passed = tried[-1] == known
            return {"result": "pass" if passed else "fail", "code": "ok" if passed else other_code}

        seed = self.module["seed_previous"]
        with tempfile.TemporaryDirectory() as directory, \
                mock.patch.dict(seed.__globals__, {"hive_step": hive_step}):
            root, step = seed(Path("hive"), Path(directory), ["claude"], "all", str)
        return root.name, step, tried

    def test_a_previous_release_gets_the_usage_settings_name_it_knows(self) -> None:
        root, step, tried = self.seed_with("usage_guard")
        self.assertEqual((step["result"], tried), ("pass", ["usage_monitor", "usage_guard"]))
        self.assertEqual(root, "update-all-usage_guard")  # the refused try left nothing in it
        self.assertEqual(self.seed_with("usage_monitor")[2], ["usage_monitor"])

    def test_another_failure_of_the_previous_release_is_not_hidden_by_a_second_try(self) -> None:
        _, step, tried = self.seed_with("usage_guard", "hive.host-failed")
        self.assertEqual((step["code"], tried), ("hive.host-failed", ["usage_monitor"]))

    def test_reasons_never_carry_a_user_folder_the_gate_refuses(self) -> None:
        clean = self.module["Sanitizer"](Path("/nonexistent/work"))
        gate = runpy.run_path(str(SCRIPT))
        for text in ("failed at C:\\Users\\RUNNER~1\\AppData\\Local\\Temp\\x.log",
                     "cannot read C:/Users/someone/.codex/config.toml",
                     "missing /home/runner/.claude/settings.json"):
            with self.subTest(text=text):
                self.assertIsNone(gate["LOCAL_PATH"].search(clean(text)))

    def test_an_installed_npm_platform_package_is_checked_in_place(self) -> None:
        matches = self.module["installed_package_matches"]
        with tempfile.TemporaryDirectory() as temporary:
            package = Path(temporary) / "node_modules/@aigent-hive/win32-x64"
            (package / "bin").mkdir(parents=True)
            binary = package / "bin/hive.exe"
            binary.write_bytes(b"candidate")
            manifest = {"name": "@aigent-hive/win32-x64", "version": "0.17.0-test.23"}
            (package / "package.json").write_text(json.dumps(manifest), encoding="utf-8")
            self.assertTrue(matches(binary, "win32-x64", "0.17.0-test.23"))
            self.assertFalse(matches(binary, "win32-x64", "0.17.0-test.22"))
            self.assertFalse(matches(binary, "linux-x64", "0.17.0-test.23"))
            loose = Path(temporary) / "hive.exe"
            loose.write_bytes(b"candidate")
            self.assertFalse(matches(loose, "win32-x64", "0.17.0-test.23"))


if __name__ == "__main__":
    unittest.main()
