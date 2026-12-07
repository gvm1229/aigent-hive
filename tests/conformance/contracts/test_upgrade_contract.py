"""Upgrade contract U2, U3 and U7 in the built program (OV170-089, OV170-090)."""

from __future__ import annotations

import datetime
import hashlib
import json
import os
import subprocess
import sys
import tomllib
from pathlib import Path
from zipfile import ZipFile

from tests.conformance.support.harness import Phase1CliTestCase, REPOSITORY_ROOT, snapshot_tree

PRODUCT_VERSION = tomllib.loads(
    (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8")
)["workspace"]["package"]["version"]
PREDECESSORS = REPOSITORY_ROOT / "tests/fixtures/project-predecessors"
OLD_SETTINGS = (
    ".hive/config/project-base.json",
    ".hive/config/role-seeds.yml",
    ".hive/config/approved-skills.yml",
)
GIT_ENV = {"GIT_AUTHOR_NAME": "Fixture", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
           "GIT_COMMITTER_NAME": "Fixture", "GIT_COMMITTER_EMAIL": "fixture@example.invalid"}


class UpgradeContract(Phase1CliTestCase):
    def environment(self, user_root: Path) -> dict[str, str]:
        environment = {key: value for key, value in os.environ.items()
                       if key not in {"HIVE_FIRST_RUN_MIGRATION", "HIVE_PROJECT_SYNC"}}
        # The real user folder is never read: every path the program resolves is the test root.
        environment["USERPROFILE" if os.name == "nt" else "HOME"] = str(user_root)
        return environment

    def run_hive(self, user_root: Path, *arguments: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run([str(self.hive_binary), *arguments], cwd=self.work_root, check=False,
                              text=True, capture_output=True, env=self.environment(user_root))

    def git(self, target: Path, *arguments: str) -> None:
        subprocess.run(["git", *arguments], cwd=target, check=True, capture_output=True,
                       env={**os.environ, **GIT_ENV})

    def predecessor(self, version: str, name: str) -> Path:
        folder = PREDECESSORS / version / "public-stable"
        metadata = json.loads((folder / "manifest.json").read_bytes())
        archive = folder / metadata["archive"]
        self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(), metadata["sha256"])
        target = self.work_root / name
        with ZipFile(archive) as package:
            package.extractall(target)
        self.git(target, "init", "--quiet", "--initial-branch=main")
        self.git(target, "add", "-A")
        self.git(target, "commit", "--quiet", "-m", "fixture")
        return target

    def user_root(self, *projects: Path) -> Path:
        root = self.work_root / "home"
        config = root / ".hive/config"
        config.mkdir(parents=True)
        entries = "".join(
            f"  - id: {project.name}\n    root: {json.dumps(str(project))}\n    enabled: true\n"
            "    language: en\n    visibility: project-private\n"
            for project in projects
        )
        (config / "projects.yml").write_text(f"schema_version: 1\nprojects:\n{entries}", encoding="utf-8")
        return root

    def marker(self, root: Path, suffix: str) -> Path:
        return root / ".hive/migrations" / f"{PRODUCT_VERSION}.{suffix}"

    def assert_current_structure(self, project: Path) -> None:
        self.assertTrue((project / ".hive/project.toml").is_file())
        self.assertTrue((project / ".hive/project.lock").is_file())
        for path in OLD_SETTINGS:
            self.assertFalse((project / path).exists(), f"{project.name}: {path} is old structure")

    def test_first_command_migrates_once(self) -> None:
        """U2: an interrupted migration resumes on any command, then a second run changes nothing."""
        projects = [self.predecessor("0.16.1", "project-0161"), self.predecessor("0.9.1", "project-091")]
        originals = {project: (project / ".hive/config/project-base.json").read_bytes()
                     for project in projects}
        root = self.user_root(*projects)
        pending = self.marker(root, "pending")
        pending.parent.mkdir(parents=True)
        pending.write_text('{"schema_version":1,"status":"started"}\n', encoding="utf-8")

        first = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(first.returncode, 0, first.stderr)
        json.loads(first.stdout)  # stdout stays the command's own JSON
        self.assertIn(f"Hive {PRODUCT_VERSION}", first.stderr)
        self.assertEqual(len([line for line in first.stderr.splitlines() if line.startswith("Hive ")]), 1)
        self.assertTrue(self.marker(root, "done").is_file(), first.stderr)
        self.assertFalse(pending.exists())
        self.assertFalse(self.marker(root, "lock").exists())
        backups = root / "hive-backups" / datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d") \
            / f"first-run-{PRODUCT_VERSION}"
        for project in projects:
            self.assert_current_structure(project)
            copies = list(backups.glob(f"{project.name}-*/.hive/config/project-base.json"))
            self.assertEqual(len(copies), 1, project.name)
            self.assertEqual(copies[0].read_bytes(), originals[project], "backup keeps the bytes")

        before = {project: snapshot_tree(project) for project in projects}
        second = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertNotIn(f"Hive {PRODUCT_VERSION}", second.stderr)
        for project in projects:
            self.assertEqual(snapshot_tree(project), before[project], "a second run changes nothing")

    def start_pending(self, root: Path) -> Path:
        pending = self.marker(root, "pending")
        pending.parent.mkdir(parents=True, exist_ok=True)
        pending.write_text('{"schema_version":1,"status":"started"}\n', encoding="utf-8")
        return pending

    def stored_settings(self, project: Path) -> dict[str, str]:
        """Old settings files moved into project.toml (answers) and project.lock (records)."""
        stored: dict[str, str] = {}
        settings = tomllib.loads((project / ".hive/project.toml").read_text(encoding="utf-8"))
        for section in settings.get("sections", {}).values():
            if "content" in section:
                stored[section["path"]] = section["content"]
        lock = tomllib.loads((project / ".hive/project.lock").read_text(encoding="utf-8"))
        for entry in lock.get("stored", []):
            stored[entry["path"]] = entry["content"]
        return stored

    def test_uncommitted_edits_are_converted_and_carried(self) -> None:
        """Decision a: uncommitted Hive edits are backed up, converted and kept in the new files."""
        project = self.predecessor("0.16.1", "dirty")
        seeds = project / ".hive/config/role-seeds.yml"
        edited = seeds.read_bytes() + b"\n# local edit\n"
        seeds.write_bytes(edited)
        agents = project / "AGENTS.md"
        agents_edited = agents.read_bytes() + b"\n<!-- my own note -->\n"
        agents.write_bytes(agents_edited)
        root = self.user_root(project)
        pending = self.start_pending(root)

        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("Next:", result.stderr, "nothing is asked of the user")
        self.assertTrue(self.marker(root, "done").is_file(), result.stderr)
        self.assertFalse(pending.exists())
        self.assert_current_structure(project)
        self.assertEqual(self.stored_settings(project)[".hive/config/role-seeds.yml"].encode(), edited)
        self.assertIn(b"<!-- my own note -->", agents.read_bytes(), "a user edit is never discarded")
        backups = list((root / "hive-backups").rglob("dirty-*/.hive/config/role-seeds.yml"))
        self.assertEqual([path.read_bytes() for path in backups], [edited])
        self.assertEqual([path.read_bytes() for path in (root / "hive-backups").rglob("dirty-*/AGENTS.md")],
                         [agents_edited])

    def test_changed_protected_answers_keep_their_bytes(self) -> None:
        """Decision a: a changed approval file keeps its exact bytes; everything around converts."""
        project = self.predecessor("0.16.1", "approved")
        approvals = project / ".hive/config/approved-skills.yml"
        changed = approvals.read_bytes().rstrip(b"\n") + b"\n# approved by me\n"
        approvals.write_bytes(changed)
        self.git(project, "add", "-A")
        self.git(project, "commit", "--quiet", "-m", "my approval")
        root = self.user_root(project)
        self.start_pending(root)

        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.marker(root, "done").is_file(), result.stderr)
        self.assert_current_structure(project)
        self.assertEqual(self.stored_settings(project)[".hive/config/approved-skills.yml"].encode(), changed)

    def test_merge_in_progress_waits_and_converts_after_it_finishes(self) -> None:
        """Decision a: a merge in progress is not touched; the next run after it converts silently."""
        project = self.predecessor("0.16.1", "merging")
        git_dir = project / ".git"
        (git_dir / "MERGE_HEAD").write_text(
            subprocess.run(["git", "rev-parse", "HEAD"], cwd=project, check=True, text=True,
                           capture_output=True).stdout, encoding="utf-8")
        root = self.user_root(project)
        pending = self.start_pending(root)
        before = snapshot_tree(project)

        waiting = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(waiting.returncode, 0, waiting.stderr)
        self.assertIn("merge finishes", waiting.stderr)
        self.assertNotIn("Next:", waiting.stderr)
        self.assertEqual(snapshot_tree(project), before, "the tree is not touched during a merge")
        self.assertEqual(json.loads(pending.read_text(encoding="utf-8"))["status"], "waiting")
        self.assertFalse(self.marker(root, "done").exists())

        (git_dir / "MERGE_HEAD").unlink()
        after = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(after.returncode, 0, after.stderr)
        self.assert_current_structure(project)
        self.assertTrue(self.marker(root, "done").is_file(), after.stderr)

    def test_090_project_reaches_the_current_structure(self) -> None:
        """Decision b: a real 0.9.0 project (captured with the v0.9.0 release binary) converts."""
        project = self.predecessor("0.9.0", "project-090")
        original = (project / ".hive/config/project-base.json").read_bytes()
        root = self.user_root(project)
        self.start_pending(root)
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.marker(root, "done").is_file(), result.stderr)
        self.assert_current_structure(project)
        copies = list((root / "hive-backups").rglob("project-090-*/.hive/config/project-base.json"))
        self.assertEqual([path.read_bytes() for path in copies], [original])

    def test_current_installation_is_never_touched(self) -> None:
        """U2: without an older installation or a pending marker nothing is read or written."""
        project = self.predecessor("0.16.1", "untouched")
        root = self.user_root(project)
        before = snapshot_tree(project)
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((root / ".hive/migrations").exists())
        self.assertEqual(snapshot_tree(project), before)

    def test_every_historical_handoff_form_is_listed(self) -> None:
        """U7: one form file per parent group, covering every public stable before 0.17.0."""
        folder = REPOSITORY_ROOT / "tests/fixtures/handoff-forms"
        parents = []
        for path in sorted(folder.glob("*.json")):
            value = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(value["schema_version"], 1, path.name)
            parents.extend(value["parents"])
        expected = ["0.8.0", *[f"0.9.{n}" for n in range(6)], *[f"0.10.{n}" for n in range(4)],
                    "0.11.0", "0.11.1", "0.12.0", "0.13.0", "0.13.1", "0.14.0", "0.14.1", "0.14.2",
                    *[f"0.15.{n}" for n in range(4)], "0.16.0", "0.16.1"]
        self.assertEqual(sorted(parents), sorted(expected))
        self.assertEqual(len(parents), 25)

    def test_schema_corpus_check_passes(self) -> None:
        """U3: every old-format sample reads in this program and none was deleted."""
        result = subprocess.run([sys.executable, "scripts/check-schema-corpus.py", "--output", "json"],
                                cwd=REPOSITORY_ROOT, check=False, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(json.loads(result.stdout)["failures"], [])
