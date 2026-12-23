"""The name-only branch helper: same rule as the ruleset, and no identity data in reach."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts/branch-name.py"
SPEC = importlib.util.spec_from_file_location("branch_name", SCRIPT)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class BranchNameTest(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.repo = Path(temporary.name)
        self.git("init", "-q", "-b", "develop")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                 "commit", "-q", "--allow-empty", "-m", "start")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              capture_output=True, text=True, encoding="utf-8").stdout.strip()

    def run_script(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo), *args],
                              capture_output=True, text=True, encoding="utf-8")

    def test_rule_comes_from_the_ruleset(self) -> None:
        self.assertEqual(MODULE.allowed_names(), (
            ("main", "develop"),
            ("feature/", "fix/", "release/", "docs/", "test/", "refactor/", "build/"),
        ))

    def test_check_reports_pass_or_fail_for_each_name(self) -> None:
        good = ("main", "develop", "fix/a", "feature/a/b", "docs/ov170-1")
        result = self.run_script("check", *good)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), [f"branch-name: PASS allowed: {name}" for name in good])
        for bad in ("chore/a", "claude/a", "codex/a", "fix", "fix/", "Fix/a", "main/a", "@{-1}",
                    "fix/a..b", "fix//a", "fix/a.lock", "fix/a b", "xfix/a"):
            with self.subTest(name=bad):
                result = self.run_script("check", bad)
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn("branch-name: FAIL", result.stderr)

    def test_create_and_rename_touch_only_allowed_work_branches(self) -> None:
        self.assertEqual(self.run_script("create", "chore/a").returncode, 1)
        self.assertEqual(self.run_script("create", "main").returncode, 1)
        self.assertEqual(self.git("branch", "--format=%(refname:short)"), "develop")
        self.assertEqual(self.run_script("create", "fix/a").returncode, 0)
        self.assertEqual(self.git("branch", "--show-current"), "fix/a")
        self.assertEqual(self.run_script("rename", "fix/a", "chore/a").returncode, 1)
        self.assertEqual(self.run_script("rename", "develop", "fix/b").returncode, 1)
        self.assertEqual(self.run_script("rename", "fix/a", "docs/a").returncode, 0)
        self.assertEqual(self.git("branch", "--show-current"), "docs/a")

    def test_unreadable_rule_is_refused(self) -> None:
        path = self.repo / "rule.json"
        for refs in ([], ["refs/heads/main"], ["refs/tags/a", "refs/heads/fix/*"],
                     ["refs/heads/main", "refs/heads/*/x"]):
            path.write_text(json.dumps({"conditions": {"ref_name": {"exclude": refs}}}), encoding="utf-8")
            with self.subTest(refs=refs), self.assertRaises(MODULE.BranchNameError):
                MODULE.allowed_names(path)
        with self.assertRaises(MODULE.BranchNameError):
            MODULE.allowed_names(self.repo / "missing.json")

    def test_script_holds_no_address_and_reads_no_identity(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertIsNone(re.search(r"[\w.+-]+@[\w-]+\.\w+", text))
        for word in ("user.name", "user.email", "_IDENT", "%ae", "%ce"):
            self.assertNotIn(word, text)


if __name__ == "__main__":
    unittest.main()
