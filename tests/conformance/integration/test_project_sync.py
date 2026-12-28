"""Project sync from the global Hive: range, forward-only, lock and no-touch rules (OV170-029–032)."""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
import tomllib
from pathlib import Path
from zipfile import ZipFile

from jsonschema import Draft202012Validator, FormatChecker

from tests.conformance.support.harness import (
    ACTION_RESULT_SCHEMA,
    Phase1CliTestCase,
    REPOSITORY_ROOT,
    snapshot_tree,
)

PRODUCT_VERSION = tomllib.loads(
    (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8")
)["workspace"]["package"]["version"]
PREDECESSOR = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.16.1/public-stable"
GIT_ENV = {"GIT_AUTHOR_NAME": "Fixture", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
           "GIT_COMMITTER_NAME": "Fixture", "GIT_COMMITTER_EMAIL": "fixture@example.invalid"}


class ProjectSyncConformance(Phase1CliTestCase):
    def run_hive(self, *arguments: str, machine: bool = True) -> subprocess.CompletedProcess[str]:
        command = [str(self.hive_binary), *arguments]
        if machine:
            command += ["--output", "json"]
        return subprocess.run(command, cwd=self.work_root, check=False, text=True,
                              capture_output=True, env={**os.environ, "HIVE_PROJECT_SYNC": ""})

    def sync(self, target: Path, *flags: str) -> tuple[int, dict]:
        process = self.run_hive("project", "sync", "--target", str(target), *flags)
        result = json.loads(process.stdout)
        Draft202012Validator(ACTION_RESULT_SCHEMA, format_checker=FormatChecker()).validate(result)
        self.assertEqual(process.returncode, result["exit_code"], process.stderr)
        return process.returncode, result

    def git(self, target: Path, *arguments: str) -> str:
        return subprocess.run(["git", *arguments], cwd=target, check=True, text=True,
                              capture_output=True, env={**os.environ, **GIT_ENV}).stdout

    def predecessor(self, name: str) -> Path:
        metadata = json.loads((PREDECESSOR / "manifest.json").read_bytes())
        archive = PREDECESSOR / metadata["archive"]
        self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(), metadata["sha256"])
        target = self.work_root / name
        with ZipFile(archive) as package:
            package.extractall(target)
        self.git(target, "init", "--quiet", "--initial-branch=main")
        self.commit(target, "fixture")
        return target

    def commit(self, target: Path, message: str) -> None:
        self.git(target, "add", "-A")
        self.git(target, "commit", "--quiet", "--allow-empty", "-m", message)

    def accept_range(self, target: Path, value: str) -> None:
        (target / ".hive/project.toml").write_text(
            f'schema_version = 1\n\n[hive]\nrange = "{value}"\n', encoding="utf-8")
        self.commit(target, f"range {value}")

    def test_public_0161_roster_gods_table_reads_then_sync_renames_it(self) -> None:
        """OV170-072: a 0.16.1 project roster keeps `[gods]` until sync may write, then renames it."""
        target = self.predecessor("roster-gods")
        roster = target / ".hive/roster.toml"
        old = b"# team choice\r\n[gods]\r\nathena = \"hive-independent-judge\"\r\n"
        roster.write_bytes(old)
        self.commit(target, "team roster")
        user = self.work_root / "user-root"
        shown = self.run_hive("roster", "--target", str(target), "--user-root", str(user))
        self.assertEqual(shown.returncode, 0, shown.stderr)
        value = json.loads(shown.stdout)
        self.assertEqual(value["roster"]["sub_functions"]["athena"], "hive-independent-judge")
        self.assertNotIn("gods", value["roster"])
        self.assertTrue(any("[gods]" in notice for notice in value["notices"]), value["notices"])

        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-sync-out-of-range"))
        self.assertEqual(roster.read_bytes(), old, "outside the range the roster stays")

        self.accept_range(target, "0.17")
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-synced"), result)
        self.assertIn(".hive/roster.toml", result["changed_paths"])
        self.assertEqual(result["data"]["renamed_settings"], [{
            "path": ".hive/roster.toml", "from": "[gods]", "to": "[sub_functions]", "status": "renamed"}])
        self.assertEqual(roster.read_bytes(), old.replace(b"[gods]", b"[sub_functions]"))
        self.assertFalse((target / ".hive/backups/project-store").exists())
        shown = json.loads(self.run_hive("roster", "--target", str(target), "--user-root", str(user)).stdout)
        self.assertEqual(shown["roster"]["sub_functions"]["athena"], "hive-independent-judge")
        self.assertFalse(any("[gods]" in notice for notice in shown["notices"]), shown["notices"])
        self.commit(target, "sync")
        code, again = self.sync(target)
        self.assertEqual((code, again["code"], again["data"]["renamed_settings"]),
                         (0, "hive.project-sync-current", []))

    def test_out_of_range_then_upgrade_records_lock_and_check_detects_drift(self) -> None:
        target = self.predecessor("ranged")
        before = snapshot_tree(target)
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-sync-out-of-range"))
        self.assertEqual(result["data"]["range"], "0.16")
        # OV170-052: a pre-0.17.0 project is pointed at the guide part that moves one project.
        self.assertEqual(result["data"]["migration_guide"]["section"], "4.3")
        self.assertEqual(result["data"]["migration_guide"]["command"],
                         "hive migration guide")
        self.assertIn("`hive migration guide` section 4.3", result["message"])
        self.assertEqual(snapshot_tree(target), before, "outside the range nothing changes")

        self.accept_range(target, "0.17")
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-synced"), result)
        self.assertEqual((result["data"]["from_version"], result["data"]["to_version"]),
                         ("0.16.1", PRODUCT_VERSION))
        self.assertEqual(result["actor"], "Eileithyia")
        self.assertIn(".hive/project.lock", result["changed_paths"])
        self.assertEqual(len(result["items"]), len(result["changed_paths"]))
        self.assertTrue(result["notice"].startswith(
            f"Eileithyia called · project Hive 0.16.1 → {PRODUCT_VERSION}, files: "))
        lock = tomllib.loads((target / ".hive/project.lock").read_text(encoding="utf-8"))
        self.assertEqual((lock["hive_version"], lock["range"]), (PRODUCT_VERSION, "0.17"))
        # OV170-036: old settings files moved into project.toml/project.lock byte for byte.
        stored = {entry["path"]: entry["content"] for entry in lock["stored"]}
        self.assertFalse((target / ".hive/config/project-base.json").exists())
        base = json.loads(stored[".hive/config/project-base.json"])
        self.assertEqual(lock["base_ledger_digest"], base["ledger_digest"])
        moved = result["data"]["moved_settings"]
        self.assertIn(".hive/config/approved-skills.yml", moved)
        self.assertTrue(all(not (target / path).exists() for path in moved))
        self.assertTrue((target / ".hive/setup-answers.yml").is_file(), "Copier's answers file stays")
        sections = tomllib.loads((target / ".hive/project.toml").read_text(encoding="utf-8"))["sections"]
        self.assertEqual(sections["skills"]["protection"], "user-consent-protected")
        self.assertIn("content", sections["skills"])
        self.assertNotIn("content", sections["setup"])
        self.assertEqual([entry["path"] for entry in lock["files"]],
                         [entry["path"] for entry in base["files"]])
        self.assertEqual(self.run_hive("project", "upgrade", "--target", str(target),
                                       "--validate").returncode, 0)
        self.assertEqual(self.sync(target, "--check")[0], 0)
        self.commit(target, "sync")

        code, again = self.sync(target)
        self.assertEqual((code, again["code"], again["changed_paths"]),
                         (0, "hive.project-sync-current", []))

        lock_path = target / ".hive/project.lock"
        good = lock_path.read_text(encoding="utf-8")
        header = f'base_ledger_digest = "{base["ledger_digest"]}"'
        self.assertIn(header, good)
        lock_path.write_text(good.replace(header, f'base_ledger_digest = "sha256:{"0" * 64}"'),
                             encoding="utf-8")
        code, drift = self.sync(target, "--check")
        self.assertEqual(code, 5)
        self.assertIn("different commits", drift["message"])
        lock_path.write_text("<<<<<<< ours\n" + good + "=======\n" + good + ">>>>>>> theirs\n",
                             encoding="utf-8")
        code, conflicted = self.sync(target, "--check")
        self.assertEqual(code, 5)
        self.assertIn("conflict markers", conflicted["message"])
        self.assertIn("<<<<<<<", lock_path.read_text(encoding="utf-8"), "check never writes")
        self.git(target, "add", "-A")
        self.git(target, "commit", "--quiet", "-m", "conflicted lock")
        code, recomputed = self.sync(target)
        self.assertEqual(code, 0, recomputed)
        self.assertTrue(recomputed["data"]["lock_recomputed"])
        self.assertEqual(lock_path.read_text(encoding="utf-8"), good)
        self.assertEqual(self.sync(target, "--check")[0], 0)

        # A moved project.toml holds answers and approvals: deleting it is refused, not refilled.
        (target / ".hive/project.toml").unlink()
        self.commit(target, "settings removed")
        before = snapshot_tree(target)
        code, removed = self.sync(target)
        self.assertNotEqual(code, 0)
        self.assertIn(".hive/project.toml is missing", removed["message"])
        self.assertIn("restore .hive/project.toml from Git", removed["next_action"])
        self.assertEqual(snapshot_tree(target), before)
        self.git(target, "revert", "--no-edit", "HEAD")
        code, restored = self.sync(target)
        self.assertEqual((code, restored["code"]), (0, "hive.project-sync-current"), restored)
        settings = tomllib.loads((target / ".hive/project.toml").read_text(encoding="utf-8"))
        self.assertEqual(settings["hive"]["range"], ".".join(PRODUCT_VERSION.split(".")[:2]))
        self.assertEqual(settings["sections"]["hooks"]["protection"], "user-consent-protected")
        for name, document in (("project-settings", settings),
                               ("project-lock", tomllib.loads(lock_path.read_text(encoding="utf-8")))):
            schema = json.loads((REPOSITORY_ROOT / f"schemas/{name}.schema.json").read_text(encoding="utf-8"))
            Draft202012Validator(schema, format_checker=FormatChecker()).validate(document)

    def test_crlf_checkout_syncs_like_an_lf_checkout(self) -> None:
        """OV170-084: a `core.autocrlf=true` clone of a 0.16.1 project syncs to the same text."""
        source = self.predecessor("crlf-source")
        self.accept_range(source, "0.17")

        def clone(name: str, autocrlf: str) -> Path:
            target = self.work_root / name
            subprocess.run(["git", "clone", "--quiet", "-c", f"core.autocrlf={autocrlf}",
                            str(source), str(target)], check=True, capture_output=True,
                           env={**os.environ, **GIT_ENV})
            return target

        def text_tree(root: Path) -> dict[str, bytes]:
            return {path.relative_to(root).as_posix(): path.read_bytes().replace(b"\r\n", b"\n")
                    for path in sorted(root.rglob("*"))
                    if path.is_file() and path.relative_to(root).parts[:1] != (".git",)
                    and path.relative_to(root).parts[:2] != (".hive", "backups")}

        lf = clone("lf", "false")
        crlf = clone("crlf", "true")
        provider = (crlf / ".hive/config/skill-providers.json").read_bytes()
        self.assertTrue(provider.endswith(b"\r\n"), "the clone checks records out with CRLF")
        for target in (lf, crlf):
            code, result = self.sync(target)
            self.assertEqual((code, result["code"]), (0, "hive.project-synced"), result)
        self.assertEqual(text_tree(crlf), text_tree(lf))

        self.commit(crlf, "sync")
        code, again = self.sync(crlf)
        self.assertEqual((code, again["code"], again["changed_paths"]),
                         (0, "hive.project-sync-current", []))
        self.assertEqual(self.git(crlf, "status", "--porcelain"), "")

    def test_a_crlf_clone_can_be_set_up_again(self) -> None:
        """OV170-409: setup read the CRLF line ends of `core.autocrlf=true` as changed Skills."""
        for host, capabilities in (("codex", "capabilities-codex-host-native.json"),
                                   ("claude", "capabilities-claude-host-native.json"),
                                   ("antigravity", "capabilities-antigravity-absent.json")):
            with self.subTest(host=host):
                answers = self.work_root / f"{host}.yml"
                fixture = REPOSITORY_ROOT / "tests/fixtures/setup/answers-no-role-no-hook.yml"
                answers.write_text(fixture.read_text(encoding="utf-8").replace(
                    "primary_host: codex", f"primary_host: {host}"), encoding="utf-8")
                source = self.work_root / f"source-{host}"
                source.mkdir()
                process, result = self.invoke_setup(source, answers=answers, capabilities=capabilities)
                self.assertEqual(process.returncode, 0, result)
                skills = ".claude/skills" if host == "claude" else ".agents/skills"
                skill = f"{skills}/prompt-refine/SKILL.md"
                self.git(source, "init", "--quiet", "--initial-branch=main")
                self.commit(source, "installed")
                target = self.work_root / f"clone-{host}"
                subprocess.run(["git", "clone", "--quiet", "-c", "core.autocrlf=true",
                                str(source), str(target)], check=True, capture_output=True,
                               env={**os.environ, **GIT_ENV})
                self.assertIn(b"\r\n", (target / skill).read_bytes())
                process, result = self.invoke_setup(target, answers=answers, capabilities=capabilities)
                self.assertEqual((process.returncode, result["code"]),
                                 (0, "hive.setup-complete"), result)
                self.assertEqual((target / skill).read_bytes().replace(b"\r\n", b"\n"),
                                 (source / skill).read_bytes())

    def test_an_edited_skill_never_stops_a_later_setup(self) -> None:
        """OV170-410: the record of the kept edit stopped every setup that changed a setting."""
        for host, capabilities in (("codex", "capabilities-codex-host-native.json"),
                                   ("claude", "capabilities-claude-host-native.json"),
                                   ("antigravity", "capabilities-antigravity-absent.json")):
            with self.subTest(host=host):
                answers = self.work_root / f"{host}.yml"
                fixture = REPOSITORY_ROOT / "tests/fixtures/setup/answers-no-role-no-hook.yml"
                answers.write_text(fixture.read_text(encoding="utf-8").replace(
                    "primary_host: codex", f"primary_host: {host}"), encoding="utf-8")
                target = self.work_root / f"edited-{host}"
                target.mkdir()
                process, result = self.invoke_setup(target, answers=answers, capabilities=capabilities)
                self.assertEqual(process.returncode, 0, result)
                skills = ".claude/skills" if host == "claude" else ".agents/skills"
                skill = target / skills / "prompt-refine/SKILL.md"
                mine = skill.read_bytes() + b"\nMy own step.\n"
                skill.write_bytes(mine)
                renamed = self.work_root / f"{host}-renamed.yml"
                renamed.write_text(answers.read_text(encoding="utf-8").replace(
                    "project_name: ", "project_name: renamed-"), encoding="utf-8")
                for chosen in (answers, renamed, answers):
                    process, result = self.invoke_setup(target, answers=chosen, capabilities=capabilities)
                    self.assertEqual((process.returncode, result["code"]),
                                     (0, "hive.setup-complete"), result)
                    self.assertEqual(skill.read_bytes(), mine)
                process, result = self.invoke_setup(
                    target, answers=answers, capabilities=capabilities, mode="--validate")
                self.assertEqual(process.returncode, 0, result)

    def minimal_predecessor(self, name: str) -> Path:
        """What 0.16.1 set up when the host plugin provided the Skills: a few files, no copies."""
        target = self.predecessor(name)
        answers = target / ".hive/setup-answers.yml"
        text = answers.read_text(encoding="utf-8")
        self.assertNotIn("compact_layout: true", text)
        answers.write_text("".join(line for line in text.splitlines(keepends=True)
                                   if not line.startswith("compact_layout:"))
                           + "compact_layout: true\n", encoding="utf-8")
        for path in ("role-seeds.yml", "knowledge-scope.yml", "approved-skills.yml"):
            (target / ".hive/config" / path).unlink()
        gone = {"CLAUDE.md", "GEMINI.md", ".prettierignore"}
        for path in gone:
            (target / path).unlink()
        base = target / ".hive/config/project-base.json"
        ledger = json.loads(base.read_bytes())
        ledger["files"] = [entry for entry in ledger["files"] if entry["path"] not in gone]
        del ledger["ledger_digest"]

        def canonical(value: dict) -> bytes:
            return json.dumps(value, sort_keys=True, separators=(",", ":"),
                              ensure_ascii=False).encode("utf-8")

        ledger["ledger_digest"] = "sha256:" + hashlib.sha256(canonical(ledger)).hexdigest()
        base.write_bytes(canonical(ledger) + b"\n")
        self.commit(target, "minimal")
        return target

    def test_an_unregistered_minimal_0161_project_moves_forward(self) -> None:
        """OV170-409: a fresh clone has no approved-skills.yml, because nothing was approved."""
        target = self.minimal_predecessor("minimal-sync")
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-sync-out-of-range"), result)
        self.accept_range(target, "0.17")
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-synced"), result)
        self.commit(target, "sync")
        self.assertEqual(self.sync(target, "--check")[1]["code"], "hive.project-sync-checked")

        target = self.minimal_predecessor("minimal-upgrade")
        process = self.run_hive("project", "upgrade", "--target", str(target), "--apply")
        self.assertEqual(json.loads(process.stdout)["code"], "hive.project-upgrade-complete",
                         process.stdout)

    def test_a_skill_of_the_user_where_hive_adds_one_stays(self) -> None:
        """OV170-408: a sync names the review; the first run converts and keeps the user's file."""
        target = self.predecessor("occupied")
        new = target / ".agents/skills/wrap-up/SKILL.md"
        self.assertFalse(new.exists())
        new.parent.mkdir(parents=True)
        mine = b"---\nname: wrap-up\ndescription: our own\n---\nOur steps.\n"
        new.write_bytes(mine)
        self.accept_range(target, "0.17")
        before = snapshot_tree(target)
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (3, "hive.update-conflict"), result)
        self.assertIn("--skill-merge-inputs wrap-up", result["next_action"])
        self.assertEqual(snapshot_tree(target), before)

        home = self.work_root / "home"
        (home / ".hive/config").mkdir(parents=True)
        (home / ".hive/config/projects.yml").write_text(json.dumps(
            {"schema_version": 1, "projects": [{"root": str(target)}]}), encoding="utf-8")
        self.run_hive("project", "list", "--user-root", str(home))
        self.assertTrue((target / ".hive/project.lock").is_file())
        self.assertEqual(new.read_bytes(), mine)
        self.commit(target, "converted")
        self.assertEqual(self.sync(target, "--check")[1]["code"], "hive.project-sync-checked")

    def test_older_global_hive_never_rewrites_a_newer_project(self) -> None:
        target = self.predecessor("forward-only")
        self.accept_range(target, "0.17")
        self.assertEqual(self.sync(target)[1]["code"], "hive.project-synced")
        lock_path = target / ".hive/project.lock"
        lock_path.write_text(lock_path.read_text(encoding="utf-8").replace(
            f'hive_version = "{PRODUCT_VERSION}"', 'hive_version = "0.17.99"'), encoding="utf-8")
        self.commit(target, "teammate on a newer Hive")
        before = snapshot_tree(target)
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-sync-older-hive"))
        self.assertEqual(result["data"]["from_version"], "0.17.99")
        self.assertEqual(snapshot_tree(target), before)

    def test_sync_waits_during_merge_and_with_uncommitted_hive_edits(self) -> None:
        target = self.predecessor("waiting")
        self.accept_range(target, "0.17")
        merge_head = target / ".git/MERGE_HEAD"
        merge_head.write_text(self.git(target, "rev-parse", "HEAD"), encoding="utf-8")
        before = snapshot_tree(target)
        code, result = self.sync(target)
        self.assertEqual((code, result["code"], result["data"]["reason"]),
                         (0, "hive.project-sync-skipped", "rebase-or-merge"))
        self.assertEqual(snapshot_tree(target), before)
        merge_head.unlink()
        agents = target / "AGENTS.md"
        agents.write_text(agents.read_text(encoding="utf-8") + "\nLocal note.\n", encoding="utf-8")
        before = snapshot_tree(target)
        code, result = self.sync(target)
        self.assertEqual((result["code"], result["data"]["reason"]),
                         ("hive.project-sync-skipped", "uncommitted-hive-changes"))
        self.assertEqual(snapshot_tree(target), before)

    def test_a_deleted_hive_file_stays_deleted_and_every_command_agrees(self) -> None:
        """OV170-364: `--check` accepts what the sync accepted, and a real failure names its remedy."""
        target = self.predecessor("deleted")
        self.accept_range(target, "0.17")
        directive = ".agents/directives/02-project-upgrade.md"
        (target / directive).unlink()
        self.commit(target, "directive removed")
        code, synced = self.sync(target)
        self.assertEqual((code, synced["code"]), (0, "hive.project-synced"), synced)
        self.commit(target, "sync")
        code, current = self.sync(target)
        self.assertEqual((code, current["code"]), (0, "hive.project-sync-current"), current)
        code, checked = self.sync(target, "--check")
        self.assertEqual((code, checked["code"]), (0, "hive.project-sync-checked"), checked)
        self.assertEqual(checked["data"]["deleted_files"], [directive])
        self.assertEqual(synced["data"]["deleted_files"], [directive])
        self.assertEqual(current["data"]["deleted_files"], [directive])
        self.assertIn(directive, checked["message"])
        validated = self.run_hive("project", "upgrade", "--target", str(target), "--validate")
        self.assertEqual(validated.returncode, 0, validated.stdout)
        self.assertEqual(json.loads(validated.stdout)["data"]["deleted_files"], [directive])
        doctor = subprocess.run([str(self.hive_binary), "doctor", "--output", "json"], cwd=target,
                                check=True, text=True, capture_output=True)
        report = json.loads(doctor.stdout)
        self.assertEqual(report["data"]["deleted_project_files"], [directive])
        self.assertEqual(report["data"]["stalled_projects"], [])
        self.assertFalse((target / directive).exists())

        edited = target / ".agents/directives/03-session-coordination.md"
        edited.write_text(edited.read_text(encoding="utf-8") + "\nOur rule.\n", encoding="utf-8")
        self.commit(target, "local rule")
        code, failed = self.sync(target, "--check")
        self.assertEqual(code, 5)
        self.assertIn("03-session-coordination.md", failed["message"])
        self.assertIn("hive project sync --target", failed["next_action"])
        code, recorded = self.sync(target)
        self.assertEqual(code, 0, recorded)
        self.assertNotIn("project-overrides.json", recorded["message"])
        self.assertTrue(all((target / path).exists() for path in recorded["changed_paths"]))
        self.assertEqual(self.sync(target, "--check")[0], 0)

    def test_overlapping_user_edit_is_left_for_review(self) -> None:
        target = self.predecessor("overlap")
        self.accept_range(target, "0.17")
        process = self.run_hive("project", "upgrade", "--target", str(target), "--dry-run")
        preview = json.loads(process.stdout)
        self.assertEqual(process.returncode, 0, preview)
        changed = next(report["path"] for report in preview["data"]["reports"]
                       if report["disposition"] == "incoming-replace"
                       and report["path"].endswith(".md") and "/skills/" in report["path"])
        path = target / changed
        path.write_text("\n".join("local rule" for _ in path.read_text(encoding="utf-8").splitlines()) + "\n",
                        encoding="utf-8")
        self.commit(target, "local rewrite")
        before = snapshot_tree(target)
        code, result = self.sync(target)
        self.assertEqual((code, result["code"]), (0, "hive.project-sync-needs-review"), result)
        self.assertIn(changed, result["data"]["conflicts"])
        self.assertIn("--dry-run", result["next_action"])
        self.assertEqual(snapshot_tree(target), before)

    def test_folder_without_hive_is_never_written_prompted_or_offered_setup(self) -> None:
        plain = self.work_root / "plain"
        plain.mkdir()
        (plain / "README.md").write_text("team project\n", encoding="utf-8")
        removed = self.predecessor("removed-hive")
        subprocess.run(["rm", "-rf", str(removed / ".hive")], check=True)
        for folder in (plain, removed):
            before = snapshot_tree(folder)
            hook = subprocess.run([str(self.hive_binary), "project", "sync", "--hook", "claude",
                                   "--stdin-json"], cwd=self.work_root, check=False, text=True,
                                  capture_output=True, input=json.dumps({"cwd": str(folder)}))
            self.assertEqual((hook.returncode, hook.stdout), (0, ""))
            code, result = self.sync(folder)
            self.assertEqual((code, result["code"], result["changed_paths"]),
                             (0, "hive.project-sync-no-hive", []))
            for offer in ("setup", "install", "설치"):
                self.assertNotIn(offer, result["message"])
            self.assertEqual(snapshot_tree(folder), before)
            self.assertFalse((folder / ".hive").exists())

    def test_claude_hook_prints_one_line_and_can_be_turned_off(self) -> None:
        target = self.predecessor("hooked")
        self.accept_range(target, "0.17")
        off = subprocess.run([str(self.hive_binary), "project", "sync", "--hook", "claude",
                              "--target", str(target)], check=False, text=True, capture_output=True,
                             env={**os.environ, "HIVE_PROJECT_SYNC": "off"})
        self.assertEqual((off.returncode, off.stdout), (0, ""))
        self.assertFalse((target / ".hive/project.lock").exists())
        hook = subprocess.run([str(self.hive_binary), "project", "sync", "--hook", "claude",
                               "--target", str(target)], check=False, text=True, capture_output=True,
                              env={**os.environ, "HIVE_PROJECT_SYNC": ""})
        self.assertEqual(hook.returncode, 0, hook.stderr)
        payload = json.loads(hook.stdout)
        line = payload["systemMessage"]
        self.assertEqual(payload["hookSpecificOutput"],
                         {"hookEventName": "SessionStart", "additionalContext": line})
        self.assertNotIn("\n", line)
        self.assertIn("Eileithyia", line)
        self.assertIn(f"0.16.1 → {PRODUCT_VERSION}", line)
        self.assertEqual(self.git(target, "log", "--format=%s", "-1").strip(), "range 0.17",
                         "sync never commits")

    def test_antigravity_hook_prints_inject_steps_and_empty_json_without_hive(self) -> None:
        plain = self.work_root / "plain-ag"
        plain.mkdir()
        plain_hook = subprocess.run(
            [str(self.hive_binary), "project", "sync", "--hook", "antigravity", "--stdin-json"],
            cwd=self.work_root,
            check=False,
            text=True,
            capture_output=True,
            input=json.dumps({"workspacePaths": [str(plain)]}),
        )
        self.assertEqual((plain_hook.returncode, json.loads(plain_hook.stdout)), (0, {}))
        self.assertFalse((plain / ".hive").exists())

        target = self.predecessor("hooked-ag")
        self.accept_range(target, "0.17")
        off = subprocess.run(
            [str(self.hive_binary), "project", "sync", "--hook", "antigravity", "--target", str(target)],
            check=False,
            text=True,
            capture_output=True,
            env={**os.environ, "HIVE_PROJECT_SYNC": "off"},
        )
        self.assertEqual((off.returncode, json.loads(off.stdout)), (0, {}))
        self.assertFalse((target / ".hive/project.lock").exists())

        hook = subprocess.run(
            [str(self.hive_binary), "project", "sync", "--hook", "antigravity", "--stdin-json"],
            cwd=self.work_root,
            check=False,
            text=True,
            capture_output=True,
            input=json.dumps({"workspacePaths": [str(target)]}),
            env={**os.environ, "HIVE_PROJECT_SYNC": ""},
        )
        self.assertEqual(hook.returncode, 0, hook.stderr)
        payload = json.loads(hook.stdout)
        line = payload["injectSteps"][0]["systemMessage"]["systemMessage"]
        self.assertNotIn("\n", line)
        self.assertIn("Eileithyia", line)
        self.assertIn(f"0.16.1 → {PRODUCT_VERSION}", line)

    def hook(self, folder: Path) -> str:
        process = subprocess.run([str(self.hive_binary), "project", "sync", "--hook", "codex",
                                  "--target", str(folder)], check=False, text=True,
                                 capture_output=True, env={**os.environ, "HIVE_PROJECT_SYNC": ""})
        self.assertEqual(process.returncode, 0, process.stderr)
        if not process.stdout.strip():
            return ""
        # OV170-080: Codex shows `systemMessage` to the user; plain text only reached the model.
        payload = json.loads(process.stdout)
        line = payload["systemMessage"]
        self.assertEqual(payload["hookSpecificOutput"],
                         {"hookEventName": "SessionStart", "additionalContext": line})
        return line

    def test_session_start_reports_failures_once_and_finds_the_project_from_a_subfolder(self) -> None:
        """OV170-039 and OV170-044: failures are no longer silent, and repeats stay quiet."""
        target = self.predecessor("noticed")
        missing = self.hook(target)
        self.assertIn("schema_version = 1", missing)
        self.assertIn('range = "0.17"', missing)
        self.assertNotIn("\n", missing)
        self.assertEqual(self.hook(target), "", "the same version pair is shown once")

        (target / ".hive/project.toml").write_text('[hive]\nrange = "0.17"\n', encoding="utf-8")
        self.commit(target, "settings without schema_version")
        invalid = self.hook(target)
        self.assertIn("schema_version is missing", invalid)
        self.assertEqual(self.hook(target), "")

        (target / ".hive/project.toml").write_text(
            'schema_version = 1\n\n[hive]\nrange = "0.17"\n\n[later]\nkey = "kept"\n', encoding="utf-8")
        self.commit(target, "settings with a later section")
        journal = target / ".hive/runtime/project-upgrade-journal.json"
        journal.parent.mkdir(parents=True, exist_ok=True)
        journal.write_text("{}\n", encoding="utf-8")
        # OV170-306: a stopped upgrade is named at every start until an agent repairs it, with
        # the repair command instead of `--recover`, which cannot finish it.
        for _ in range(2):
            stopped = self.hook(target)
            self.assertIn("hive project repair --target", stopped)
            self.assertIn("--output json", stopped)
            self.assertNotIn("--recover", stopped)
        journal.unlink()

        subfolder = target / "src" / "deep"
        subfolder.mkdir(parents=True)
        line = self.hook(subfolder)
        self.assertIn("Eileithyia", line)
        self.assertIn(f"0.16.1 → {PRODUCT_VERSION}", line)
        self.assertTrue((target / ".hive/project.lock").is_file())
        self.assertFalse((subfolder / ".hive").exists())
        code, newer = self.sync(target)
        self.assertEqual(newer["code"], "hive.project-sync-skipped", "the new lock is not committed yet")
        self.commit(target, "sync")
        (target / ".hive/project.toml").write_text(
            'schema_version = 2\n\n[hive]\nrange = "0.17"\n', encoding="utf-8")
        self.commit(target, "newer settings")
        code, newer = self.sync(target)
        self.assertEqual(code, 2)
        self.assertIn("newer Hive", newer["message"])
