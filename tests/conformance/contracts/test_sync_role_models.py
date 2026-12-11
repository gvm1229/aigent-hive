"""Unit and contract tests for scripts/sync-role-models.py and role-models-sync.yml."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import tomllib
import unittest
import yaml


ROOT = Path(__file__).resolve().parents[3]
SCRIPT_PATH = ROOT / "scripts" / "sync-role-models.py"
WORKFLOW_PATH = ROOT / ".github" / "workflows" / "role-models-sync.yml"
DEFAULTS_PATH = ROOT / "harness" / "roles" / "defaults.toml"

SPEC = importlib.util.spec_from_file_location("sync_role_models", SCRIPT_PATH)
SYNC = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
sys.modules["sync_role_models"] = SYNC
SPEC.loader.exec_module(SYNC)


class SyncRoleModelsTests(unittest.TestCase):
    def test_checked_in_defaults_toml_is_valid_three_role_table(self) -> None:
        data = tomllib.loads(DEFAULTS_PATH.read_text(encoding="utf-8"))
        SYNC.validate_defaults(data)
        self.assertEqual(set(data["roles"].keys()), {"orchestrator", "worker", "advisor"})
        self.assertEqual(set(data["providers"].keys()), {"codex", "claude", "antigravity"})
        self.assertEqual(data["providers"]["codex"]["roles"]["orchestrator"]["model"], "gpt-6.1-terra")
        self.assertEqual(data["providers"]["codex"]["roles"]["worker"]["model"], "gpt-6-luna")
        self.assertEqual(data["providers"]["codex"]["roles"]["advisor"]["model"], "gpt-6.2-sol")
        self.assertEqual(data["providers"]["claude"]["roles"]["orchestrator"]["model"], "claude-sonnet-5-5")
        self.assertEqual(data["providers"]["claude"]["roles"]["worker"]["model"], "claude-sonnet-5-5")
        self.assertEqual(data["providers"]["claude"]["roles"]["advisor"]["model"], "claude-opus-5-5")
        self.assertEqual(data["providers"]["antigravity"]["roles"]["orchestrator"]["model"], "gemini-4-neon-high")
        self.assertEqual(data["providers"]["antigravity"]["roles"]["worker"]["model"], "gemini-4-neon-medium")
        self.assertEqual(data["providers"]["antigravity"]["roles"]["advisor"]["model"], "gemini-4-neon-high")

    def test_noop_when_snapshot_matches_current_or_older_versions(self) -> None:
        data = tomllib.loads(DEFAULTS_PATH.read_text(encoding="utf-8"))
        observed = {
            "codex": ["gpt-5.6-terra", "gpt-6.1-terra", "gpt-6-luna", "gpt-6.2-sol", "gpt-7-astra"],
            "claude": ["claude-sonnet-5", "claude-sonnet-5-5", "claude-opus-5-5", "sonnet"],
            "antigravity": ["gemini-4-neon-high", "gemini-4-neon-medium", "gemini-4-neon-latest"],
        }
        changes = SYNC.plan_updates(data, observed)
        self.assertEqual(changes, [])

    def test_deterministic_upgrade_within_same_tier_and_apply_preserves_structure(self) -> None:
        original = DEFAULTS_PATH.read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            defaults_copy = tmp_path / "defaults.toml"
            defaults_copy.write_text(original, encoding="utf-8", newline="\n")
            snapshot_path = tmp_path / "snapshot.json"
            snapshot_path.write_text(
                json.dumps(
                    {
                        "codex": "Supported models: gpt-6.2-terra, gpt-6-luna, gpt-6.2-sol, gpt-7-astra",
                        "claude": ["claude-sonnet-5-6", "claude-opus-5-5", "claude-sonnet-latest"],
                        "antigravity": ["gemini-4.1-neon-high", "gemini-4-neon-medium"],
                    }
                ),
                encoding="utf-8",
            )
            pr_body_path = tmp_path / "pr-body.md"
            rc = SYNC.main(
                [
                    "--defaults",
                    str(defaults_copy),
                    "--snapshot",
                    str(snapshot_path),
                    "--apply",
                    "--pr-body",
                    str(pr_body_path),
                ]
            )
            self.assertEqual(rc, 0)
            updated = tomllib.loads(defaults_copy.read_text(encoding="utf-8"))
            SYNC.validate_defaults(updated)
            self.assertEqual(updated["providers"]["codex"]["roles"]["orchestrator"]["model"], "gpt-6.2-terra")
            self.assertEqual(updated["providers"]["codex"]["roles"]["worker"]["model"], "gpt-6-luna")
            self.assertEqual(updated["providers"]["claude"]["roles"]["orchestrator"]["model"], "claude-sonnet-5-6")
            self.assertEqual(updated["providers"]["claude"]["roles"]["worker"]["model"], "claude-sonnet-5-6")
            self.assertEqual(updated["providers"]["claude"]["roles"]["advisor"]["model"], "claude-opus-5-5")
            self.assertEqual(updated["providers"]["antigravity"]["roles"]["orchestrator"]["model"], "gemini-4.1-neon-high")
            self.assertEqual(updated["providers"]["antigravity"]["roles"]["advisor"]["model"], "gemini-4.1-neon-high")
            self.assertEqual(updated["providers"]["antigravity"]["roles"]["worker"]["model"], "gemini-4-neon-medium")
            body = pr_body_path.read_text(encoding="utf-8")
            self.assertIn("gpt-6.2-terra", body)
            self.assertIn("claude-sonnet-5-6", body)
            self.assertIn("gemini-4.1-neon-high", body)
            self.assertNotIn("astra", body)

    def test_workflow_targets_develop_weekly_without_auto_merge_or_main_push(self) -> None:
        text = WORKFLOW_PATH.read_text(encoding="utf-8")
        workflow = yaml.safe_load(text)
        triggers = workflow.get("on", workflow.get(True, {}))
        self.assertIn("schedule", triggers)
        self.assertIn("workflow_dispatch", triggers)
        self.assertIn("ref: develop", text)
        self.assertIn("--base develop", text)
        self.assertNotIn("gh pr merge", text)
        self.assertNotIn("origin main", text)
        self.assertIn("scripts/sync-role-models.py", text)


if __name__ == "__main__":
    unittest.main()
