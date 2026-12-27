"""OV170-323: tests and scripts never reach the real user folder, and a change there is reported."""

from __future__ import annotations

import os
import re
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from scripts import isolated_home

ROOT = Path(__file__).resolve().parents[3]


class IsolatedHome(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.base = Path(folder.name).resolve()
        self.home = self.base / "home"
        # A stand-in for the real home folder; the tests never read the real one.
        self.real = self.base / "real"
        self.real.mkdir()

    def test_every_user_level_folder_moves_and_none_is_left(self) -> None:
        variables = {**os.environ, "CODEX_HOME": str(self.real), "APPDATA": str(self.real)}
        isolated_home.enter(self.home, fence=self.base, variables=variables)
        for name in isolated_home.FOLDERS:
            self.assertTrue(Path(variables[name]).is_relative_to(self.home), name)
            self.assertTrue(Path(variables[name]).is_dir(), name)
        # Without the variable, Codex on Windows uses the real `~/.codex` (OV170-402).
        self.assertEqual(Path(variables["CODEX_HOME"]), self.home / ".codex")
        self.assertEqual(variables[isolated_home.FENCE], str(self.base))

    def test_a_half_finished_isolation_stops_instead_of_using_the_real_folder(self) -> None:
        for name in (*isolated_home.FOLDERS, *isolated_home.REMOVED):
            variables: dict[str, str] = {}
            isolated_home.enter(self.home, variables=variables)
            variables[name] = str(self.real)
            with self.subTest(name), self.assertRaisesRegex(isolated_home.IsolationError, name):
                isolated_home.verify(self.home, variables)
            if name in isolated_home.FOLDERS:
                del variables[name]
                with self.assertRaisesRegex(isolated_home.IsolationError, name):
                    isolated_home.verify(self.home, variables)

    def test_the_account_home_ignores_the_variables(self) -> None:
        with mock.patch.dict(os.environ, {"HOME": str(self.home), "USERPROFILE": str(self.home)}):
            self.assertNotEqual(isolated_home.account_home(), self.home)
            self.assertTrue(isolated_home.account_home().is_dir())

    def test_the_real_home_is_refused_as_a_disposable_one(self) -> None:
        with mock.patch.object(isolated_home, "account_home", return_value=self.real):
            with self.assertRaises(isolated_home.IsolationError):
                isolated_home.enter(self.real, variables={})

    def watch(self) -> isolated_home.Watch:
        for relative in (".hive/install/claude.json", ".claude/CLAUDE.md", ".hive/runtime/usage-monitor/state.json"):
            path = self.real / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("before", encoding="utf-8")
        (self.real / "hive-backups").mkdir()
        return isolated_home.Watch(self.real, str(self.real / "hive"))

    def test_the_watch_reports_what_an_installation_changes(self) -> None:
        watch = self.watch()
        watch.verify()
        (self.real / ".hive/install/claude.json").write_text("changed bytes", encoding="utf-8")
        (self.real / ".hive/migrations").mkdir()
        (self.real / ".hive/migrations/0.17.0.done").write_text("", encoding="utf-8")
        (self.real / "hive-backups/install-1").mkdir()
        (self.real / ".codex").mkdir()
        self.assertEqual(watch.changes(), [
            ".codex", ".hive/install/claude.json", ".hive/migrations", ".hive/migrations/0.17.0.done",
            "hive-backups/install-1"])
        with self.assertRaisesRegex(isolated_home.IsolationError, "claude.json"):
            watch.verify()

    def test_ordinary_use_during_a_run_is_not_a_change(self) -> None:
        watch = self.watch()
        (self.real / ".hive/runtime/usage-monitor/state.json").write_text("new reading", encoding="utf-8")
        (self.real / ".claude/projects").mkdir()
        (self.real / ".hive/install/pending-host-refresh.json").write_text("retry", encoding="utf-8")
        watch.verify()

    def test_guarded_restores_the_variables_and_fails_after_a_change(self) -> None:
        watch = self.watch()
        before = dict(os.environ)
        with mock.patch.object(isolated_home, "Watch", return_value=watch):
            with self.assertRaises(isolated_home.IsolationError):
                with isolated_home.guarded() as home:
                    self.assertEqual(Path(os.environ["HOME"]), home)
                    (self.real / ".claude/CLAUDE.md").write_text("replaced", encoding="utf-8")
            (self.real / ".claude/CLAUDE.md").write_text("again", encoding="utf-8")
            self.assertEqual(isolated_home.run_script(lambda: 0), 1)
        self.assertEqual(dict(os.environ), before)

    def test_scripts_that_start_hive_run_in_a_disposable_home(self) -> None:
        """Every script with a `--hive` or `--candidate` option uses the isolated entry point."""
        # Both check the installation that the person names, which an unpublished Hive refuses.
        named = {"qualify-local-hosts.py", "recover-dev-install.py"}
        missing = [
            path.name for path in sorted((ROOT / "scripts").glob("*.py"))
            if re.search(r"""add_argument\(\s*["']--(hive|candidate|binary)["']""", path.read_text(encoding="utf-8"))
            and "run_script(main)" not in path.read_text(encoding="utf-8") and path.name not in named
        ]
        self.assertEqual(missing, [])

    def test_only_the_release_workflow_builds_a_published_hive(self) -> None:
        users = {path.name: path.read_text(encoding="utf-8").count("AIGENT_HIVE_PUBLISHED_BUILD=1")
                 for path in (ROOT / ".github/workflows").glob("*.yml")}
        self.assertEqual({name: count for name, count in users.items() if count}, {"release.yml": 2})
        release = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        mark = "grep -aq 'aigent-hive-build-mark:published'"
        # Every target, also the one its build runner cannot run, and the public package.
        self.assertEqual(release.count(mark), 2)
        self.assertEqual(release.count("cargo build --release --locked --target \"$TARGET\" --bin hive"), 2)
        acceptance = (ROOT / ".github/workflows/public-test-acceptance.yml").read_text(encoding="utf-8")
        self.assertEqual(acceptance.count(mark), 1)


if __name__ == "__main__":
    unittest.main()
