#!/usr/bin/env python3
"""Public Korean test acceptance must install and qualify exact registry bytes."""

from __future__ import annotations

import importlib.util
import json
import re
import subprocess
import sys
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[3]
WORKFLOW = ROOT / ".github/workflows/public-test-acceptance.yml"
REGISTERED_WORKFLOW = ROOT / ".github/workflows/release-runtime.yml"
CANDIDATE_WORKFLOW = ROOT / ".github/workflows/release.yml"
SCRIPT = ROOT / "scripts/qualify-korean-public-test.py"
VECTOR_ONBOARDING_SCRIPT = ROOT / "scripts/qualify-vector-onboarding-public-test.py"


class PublicTestAcceptanceContract(unittest.TestCase):
    def test_interactive_acceptance_starts_with_original_public_updater(self) -> None:
        text = WORKFLOW.read_text(encoding="utf-8")
        self.assertLess(text.index("Qualify original public update"), text.index("Install the exact public npm package"))
        for required in (
            "previous=$(jq -r .stable_version docs/public-stable-release.json)", "--owner direct", "--owner npm --redirected",
            "setup-ko setup-en project cancel-resume unattended", "--scenario windows-terminal",
            "test_recorded_model_project_choices_remain_a_real_cli_regression_gate",
            "test_recorded_model_user_choices_remain_a_real_cli_regression_gate",
            "HIVE_PUBLIC_PACKAGE_VERSION: ${{ inputs.package_version }}",
            "windows-monitor-ci.py real-codex",
        ):
            self.assertIn(required, text)

    def test_public_update_refuses_local_os_before_installing_or_creating_fixture(self) -> None:
        import os
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            fixture = Path(directory) / "must-not-exist"
            result = subprocess.run([sys.executable, str(ROOT / "tests/fixtures/interactive-cli/public-update-ci.py"),
                "--fixture", str(fixture), "--package-version", "0.14.0-test.1", "--previous-version", "0.13.1", "--owner", "npm"],
                env={**os.environ, "GITHUB_ACTIONS": "false", "RUNNER_ENVIRONMENT": ""}, capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn("requires an isolated hosted OS", result.stderr)
            self.assertFalse(fixture.exists())

    def test_public_update_expects_the_registered_project_converted_by_the_update(self) -> None:
        """0.17.0-test.15 run 48335039752: U2 converts the project inside `hive update`, so the
        acceptance must check the conversion instead of an unchanged project tree."""
        import tempfile
        spec = importlib.util.spec_from_file_location(
            "public_update_ci", ROOT / "tests/fixtures/interactive-cli/public-update-ci.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        check = module.assert_project_converted
        ledger = json.dumps({"schema_version": 1, "files": [{"path": path} for path in (
            ".agents/skills/run-resume/SKILL.md", ".agents/skills/ship/SKILL.md", "AGENTS.md")]}).encode()
        block = b"<!-- AIGENT-HIVE:START -->\n%s<!-- AIGENT-HIVE:END -->\n"
        user_skill = ".agents/skills/my-own/SKILL.md"
        before = {"AGENTS.md": block % b"old\n" + b"\n## Mine\n", "README.md": b"r",
                  ".hive/config/harness.toml": b"h", ".hive/config/project-base.json": ledger,
                  ".hive/team/roles/user-note.md": b"n", ".hive/knowledge/fact.md": b"k",
                  ".agents/skills/run-resume/SKILL.md": b"s", ".agents/skills/ship/SKILL.md": b"p",
                  user_skill: b"mine"}
        after = {"AGENTS.md": block % b"new\n" + b"\n## Mine\n", "README.md": b"r",
                 ".hive/config/harness.toml": b"h2", ".hive/team/roles/user-note.md": b"n",
                 ".hive/knowledge/fact.md": b"k", ".hive/project.toml": b"t", ".hive/project.lock": b"l",
                 ".agents/skills/run/SKILL.md": b"s2", ".agents/skills/ship/SKILL.md": b"p2",
                 user_skill: b"mine", ".hive/backups/project-upgrade/u-1/files/0001.bin": b"b"}
        without = lambda key: {k: v for k, v in after.items() if k != key}
        with tempfile.TemporaryDirectory() as directory:
            marker = Path(directory) / "0.17.0.done"
            marker.write_text(json.dumps({"schema_version": 1, "version": "0.17.0", "projects_migrated": 1}))
            check(before, after, marker)
            # OV170-313: an untouched Hive page is replaced by the current template; nothing else.
            page = ".hive/README.md"
            current = module.template_page(page)
            paged_before = {**before, page: b"old release text\n"}
            check(paged_before, {**after, page: current.replace(b"\n", b"\r\n")}, marker)
            for name, new in {
                "Hive page removed": dict(after),
                "Hive page changed to other text": {**after, page: b"something else\n"},
            }.items():
                with self.subTest(name), self.assertRaises(AssertionError):
                    check(paged_before, new, marker)
            failures = {
                "unchanged old structure": (before, dict(before)),
                "user file changed": (before, {**after, "README.md": b"edited"}),
                "user file removed": (before, without("README.md")),
                "no backup": (before, {k: v for k, v in after.items() if ".hive/backups/" not in k}),
                "entry file changed outside the block": (before, {**after, "AGENTS.md": block % b"new\n" + b"\n## Gone\n"}),
                "entry file wholly rewritten": (before, {**after, "AGENTS.md": b"# Replaced\n"}),
                "user note changed": (before, {**after, ".hive/team/roles/user-note.md": b"edited"}),
                "project knowledge changed": (before, {**after, ".hive/knowledge/fact.md": b"edited"}),
                "user Skill removed": (before, without(user_skill)),
                "user Skill rewritten": (before, {**after, user_skill: b"edited"}),
            }
            for name, (old, new) in failures.items():
                with self.subTest(name), self.assertRaises(AssertionError):
                    check(old, new, marker)
            marker.write_text(json.dumps({"schema_version": 1, "version": "0.17.0", "projects_migrated": 0}))
            with self.assertRaises(AssertionError):
                check(before, after, marker)

    def test_promotion_artifact_command_accepts_reruns_but_requires_exact_live_set(self) -> None:
        text = CANDIDATE_WORKFLOW.read_text(encoding="utf-8")
        command = re.search(r"artifact_names=\$\(python3 -c '([^']+)'", text)
        self.assertIsNotNone(command)
        expected = "korean-public-test-darwin-arm64,korean-public-test-linux-x64,korean-public-test-win32-x64"
        rows = [{"name": name, "expired": False} for name in expected.split(",")]
        cases = (
            (rows, True),
            (rows + [dict(rows[0])], True),
            (rows[1:], False),
            (rows + [{"name": "unrelated", "expired": False}], False),
            ([{**rows[0], "expired": True}] + rows[1:], False),
            ([{"name": rows[0]["name"]}] + rows[1:], False),
        )
        for artifacts, accepted in cases:
            with self.subTest(artifacts=artifacts):
                result = subprocess.run(
                    [sys.executable, "-c", command[1]],
                    input=json.dumps({"artifacts": artifacts}),
                    capture_output=True, text=True, check=True,
                )
                self.assertEqual(result.stdout.strip() == expected, accepted)
        invalid = subprocess.run(
            [sys.executable, "-c", command[1]], input="{}",
            capture_output=True, text=True,
        )
        self.assertNotEqual(invalid.returncode, 0)

    def test_workflow_installs_exact_public_test_on_three_platforms(self) -> None:
        text = WORKFLOW.read_text(encoding="utf-8")
        for required in (
            "windows-latest",
            "macos-15",
            "ubuntu-24.04",
            'git diff --name-only "$tag_commit"..HEAD',
            'aigent-hive@$PACKAGE_VERSION',
            "dist-tags.test",
            "dist-tags.latest",
            "docs/public-stable-release.json",
            "jq -r .stable_version",
            'test "$(npm view aigent-hive \'dist-tags.latest\')" = "$stable_version"',
            "qualify-korean-public-test.py",
            "qualify-vector-onboarding-public-test.py",
            '--package-version "$PACKAGE_VERSION"',
        ):
            with self.subTest(required=required):
                self.assertIn(required, text)
        self.assertNotIn("channel: stable", text)
        self.assertNotIn("dist-tags.latest')\" = \"0.9.5", text)
        self.assertIn("workflow_call:", text)

    def test_registered_runtime_workflow_calls_the_public_test_gate(self) -> None:
        text = REGISTERED_WORKFLOW.read_text(encoding="utf-8")
        for required in (
            "public_test_product_version",
            "public_test_package_version",
            "public_test_release_date",
            "uses: ./.github/workflows/public-test-acceptance.yml",
            "inputs.public_test_package_version != ''",
            "inputs.public_test_package_version == ''",
        ):
            with self.subTest(required=required):
                self.assertIn(required, text)

    def test_stable_promotion_binds_the_accepted_test_and_skips_replayed_qualification(self) -> None:
        text = CANDIDATE_WORKFLOW.read_text(encoding="utf-8")
        for required in (
            "promoted_test_version:",
            "acceptance_run_id:",
            "docs/public-test-product.json",
            'test "$(jq -r .accepted_package_version "$registry")" = "$PROMOTED_TEST_VERSION"',
            'test "$(jq -r .name <<<"$acceptance")" = "Public test acceptance"',
            "korean-public-test-darwin-arm64,korean-public-test-linux-x64,korean-public-test-win32-x64",
            "inputs.channel != 'stable' || inputs.promoted_test_version == ''",
        ):
            with self.subTest(required=required):
                self.assertIn(required, text)
        self.assertEqual(
            text.count("inputs.channel != 'stable' || inputs.promoted_test_version == ''"),
            2,
        )

    def test_qualifier_has_bounded_preservation_and_pack_rollback_checks(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        for required in (
            '"korean", "inspect"',
            '"korean", "verify"',
            '"korean", "sanitize"',
            '"korean", "pack", "check"',
            '"korean", "pack", "preview"',
            '"korean", "pack", "activate"',
            '"korean", "pack", "rollback"',
            '"provider_api_calls": 0',
            '"api_keys_read": 0',
        ):
            with self.subTest(required=required):
                self.assertIn(required, text)

    def test_qualifier_imports_without_third_party_dependencies(self) -> None:
        spec = importlib.util.spec_from_file_location("korean_public", SCRIPT)
        self.assertIsNotNone(spec)
        self.assertIsNotNone(spec.loader)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        self.assertTrue(callable(module.qualify))

    def test_vector_onboarding_qualifier_keeps_one_question_and_a_fixed_scope(self) -> None:
        text = VECTOR_ONBOARDING_SCRIPT.read_text(encoding="utf-8")
        for required in (
            '"setup", "feature"',
            '"claim"',
            '"answer", "--answer", "yes"',
            '"answer", "--answer", "no"',
            '"project-private"',
            '"confidential"',
            '"setup_request_digest"',
            '"session"',
        ):
            with self.subTest(required=required):
                self.assertIn(required, text)
        spec = importlib.util.spec_from_file_location("vector_onboarding_public", VECTOR_ONBOARDING_SCRIPT)
        self.assertIsNotNone(spec)
        self.assertIsNotNone(spec.loader)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        self.assertTrue(callable(module.qualify))


if __name__ == "__main__":
    unittest.main()
