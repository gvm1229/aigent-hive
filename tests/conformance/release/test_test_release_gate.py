from __future__ import annotations

import json
import hashlib
import runpy
import subprocess
import tempfile
import unittest
from pathlib import Path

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
        (self.root / "docs/plans/PLAN.md").write_text(
            f"> Product version: {version}\n\n## Active fragments\n\n"
            "| Fragment | Checklist | 범위 |\n| --- | --- | --- |\n"
            "| [work](active/work.md) | APP10-* | Product |\n", encoding="utf-8")
        (self.root / "docs/plans/active/work.md").write_text(
            f"> Plan version: {version}\n> Scope: {scope}\n\n"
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


if __name__ == "__main__":
    unittest.main()
