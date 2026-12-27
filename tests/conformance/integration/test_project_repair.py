"""Projects whose Hive upgrade stopped part-way and that `--recover` cannot finish (OV170-307)."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import unittest
from pathlib import Path
from zipfile import ZipFile

from jsonschema import Draft202012Validator, FormatChecker

from tests.conformance.support.harness import (
    ACTION_RESULT_SCHEMA,
    Phase1CliTestCase,
    REPOSITORY_ROOT,
    snapshot_tree,
)

PREDECESSOR = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.16.1/public-stable"
JOURNAL = ".hive/runtime/project-upgrade-journal.json"
USER_LINE = b"\nProject note written by the user.\n"
MOVED_SETTINGS = {f".hive/config/{name}.yml"
                  for name in ("approved-skills", "knowledge-scope", "role-seeds")}


def digest(path: Path) -> str | None:
    return "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else None


class StalledProjects(Phase1CliTestCase):
    """Builds each stalled state from the published 0.16.1 project with a really stopped process."""

    def hive(self, *arguments: str, **environment: str) -> subprocess.CompletedProcess[str]:
        # Hive writes UTF-8 on every host; the default on Windows is the local code page.
        process = subprocess.run(
            [str(self.hive_binary), *arguments, "--output", "json"], cwd=self.work_root,
            check=False, encoding="utf-8", errors="replace", capture_output=True, timeout=60,
            env={**os.environ, "HIVE_FIRST_RUN_MIGRATION": "off", **environment})
        # 86 is the injected stop, which prints nothing. Anything else without JSON is a crash.
        if process.returncode != 86 and not process.stdout.lstrip().startswith("{"):
            self.fail(f"hive {arguments} exited {process.returncode} without a JSON result\n"
                      f"stdout: {process.stdout[-2000:]}\nstderr: {process.stderr[-2000:]}")
        return process

    def predecessor(self, name: str) -> Path:
        metadata = json.loads((PREDECESSOR / "manifest.json").read_bytes())
        archive = PREDECESSOR / metadata["archive"]
        self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(), metadata["sha256"])
        target = self.work_root / name
        with ZipFile(archive) as package:
            package.extractall(target)
        agents = target / "AGENTS.md"
        agents.write_bytes(agents.read_bytes() + USER_LINE)
        return target

    def interrupted(self, name: str) -> tuple[Path, dict]:
        """An upgrade stopped after half of its files; returns the project and its journal."""
        target = self.predecessor(name)
        return target, self.interrupt(target)

    def interrupt(self, target: Path) -> dict:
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
        return journal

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


class ProjectRepairConformance(StalledProjects):
    def repair(self, target: Path, *arguments: str) -> dict:
        process = self.hive("project", "repair", "--target", str(target),
                            "--user-root", str(self.work_root / "home"), *arguments)
        result = json.loads(process.stdout)
        Draft202012Validator(ACTION_RESULT_SCHEMA, format_checker=FormatChecker()).validate(result)
        self.assertEqual(process.returncode, result["exit_code"], process.stderr)
        return result

    def finish(self, target: Path, repair_id: str, files: list[dict]) -> dict:
        path = self.work_root / "decisions.json"
        path.write_text(json.dumps({"repair_id": repair_id, "files": files}), encoding="utf-8")
        return self.repair(target, "--finish", str(path))

    def material(self, target: Path, entry: dict, name: str) -> bytes:
        found = (target / entry[name]["file"]).read_bytes()
        self.assertEqual("sha256:" + hashlib.sha256(found).hexdigest(), entry[name]["digest"])
        return found

    def project_files(self, target: Path) -> dict:
        """The project without the material folder, which the first command writes."""
        return {path: entry for path, entry in snapshot_tree(target).items()
                if "project-repair" not in str(path)}

    def merge_all(self, target: Path, data: dict) -> list[dict]:
        """What the agent does: this Hive's text plus the line the user wrote."""
        files = []
        for entry in data["files"]:
            current = self.material(target, entry, "current")
            self.assertEqual(current, (target / entry["path"]).read_bytes())
            if entry["hive_markers"] or not current.endswith(USER_LINE):
                files.append({"path": entry["path"], "take": "incoming"})
                continue
            merged = self.material(target, entry, "incoming") + USER_LINE
            files.append({"path": entry["path"], "take": "merged",
                          "content": merged.decode("utf-8")})
        return files

    def assert_repaired(self, target: Path, result: dict) -> None:
        self.assertEqual((result["exit_code"], result["code"]), (0, "hive.project-repaired"), result)
        for path in result["data"]["kept_as_is"]:
            self.assertTrue((target / path).is_file(), path)
        moved = {entry["from"] for entry in result["data"]["moved_files"]}
        self.assertLessEqual(MOVED_SETTINGS, moved)
        for entry in result["data"]["moved_files"]:
            self.assertFalse((target / entry["from"]).exists(), entry)
            self.assertIn(entry["from"], (target / entry["to"]).read_text(encoding="utf-8"))
        self.assertTrue((target / ".hive/project.toml").is_file())
        self.assertTrue((target / ".hive/project.lock").is_file())
        self.assertFalse((target / JOURNAL).exists())
        self.assertFalse((target / ".hive/runtime/project-repair").exists())
        self.assertFalse([path for path in target.rglob(".hive-project-claim-*")])
        self.assertTrue((target / "AGENTS.md").read_bytes().endswith(USER_LINE))
        checked = json.loads(self.hive("project", "sync", "--check", "--target", str(target)).stdout)
        self.assertEqual((checked["exit_code"], checked["changed_paths"]), (0, []), checked)
        self.assertEqual(checked["code"], "hive.project-sync-checked", checked)

    def test_user_edit_is_merged_and_a_second_finish_changes_nothing(self) -> None:
        target, edited = self.user_edited()
        original = (target / edited).read_bytes()
        recover = json.loads(
            self.hive("project", "upgrade", "--target", str(target), "--recover").stdout)
        self.assertIn("hive project repair", recover["next_action"])
        needed = self.repair(target)
        self.assertEqual((needed["exit_code"], needed["code"]), (3, "hive.project-repair-needed"))
        data = needed["data"]
        self.assertEqual(data["reasons"], ["user-edited"])
        self.assertEqual([entry["path"] for entry in data["files"]], [edited])
        self.assertIsNotNone(data["files"][0]["before"])
        good = self.merge_all(target, data)
        done = self.finish(target, data["repair_id"], good)
        self.assert_repaired(target, done)
        self.assertEqual((target / edited).read_text(encoding="utf-8"), good[0]["content"])
        self.assertEqual((Path(done["data"]["backup"]) / edited).read_bytes(), original)
        again = self.finish(target, data["repair_id"], good)
        self.assertEqual((again["exit_code"], again["code"]), (0, "hive.project-repair-none"))

    def test_refused_decisions_name_every_problem_and_change_nothing(self) -> None:
        target, edited = self.user_edited("refused")
        before = self.project_files(target)
        data = self.repair(target)["data"]
        self.assertEqual(self.project_files(target), before)
        wrong = [
            ([{"path": "README.md", "take": "current"}], {"not-asked", "missing"}),
            ([{"path": edited, "take": "merged"}, {"path": edited, "take": "current"}],
             {"content-missing", "duplicate"}),
            ([{"path": edited, "take": "merged",
               "content": "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n"}],
             {"conflict-markers"}),
        ]
        for files, problems in wrong:
            refused = self.finish(target, data["repair_id"], files)
            self.assertEqual((refused["exit_code"], refused["code"]),
                             (3, "hive.project-repair-refused"), refused)
            self.assertEqual({entry["problem"] for entry in refused["data"]["problems"]}, problems)
        stale = self.finish(target, "sha256:" + "0" * 64, [])
        self.assertEqual(stale["data"]["problems"][0]["problem"], "stale-repair-id")
        self.assertEqual(self.project_files(target), before)

    def test_damaged_record_is_repaired_from_the_files(self) -> None:
        target = self.journal_damaged()
        edited = next(path for path in sorted((target / ".agents/skills").rglob("SKILL.md")))
        edited.write_bytes(edited.read_bytes() + USER_LINE)
        edited_path = edited.relative_to(target).as_posix()
        data = self.repair(target)["data"]
        self.assertEqual(data["reasons"], ["journal-damaged"])
        # Only what a person changed is asked, not every file the upgrade had written.
        self.assertEqual([entry["path"] for entry in data["files"]], [edited_path], data)
        done = self.finish(target, data["repair_id"], self.merge_all(target, data))
        self.assert_repaired(target, done)
        self.assertTrue(edited.read_bytes().endswith(USER_LINE))

    def test_removed_record_of_an_older_release_converts_without_a_repair(self) -> None:
        target = self.journal_removed()
        none = self.repair(target)
        self.assertEqual((none["exit_code"], none["code"]), (0, "hive.project-repair-none"), none)
        home = self.work_root / "home"
        (home / ".hive/config").mkdir(parents=True)
        (home / ".hive/config/projects.yml").write_text(json.dumps(
            {"schema_version": 1, "projects": [{"root": str(target)}]}), encoding="utf-8")
        first = self.hive("project", "list", "--user-root", str(home), HIVE_FIRST_RUN_MIGRATION="")
        self.assertTrue((target / ".hive/project.lock").is_file(), first.stderr)
        self.assertTrue((target / "AGENTS.md").read_bytes().endswith(USER_LINE))
        checked = json.loads(self.hive("project", "sync", "--check", "--target", str(target)).stdout)
        self.assertEqual(checked["code"], "hive.project-sync-checked", checked)

    def test_stopped_test_package_without_its_record_is_found_and_repaired(self) -> None:
        """OV170-350: only the settings layout and the Git history are left to tell what happened."""
        target = self.journal_removed("lost-record")
        home = self.work_root / "home"
        (home / ".hive/config").mkdir(parents=True, exist_ok=True)
        (home / ".hive/config/projects.yml").write_text(json.dumps(
            {"schema_version": 1, "projects": [{"root": str(target)}]}), encoding="utf-8")
        self.hive("project", "list", "--user-root", str(home), HIVE_FIRST_RUN_MIGRATION="")
        lock = target / ".hive/project.lock"

        def git(*arguments: str) -> None:
            subprocess.run(["git", "-C", str(target), "-c", "user.name=t", "-c", "core.autocrlf=false",
                            "-c", "user.email=t@example.invalid", *arguments], check=True,
                           capture_output=True)

        # An earlier test package wrote one more sentence into every directive.
        old = "\nOlder sentence.\n"
        lines = lock.read_text(encoding="utf-8").split("\n")
        [index] = [number for number, line in enumerate(lines)
                   if line.startswith('{"files":[{"content"') and '"ledger_digest"' in line]
        tail = lines[index][lines[index].rindex("}") + 1:]
        ledger = json.loads(lines[index][:len(lines[index]) - len(tail)])
        directives = [entry for entry in ledger["files"] if entry["kind"] == "directive"]
        for entry in directives:
            path = target / entry["path"]
            if path.read_bytes().replace(b"\r\n", b"\n").decode("utf-8") == entry["content"]:
                path.write_bytes((entry["content"] + old).encode("utf-8"))
            entry["content"] += old
            entry["content_digest"] = "sha256:" + hashlib.sha256(
                entry["content"].encode("utf-8")).hexdigest()

        def canonical(value: dict) -> str:
            return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)

        ledger["package_version"] = ledger["product_version"] + "-test.1"
        del ledger["ledger_digest"]
        ledger["ledger_digest"] = "sha256:" + hashlib.sha256(
            canonical(ledger).encode("utf-8")).hexdigest()
        lines[index] = canonical(ledger) + tail
        lock.write_bytes("\n".join(lines).encode("utf-8"))
        git("init", "-q")
        git("add", "-A")
        git("commit", "-q", "-m", "installed")

        upgrade = ("project", "upgrade", "--target", str(target), "--apply")
        stopped = self.hive(*upgrade, HIVE_PROJECT_UPGRADE_INTERRUPT_AFTER="3")
        self.assertEqual(stopped.returncode, 86, stopped.stdout + stopped.stderr)
        for folder in ("runtime", "backups"):
            shutil.rmtree(target / ".hive" / folder, ignore_errors=True)

        # Nothing is committed: the repair never waits for what the upgrade itself wrote.
        needed = self.repair(target)
        self.assertEqual(needed["code"], "hive.project-repair-needed", needed)
        self.assertEqual(needed["data"]["reasons"], ["half-applied"])
        self.assertEqual(needed["data"]["files"], [], "no text here is a person's")
        refused = json.loads(self.hive(*upgrade).stdout)
        self.assertNotEqual(refused["exit_code"], 0, refused)
        self.assertIn("hive project repair", refused["next_action"])
        self.assert_repaired(target, self.finish(target, needed["data"]["repair_id"], []))
        for entry in directives:
            self.assertNotIn(old.strip(), (target / entry["path"]).read_text(encoding="utf-8"))

    def test_an_edited_new_file_does_not_leave_the_others_old(self) -> None:
        """OV170-407: 0.16.1 never had this file; the repair called every old file the user's."""
        target, journal = self.interrupted("edited-new-file")
        edited = next(change["path"] for change in journal["changes"]
                      if change["before_digest"] is None and change["path"].endswith(".md")
                      and change["path"].startswith(".agents/skills/")
                      and digest(target / change["path"]) == change["after_digest"])
        (target / edited).write_bytes((target / edited).read_bytes() + USER_LINE)
        data = self.repair(target)["data"]
        self.assertEqual([entry["path"] for entry in data["files"]], [edited])
        done = self.finish(target, data["repair_id"], self.merge_all(target, data))
        self.assert_repaired(target, done)
        self.assertTrue((target / edited).read_bytes().endswith(USER_LINE))
        old = [change["path"] for change in journal["changes"]
               if change["path"] != edited and not change["path"].startswith(".hive/")
               and digest(target / change["path"]) != change["after_digest"]]
        self.assertEqual(old, [], "these files kept their 0.16.1 text")

    def git(self, target: Path, *arguments: str) -> None:
        subprocess.run(["git", "-C", str(target), "-c", "user.name=t", "-c", "core.autocrlf=false",
                        "-c", "user.email=t@example.invalid", *arguments], check=True,
                       capture_output=True)

    def test_a_text_the_upgrade_merged_is_no_uncommitted_change_of_the_user(self) -> None:
        """OV170-409: the line was committed before; the new Hive text beside it is Hive's."""
        target = self.predecessor("merged-by-hive")
        edited = ".agents/directives/00-project-harness.md"
        (target / edited).write_bytes((target / edited).read_bytes() + USER_LINE)
        self.git(target, "init", "-q")
        self.git(target, "add", "-A")
        self.git(target, "commit", "-q", "-m", "installed")
        committed = (target / edited).read_bytes()
        self.interrupt(target)
        merged = (target / edited).read_bytes()
        self.assertNotEqual(merged, committed, "the stopped upgrade merged this file")
        (target / JOURNAL).write_bytes(b"{broken")

        needed = self.repair(target)
        self.assertEqual(needed["code"], "hive.project-repair-needed", needed)
        self.assertEqual(needed["data"]["files"], [], "nothing is left to decide")
        done = self.finish(target, needed["data"]["repair_id"], [])
        self.assert_repaired(target, done)
        self.assertEqual((target / edited).read_bytes(), merged)

        # What the person really has not committed still makes the repair wait.
        other = self.predecessor("really-uncommitted")
        self.git(other, "init", "-q")
        self.git(other, "add", "-A")
        self.git(other, "commit", "-q", "-m", "installed")
        self.interrupt(other)
        (other / JOURNAL).write_bytes(b"{broken")
        (other / edited).write_bytes((other / edited).read_bytes() + USER_LINE)
        waits = self.repair(other)
        self.assertEqual(waits["code"], "hive.project-repair-waits", waits)
        self.assertEqual(waits["data"]["files"], [edited])

    @unittest.skipUnless(sys.platform == "win32", "only Windows keeps a folder in use")
    def test_a_shell_inside_the_material_folder_does_not_fail_the_repair(self) -> None:
        """OV170-415: the agent reads the material from inside its folder."""
        target, edited = self.user_edited("inside")
        needed = self.repair(target)
        good = self.merge_all(target, needed["data"])
        folder = target / needed["data"]["materials"]
        shell = subprocess.Popen([sys.executable, "-c", "input()"], cwd=folder,
                                 stdin=subprocess.PIPE)
        try:
            done = self.finish(target, needed["data"]["repair_id"], good)
            self.assertEqual((done["exit_code"], done["code"]), (0, "hive.project-repaired"), done)
            self.assertIn(".hive/runtime/project-repair", done["message"])
            self.assertIn(".hive/project.lock", done["changed_paths"])
            self.assertEqual((target / edited).read_text(encoding="utf-8"), good[0]["content"])
            self.assertTrue(folder.is_dir())
        finally:
            shell.communicate(b"\n")
        self.assertEqual(self.repair(target)["code"], "hive.project-repair-none")
        self.assertFalse((target / ".hive/runtime/project-repair").exists())

    def test_the_notice_names_the_repair_until_it_is_done(self) -> None:
        """OV170-306: doctor and a session start tell the agent the command, then stop."""
        target, edited = self.user_edited("noticed")
        home = self.work_root / "home"
        home.mkdir(exist_ok=True)
        environment = {**os.environ, "HOME": str(home), "USERPROFILE": str(home),
                       "HIVE_FIRST_RUN_MIGRATION": "off"}

        def run(*arguments: str) -> str:
            process = subprocess.run([str(self.hive_binary), *arguments], cwd=target, check=False,
                                     capture_output=True, encoding="utf-8", timeout=60, env=environment,
                                     input=json.dumps({"cwd": str(target)}))
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            return process.stdout

        def session_start() -> str:
            shown = run("project", "sync", "--hook", "claude", "--stdin-json")
            return json.loads(shown)["hookSpecificOutput"]["additionalContext"] if shown.strip() else ""

        for _ in range(2):
            notice = session_start()
            self.assertIn("hive project repair --target", notice)
            self.assertIn("--output json", notice)
        found = json.loads(run("doctor", "--output", "json"))
        self.assertEqual(found["code"], "hive.project-repair-needed")
        [stalled] = found["data"]["stalled_projects"]
        self.assertEqual(stalled["reason"], "user-edited")
        self.assertIn(edited, stalled["files"])
        # OV170-409: an agent that reads the text form gets the command too.
        text = run("doctor")
        self.assertIn("hive project repair --target", text)
        self.assertIn(str(target), text)

        needed = self.repair(target)
        done = self.finish(target, needed["data"]["repair_id"], self.merge_all(target, needed["data"]))
        self.assertEqual(done["code"], "hive.project-repaired", done)
        self.assertNotIn("hive project repair", session_start())
        after = json.loads(run("doctor", "--output", "json"))
        self.assertEqual(after["data"]["stalled_projects"], [])
