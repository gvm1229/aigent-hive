"""Projects whose Hive upgrade stopped part-way and that `--recover` cannot finish (OV170-307)."""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
from pathlib import Path
from zipfile import ZipFile

from tests.conformance.support.harness import Phase1CliTestCase, REPOSITORY_ROOT

PREDECESSOR = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.16.1/public-stable"
JOURNAL = ".hive/runtime/project-upgrade-journal.json"
USER_LINE = b"\nProject note written by the user.\n"


def digest(path: Path) -> str | None:
    return "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else None


class StalledProjects(Phase1CliTestCase):
    """Builds each stalled state from the published 0.16.1 project with a really stopped process."""

    def hive(self, *arguments: str, **environment: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [str(self.hive_binary), *arguments, "--output", "json"], cwd=self.work_root,
            check=False, text=True, capture_output=True, timeout=60,
            env={**os.environ, "HIVE_FIRST_RUN_MIGRATION": "off", **environment})

    def interrupted(self, name: str) -> tuple[Path, dict]:
        """An upgrade stopped after half of its files; returns the project and its journal."""
        metadata = json.loads((PREDECESSOR / "manifest.json").read_bytes())
        archive = PREDECESSOR / metadata["archive"]
        self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(), metadata["sha256"])
        target = self.work_root / name
        with ZipFile(archive) as package:
            package.extractall(target)
        agents = target / "AGENTS.md"
        agents.write_bytes(agents.read_bytes() + USER_LINE)
        upgrade = ("project", "upgrade", "--target", str(target))
        planned = json.loads(self.hive(*upgrade, "--dry-run").stdout)
        half = len(planned["changed_paths"]) // 2
        self.assertGreater(half, 1, planned)
        stopped = self.hive(*upgrade, "--apply", HIVE_PROJECT_UPGRADE_INTERRUPT_AFTER=str(half))
        self.assertEqual(stopped.returncode, 86, stopped.stdout + stopped.stderr)
        journal = json.loads((target / JOURNAL).read_bytes())
        applied = [change for change in journal["changes"]
                   if digest(target / change["path"]) == change["after_digest"]]
        self.assertEqual(len(applied), half)
        return target, journal

    def user_edited(self, name: str = "user-edited") -> tuple[Path, str]:
        """The user changed a file the stopped upgrade had already written."""
        target, journal = self.interrupted(name)
        edited = next(change["path"] for change in journal["changes"]
                      if change["before_digest"] and change["after_digest"]
                      and change["path"].endswith(".md")
                      and digest(target / change["path"]) == change["after_digest"])
        path = target / edited
        path.write_bytes(path.read_bytes() + USER_LINE)
        return target, edited

    def journal_damaged(self, name: str = "journal-damaged") -> Path:
        target, _ = self.interrupted(name)
        (target / JOURNAL).write_bytes(b"{broken")
        return target

    def journal_removed(self, name: str = "journal-removed") -> Path:
        target, _ = self.interrupted(name)
        (target / JOURNAL).unlink()
        return target


class StalledProjectFixtures(StalledProjects):
    def recover(self, target: Path) -> dict:
        process = self.hive("project", "upgrade", "--target", str(target), "--recover")
        return {"exit": process.returncode, **json.loads(process.stdout)}

    def test_recovery_alone_does_not_finish_the_three_states(self) -> None:
        target, edited = self.user_edited()
        result = self.recover(target)
        self.assertEqual((result["exit"], result["code"]), (3, "hive.update-conflict"), result)
        self.assertIn(edited, result["message"])
        self.assertTrue((target / edited).read_bytes().endswith(USER_LINE))

        result = self.recover(self.journal_damaged())
        self.assertEqual(result["exit"], 5, result)
        self.assertIn("invalid upgrade journal", result["message"])

        result = self.recover(self.journal_removed())
        self.assertNotEqual(result["exit"], 0, result)
        self.assertIn("no project upgrade journal", result["message"])
