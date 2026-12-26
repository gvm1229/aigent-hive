"""Update input contracts reject missing consent before any installation work."""
from __future__ import annotations

import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import unittest

from jsonschema import Draft202012Validator
from tests.conformance.support.harness import ACTION_RESULT_SCHEMA, Phase1CliTestCase, REPOSITORY_ROOT, read_yaml, snapshot_tree


class UpdateInteractionConformance(Phase1CliTestCase):
    def invoke(self, *flags: str, machine: bool = True) -> tuple[subprocess.CompletedProcess, dict | None]:
        root = self.work_root / "untouched-user"
        root.mkdir(exist_ok=True)
        process = subprocess.run(
            [str(self.hive_binary), "update", *flags, "--user-root", str(root),
             *(["--output", "json"] if machine else [])],
            input="yes\nyes\nyes\n", capture_output=True, text=True, encoding="utf-8",
            timeout=10, env={**os.environ, "PATH": str(self.work_root / "no-external-tools")},
        )
        self.assertEqual(list(root.iterdir()), [])
        if machine:
            result = json.loads(process.stdout)
            Draft202012Validator(ACTION_RESULT_SCHEMA).validate(result)
            self.assertEqual(process.returncode, result["exit_code"])
            self.assertEqual(result["changed_paths"], [])
            return process, result
        self.assertTrue(process.stdout.strip())
        self.assertFalse(process.stdout.lstrip().startswith("{"))
        self.assertIn("Next:", process.stdout)
        return process, None

    def test_json_and_noninteractive_do_not_take_pipe_input_as_update_consent(self) -> None:
        for flags in [(), ("--non-interactive",)]:
            with self.subTest(flags=flags):
                _, result = self.invoke(*flags)
                self.assertEqual(result["code"], "hive.update-needs-input")
                self.assertEqual(result["status"], "needs-input")

    def test_explicit_terminal_without_a_terminal_never_applies(self) -> None:
        process, _ = self.invoke("--confirm", "--interactive", machine=False)
        self.assertEqual(process.returncode, 2)
        self.assertIn("usable terminal", process.stdout)

    def test_conflicting_and_duplicate_options_fail_before_mutation(self) -> None:
        for flags in [
            ("--interactive",),
            ("--confirm", "--interactive", "--non-interactive"),
            ("--non-interactive", "--non-interactive"),
            ("--output", "json"),
        ]:
            with self.subTest(flags=flags):
                _, result = self.invoke(*flags)
                self.assertEqual(result["status"], "error")
                self.assertEqual(result["exit_code"], 2)

    def test_input_redirection_alone_does_not_confirm_an_update(self) -> None:
        process, _ = self.invoke(machine=False)
        self.assertEqual(process.returncode, 2)
        self.assertIn("approval is required", process.stdout)


class ApprovedUpdateResumeConformance(Phase1CliTestCase):
    def test_confirmed_setup_resumes_in_the_new_program_after_the_handoff(self):
        config = self.setup_user_root / ".hive/config/user-setup.yml"
        self.assertTrue(config.resolve().is_relative_to(self.work_root))
        config.unlink()  # Discard only the synthetic baseline created by setUp.
        commands = self.work_root / "commands"
        commands.mkdir()
        fixture = REPOSITORY_ROOT / "tests/fixtures/native-orchestration/agy-stub.py"
        wrapper = '''import json,os,runpy,sys
from pathlib import Path
scope=Path(os.environ['HIVE_TEST_SANDBOX_ROOT']).resolve()
def within(path):
    resolved=path.resolve()
    return any(parent.exists() and parent.samefile(scope) for parent in (resolved,*resolved.parents))
state=Path(os.environ['HIVE_TEST_HOST_LOG']+'.antigravity.state')
assert within(state)
if sys.argv[1:3]==['plugin','install']:
    source=Path(sys.argv[3]).resolve()
    assert within(source)
    hive=next(p for p in source.parents if p.name=='.hive')
    stage=hive.parent/'.gemini/config/plugins/aigent-hive'
    assert within(stage) and not stage.is_symlink()
if sys.argv[1:]==['plugin','uninstall','aigent-hive'] and state.exists():
    saved=json.loads(state.read_text()).get('stage')
    if saved:
        stage=Path(saved)
        assert within(stage) and not stage.is_symlink()
'''+f"runpy.run_path({str(fixture)!r},run_name='__main__')\n"
        if os.name == "nt":
            (commands / "agy.py").write_text(wrapper, encoding="utf-8")
            python = subprocess.list2cmdline([os.sys.executable])
            (commands / "agy.cmd").write_text(f'@{python} "%~dp0\\agy.py" %*\r\n', encoding="utf-8")
        else:
            program = commands / "agy"
            program.write_text(f"#!{os.sys.executable}\n"+wrapper, encoding="utf-8")
            program.chmod(0o700)
        environment = {**os.environ, "PATH": str(commands),
            "HIVE_TEST_HOST_LOG": str(self.work_root / "host-actions"),
            "HIVE_TEST_SANDBOX_ROOT": str(self.work_root)}
        document = self.work_root / "answers.json"
        document.write_text(json.dumps({"schema_version":2,"interface_language":"en",
            "wiki":{"enabled":False,"language":"en","backend":"markdown"},
            "profile":{"contexts":["non-developer"]},"persona":{"id":"balanced"},
            "selected_hosts":["antigravity"],"skills":{"mode":"all"},"update_check":{"enabled":False},
            "judge_invocation":"explicit","preference_decisions":{},
            "usage_monitor":{"monitor_enabled":False,"warnings_enabled":False,"threshold_remaining_percent":20,
                "preflight":{"threshold_enabled":False,"reset_enabled":False,"zero_quota_enabled":False,"observation_failure":"warn"},
                "midway":{"enabled":False,"threshold_enabled":False,"reset_enabled":False,"zero_quota_enabled":False,"observation_failure":"warn"}}}),encoding="utf-8")
        foreign = self.setup_user_root / ".gemini/GEMINI.md"
        foreign.parent.mkdir()
        foreign.write_text("User-owned preface.\n", encoding="utf-8")
        foreign_before = foreign.read_bytes()
        preview_answers = self.work_root / "preview.json"
        draft = json.loads(document.read_text())
        draft["wiki"]["enabled"] = True
        preview_answers.write_text(json.dumps(draft), encoding="utf-8")
        preview_before = snapshot_tree(self.setup_user_root)
        self.assertFalse((self.setup_user_root / ".hive/index").exists())
        preview = subprocess.run([str(self.hive_binary),"setup","--scope","user","--user-root",str(self.setup_user_root),
            "--answers",str(preview_answers),"--dry-run","--output","json"],
            env=environment,input="",capture_output=True,text=True,timeout=120)
        self.assertEqual(preview.returncode,0,(preview.stdout,preview.stderr))
        self.assertEqual(json.loads(preview.stdout)["code"],"hive.user-setup-dry-run-complete")
        self.assertEqual(snapshot_tree(self.setup_user_root),preview_before)
        interrupted = subprocess.run([str(self.hive_binary),"setup","--scope","user","--user-root",str(self.setup_user_root),
            "--answers",str(document),"--apply","--output","json"],
            env={**environment,"HIVE_USER_SETUP_INTERRUPT_AFTER":"0"},capture_output=True,text=True,timeout=120)
        self.assertEqual(interrupted.returncode,87,(interrupted.stdout,interrupted.stderr))
        progress_path = self.setup_user_root / ".hive/config/setup-progress/user.yml"
        progress = read_yaml(progress_path)
        self.assertEqual(progress["phase"], "applying")
        document.unlink()
        # Upgrade contract U1: the old program reads no setup state before the handoff. A
        # pending setup neither runs nor blocks here; without approval nothing is installed.
        command = [str(self.hive_binary),"update","--user-root",str(self.setup_user_root),"--output","json"]
        before_update = snapshot_tree(self.setup_user_root)
        waiting = subprocess.run(command,env=environment,input="",capture_output=True,text=True,timeout=120)
        self.assertEqual(waiting.returncode,2,(waiting.stdout,waiting.stderr))
        self.assertEqual(json.loads(waiting.stdout)["code"],"hive.update-needs-input")
        self.assertEqual(snapshot_tree(self.setup_user_root),before_update)
        self.assertEqual(read_yaml(progress_path)["phase"], "applying")
        # The new program's completion, which runs after the handoff, resumes the setup.
        resumed = subprocess.run([str(self.hive_binary),"__complete-user-update","--user-root",
            str(self.setup_user_root),"--interaction","non-interactive"],
            env=environment,input="",capture_output=True,text=True,timeout=120)
        self.assertEqual(resumed.returncode,0,(resumed.stdout,resumed.stderr))
        result=json.loads(resumed.stdout)
        Draft202012Validator(ACTION_RESULT_SCHEMA).validate(result)
        self.assertEqual(result["action"],"UpdateHiveUser")
        self.assertEqual(result["code"],"hive.user-update-complete")
        self.assertTrue(result["data"]["recovered"])
        steps = dict(result["data"]["steps"])
        self.assertEqual(steps.pop("core", "not-run"), "not-run")
        self.assertEqual(steps, {"settings":"verified","harness":"verified","monitor":"inspected"})
        self.assertFalse(result["data"]["effective_usage_policy"]["preflight"]["zero_quota_enabled"])
        self.assertEqual(result["data"]["monitor_state"]["controller_state"],"not-configured")
        # changed_paths lists every installed Skill file, so the bound grows with the catalog
        # (OV170-236 added orchestrator-cloud and crossed 8 KiB).
        self.assertLessEqual(len(resumed.stdout.encode("utf-8")),12288)
        completed = read_yaml(progress_path)
        self.assertEqual(completed["phase"], "complete")
        self.assertEqual(completed["operation_id"], progress["operation_id"])
        self.assertTrue(foreign.read_text().startswith("User-owned preface.\n"))
        saved = subprocess.run([str(self.hive_binary),"__complete-user-update","--user-root",str(self.setup_user_root),
            "--interaction","non-interactive"],env=environment,input="",capture_output=True,text=True,timeout=120)
        self.assertEqual(saved.returncode,0,(saved.stdout,saved.stderr))
        saved_result=json.loads(saved.stdout)
        self.assertEqual(saved_result["data"]["settings_changes"]["changed_keys"],[])
        self.assertEqual(saved_result["data"]["pending_questions"],[])
        self.assertFalse(saved_result["data"]["effective_usage_policy"]["authorizes_dispatch"])
        # The source debug binary has no install-owner receipt, so a later update without
        # approval stays a pure needs-input result that changes nothing.
        before=snapshot_tree(self.setup_user_root)
        repeated=subprocess.run(command,env=environment,input="",capture_output=True,text=True,timeout=10)
        self.assertEqual(repeated.returncode,2,(repeated.stdout,repeated.stderr))
        self.assertEqual(json.loads(repeated.stdout)["code"],"hive.update-needs-input")
        self.assertEqual(snapshot_tree(self.setup_user_root),before)
        settings_path = self.setup_user_root / ".hive/config/user-setup.yml"
        old_choices = read_yaml(settings_path)["preference_decisions"]
        document.write_text(json.dumps({"schema_version":1,"kind":"hive.setup-answer-patch",
            "answers":{"persona":{"id":"friendly"}}}),encoding="utf-8")
        patched = subprocess.run([str(self.hive_binary),"setup","--scope","user","--user-root",str(self.setup_user_root),
            "--answers",str(document),"--input-channel","agent","--apply","--summary","--output","json"],
            env={**environment,"HIVE_USER_SETUP_INTERRUPT_AFTER":"0"},capture_output=True,text=True,timeout=120)
        self.assertEqual(patched.returncode,87,(patched.stdout,patched.stderr))
        patch_progress = read_yaml(progress_path)
        self.assertNotEqual(patch_progress["operation_id"],progress["operation_id"])
        document.unlink()
        recovered = subprocess.run([str(self.hive_binary),"setup","--scope","user","--user-root",str(self.setup_user_root),
            "--resume","--summary","--output","json"],env=environment,input="",capture_output=True,text=True,timeout=120)
        self.assertEqual(recovered.returncode,0,(recovered.stdout,recovered.stderr))
        patch_result = json.loads(recovered.stdout)
        Draft202012Validator(ACTION_RESULT_SCHEMA).validate(patch_result)
        self.assertTrue(patch_result["data"]["completion_verified"])
        self.assertLessEqual(len(recovered.stdout.encode("utf-8")),8192)
        self.assertEqual(read_yaml(progress_path)["operation_id"],patch_progress["operation_id"])
        settings = read_yaml(settings_path)
        self.assertEqual(settings["persona"]["id"],"friendly")
        self.assertEqual(settings["preference_decisions"]["/persona/id"]["origin"],"external-change")
        self.assertIsNone(settings["preference_decisions"]["/persona/id"]["decided_at"])
        for key, value in old_choices.items():
            if key != "/persona/id":
                self.assertEqual(settings["preference_decisions"][key],value,key)
        after_apply = snapshot_tree(self.setup_user_root)
        inspected = subprocess.run([str(self.hive_binary),"setup","--scope","user","--user-root",str(self.setup_user_root),
            "--show","--summary","--output","json"],env=environment,input="",capture_output=True,text=True,timeout=15)
        self.assertEqual(inspected.returncode,0,(inspected.stdout,inspected.stderr))
        self.assertEqual(json.loads(inspected.stdout)["data"]["settings"]["persona"]["id"],"friendly")
        self.assertLessEqual(len(inspected.stdout.encode("utf-8")),4096)
        self.assertEqual(snapshot_tree(self.setup_user_root),after_apply)
        settings_before = settings_path.read_bytes()
        knowledge = self.setup_user_root / ".hive/knowledge/retained.md"
        knowledge.parent.mkdir(parents=True, exist_ok=True)
        knowledge.write_bytes(b"User-owned knowledge.\n")
        removal = subprocess.run([str(self.hive_binary),"uninstall","--confirm","--user-root",str(self.setup_user_root),
            "--output","json"],env=environment,input="",capture_output=True,text=True,timeout=120)
        self.assertEqual(removal.returncode,2,(removal.stdout,removal.stderr))
        removal_result=json.loads(removal.stdout)
        self.assertEqual(removal_result["code"],"hive.user-uninstall-pending")
        self.assertEqual(removal_result["data"]["core"]["owner"],"unverified")
        self.assertEqual(removal_result["data"]["steps"]["host_activation"],"removed")
        self.assertFalse((self.setup_user_root / ".hive/install/antigravity.json").exists())
        self.assertFalse(json.loads((self.work_root / "host-actions.antigravity.state").read_text())["plugin"])
        self.assertEqual(settings_path.read_bytes(),settings_before)
        self.assertEqual(foreign.read_bytes(),foreign_before)
        self.assertEqual(knowledge.read_bytes(),b"User-owned knowledge.\n")
        document.write_text(json.dumps(read_yaml(settings_path)),encoding="utf-8")
        restored=subprocess.run([str(self.hive_binary),"setup","--scope","user","--answers",str(document),
            "--apply","--user-root",str(self.setup_user_root),"--output","json"],env=environment,input="",capture_output=True,text=True,timeout=120)
        self.assertEqual(restored.returncode,0,(restored.stdout,restored.stderr))
        self.assertEqual(settings_path.read_bytes(),settings_before)
        self.assertEqual(knowledge.read_bytes(),b"User-owned knowledge.\n")

    def test_failed_harness_is_incomplete_and_does_not_report_effective_policy(self):
        process=subprocess.run([str(self.hive_binary),"__complete-user-update","--user-root",str(self.setup_user_root),
            "--interaction","non-interactive"],env={**os.environ,"PATH":str(self.work_root / "absent-commands")},
            input="",capture_output=True,text=True,timeout=120)
        self.assertNotEqual(process.returncode,0,(process.stdout,process.stderr))
        result=json.loads(process.stdout)
        Draft202012Validator(ACTION_RESULT_SCHEMA).validate(result)
        self.assertEqual(result["data"]["steps"]["settings"],"incomplete")
        self.assertEqual(result["data"]["steps"]["harness"],"unverified")
        self.assertIsNone(result["data"]["effective_usage_policy"])
        self.assertEqual(result["data"]["monitor_state"]["sensor_queries"],0)
        self.assertEqual(result["data"]["resume_command"],result["next_action"])
        self.assertRegex(result["next_action"], r"^install \w+, then run `hive update ")


def minimal_answers(hosts: list[str]) -> dict:
    """User setup answers with every optional feature off."""
    return {"schema_version": 3, "interface_language": "en",
        "wiki": {"enabled": False, "language": "en", "backend": "markdown"},
        "profile": {"contexts": ["non-developer"]}, "persona": {"id": "balanced"},
        "selected_hosts": hosts, "skills": {"mode": "all"}, "update_check": {"enabled": False},
        "judge_invocation": "explicit", "preference_decisions": {},
        "usage_monitor": {"monitor_enabled": False, "warnings_enabled": False, "threshold_remaining_percent": 20,
            "preflight": {"threshold_enabled": False, "reset_enabled": False, "zero_quota_enabled": False,
                          "observation_failure": "warn"},
            "midway": {"enabled": False, "threshold_enabled": False, "reset_enabled": False,
                       "zero_quota_enabled": False, "observation_failure": "warn"}}}


@contextlib.contextmanager
def held_open(path: Path, share: int = 0):
    """Hold a file open like a running Windows app: `share` 0 refuses every other open, 3 lets
    others read and write it but not move or delete it."""
    import ctypes
    from ctypes import wintypes
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateFileW.restype = wintypes.HANDLE
    kernel32.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                                     wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    handle = kernel32.CreateFileW(str(path), 0x80000000, share, None, 3, 0, None)
    if handle == wintypes.HANDLE(-1).value:
        raise OSError(ctypes.get_last_error(), f"cannot hold {path}")
    try:
        yield
    finally:
        kernel32.CloseHandle(handle)


def tree(root: Path) -> dict:
    return {p.relative_to(root).as_posix(): p.read_bytes() for p in root.rglob("*") if p.is_file()}


windows_locks = unittest.skipUnless(os.name == "nt", "mandatory file locks exist only on Windows")


class InstalledHostCase(Phase1CliTestCase):
    """A user root whose hosts are installed through fake host programs."""

    def prepare(self, hosts=("antigravity",)):
        (self.setup_user_root / ".hive/config/user-setup.yml").unlink()
        commands = self.work_root / "commands"
        commands.mkdir()
        fixture = REPOSITORY_ROOT / "tests/fixtures/native-orchestration/agy-stub.py"
        wrapper = f"import runpy\nrunpy.run_path({str(fixture)!r},run_name='__main__')\n"
        if os.name == "nt":
            (commands / "agy.py").write_text(wrapper, encoding="utf-8")
            python = subprocess.list2cmdline([os.sys.executable])
            (commands / "agy.cmd").write_text(f'@{python} "%~dp0\\agy.py" %*\r\n', encoding="utf-8")
        else:
            program = commands / "agy"
            program.write_text(f"#!{os.sys.executable}\n" + wrapper, encoding="utf-8")
            program.chmod(0o700)
        if "claude" in hosts:
            plugin_host = (REPOSITORY_ROOT / "tests/fixtures/native-orchestration/plugin-host-stub.py").read_text(encoding="utf-8")
            if os.name == "nt":
                (commands / "claude.py").write_text(plugin_host, encoding="utf-8")
                (commands / "claude.cmd").write_text(f'@{python} "%~dp0\\claude.py" %*\r\n', encoding="utf-8")
            else:
                (commands / "claude").write_text(f"#!{os.sys.executable}\n{plugin_host}", encoding="utf-8")
                (commands / "claude").chmod(0o700)
        self.with_host = {**os.environ, "PATH": str(commands),
                          "HIVE_TEST_HOST_LOG": str(self.work_root / "host-actions")}
        answers = self.work_root / "answers.json"
        answers.write_text(json.dumps(minimal_answers(list(hosts))), encoding="utf-8")
        installed = self.hive("setup", "--scope", "user", "--answers", str(answers), "--apply",
                              env=self.with_host)
        self.assertEqual(installed.returncode, 0, (installed.stdout, installed.stderr))
        self.marker = self.setup_user_root / ".hive/install/pending-host-refresh.json"
        self.stage = self.setup_user_root / ".gemini/config/plugins/aigent-hive"
        self.source = self.setup_user_root / ".hive/marketplaces/antigravity/plugins/aigent-hive"

    def hive(self, *arguments, env):
        return subprocess.run([str(self.hive_binary), *arguments, "--user-root", str(self.setup_user_root),
                               "--output", "json"], env=env, input="", capture_output=True, text=True,
                              encoding="utf-8", timeout=120)

    def complete_update(self, env):
        return subprocess.run([str(self.hive_binary), "__complete-user-update", "--user-root",
                               str(self.setup_user_root), "--interaction", "non-interactive"],
                              env=env, input="", capture_output=True, text=True, encoding="utf-8", timeout=120)


class SkippedHostRefreshConformance(InstalledHostCase):
    """Upgrade contract U2 (#253): a host the update skips is recorded and refreshed later.

    The update finishes without a host whose program is gone or whose app holds its own files
    open. It names the host, the reason and the next step, and records a pending marker. The
    next ordinary command after the host is usable again refreshes it and clears the marker.
    """

    SKILL = "skills/product-update/SKILL.md"
    OTHER = "skills/quick-answer/SKILL.md"

    def assert_skipped(self, completed, reason_part, hint_part):
        self.assertEqual(completed.returncode, 0, (completed.stdout, completed.stderr))
        result = json.loads(completed.stdout)
        self.assertIn("antigravity", json.dumps(result["data"]))
        self.assertIn(reason_part, json.dumps(result))
        self.assertIn(hint_part, json.dumps(result))
        self.assertTrue(self.marker.is_file(), "a pending marker records the skipped host")
        entry = json.loads(self.marker.read_text(encoding="utf-8"))["hosts"]["antigravity"]
        self.assertIn(reason_part, entry["reason"])
        self.assertIn(hint_part, entry["next"])

    def assert_refreshed_by_the_next_command(self):
        later = self.hive("knowledge", "subjects", "list", env=self.with_host)
        self.assertFalse(self.marker.exists(), (later.stdout, later.stderr))
        self.assertIn("antigravity refreshed", later.stderr)
        self.assertEqual(tree(self.stage), tree(self.source), "the host stage is current")

    def test_a_removed_host_is_recorded_and_the_next_command_refreshes_it(self):
        self.prepare()
        without_host = {**self.with_host, "PATH": str(self.work_root / "no-commands")}
        self.assert_skipped(self.complete_update(without_host), "executable is unavailable", "reinstall antigravity")
        self.assert_refreshed_by_the_next_command()

    def assert_locked_and_kept(self, completed):
        self.assert_skipped(completed, "host-folder-locked", "then run `hive update` once more")

    @windows_locks
    def test_a_locked_host_is_recorded_and_the_next_command_after_unlock_refreshes_it(self):
        # OV170-340: any plugin file, not only the manifest, and also an app that lets others
        # read the file.
        self.prepare()
        for name, share in (("plugin.json", 0), (self.SKILL, 0), (self.SKILL, 3)):
            with self.subTest(name=name, share=share):
                shipped = tree(self.stage)
                # Lost in both folders, so only an install brings the file back.
                for root in (self.source, self.stage):
                    (root / self.OTHER).unlink()
                before = tree(self.stage)
                with held_open(self.stage / name, share):
                    self.assert_locked_and_kept(self.complete_update(self.with_host))
                    # Still locked: the next command leaves it pending.
                    self.hive("knowledge", "subjects", "list", env=self.with_host)
                    self.assertTrue(self.marker.is_file())
                self.assertEqual(tree(self.stage), before, "no install was tried while the app was open")
                self.assert_refreshed_by_the_next_command()
                self.assertEqual(tree(self.stage), shipped)
        # An open app whose copy is readable and current has nothing to wait for.
        with held_open(self.stage / self.SKILL, 3):
            completed = self.complete_update(self.with_host)
        self.assertEqual(completed.returncode, 0, (completed.stdout, completed.stderr))
        self.assertFalse(self.marker.exists())

    def edit_two_skills(self) -> dict:
        """The user changed a file the app holds open and one it does not."""
        edits = {}
        for name in (self.SKILL, self.OTHER):
            path = self.stage / name
            path.write_bytes(path.read_bytes() + b"\nmy own line\n")
            edits[name] = path.read_bytes()
        return edits

    def assert_edits_kept(self, edits):
        for root in (self.stage, self.source):
            for name, data in edits.items():
                self.assertEqual((root / name).read_bytes(), data, (root, name))

    @windows_locks
    def test_user_edits_of_a_locked_host_survive_the_later_refresh(self):
        for name in (self.SKILL, "plugin.json"):
            with self.subTest(held=name):
                if name == self.SKILL:
                    self.prepare()
                edits = self.edit_two_skills()
                before = tree(self.stage)
                with held_open(self.stage / name):
                    self.assert_locked_and_kept(self.complete_update(self.with_host))
                self.assertEqual(tree(self.stage), before, "nothing changed while the app was open")
                self.assert_refreshed_by_the_next_command()
                self.assert_edits_kept(edits)

    @windows_locks
    def test_a_locked_host_is_recorded_although_the_state_files_were_damaged(self):
        self.prepare()
        edits = self.edit_two_skills()
        listed = self.complete_update(self.with_host)
        self.assertEqual(listed.returncode, 0, (listed.stdout, listed.stderr))
        record = self.setup_user_root / ".hive/backups/user-edits/record.json"
        self.assertTrue(record.is_file())
        # OV170-337 rebuilds both files; the open app must still be named as the reason.
        record.write_bytes(b"{ cut off")
        self.marker.write_bytes(b"{ cut off")
        with held_open(self.stage / self.SKILL):
            self.assert_locked_and_kept(self.complete_update(self.with_host))
        self.assert_refreshed_by_the_next_command()
        self.assert_edits_kept(edits)

    @windows_locks
    def test_an_interrupted_replacement_of_a_locked_host_is_repaired_after_unlock(self):
        self.prepare()
        before = tree(self.stage)
        # A killed install moved the file aside and lost its journal (OV170-328).
        relative = f".gemini/config/plugins/aigent-hive/{self.OTHER}"
        claim = (self.stage / self.OTHER).parent / (
            ".hive-user-claim-" + hashlib.sha256(relative.encode()).hexdigest())
        claim.mkdir()
        (self.stage / self.OTHER).rename(claim / "claimed.bin")
        for held in (self.stage / self.SKILL, claim / "claimed.bin"):
            with self.subTest(held=held.name), held_open(held):
                self.assert_locked_and_kept(self.complete_update(self.with_host))
                self.assertTrue((claim / "claimed.bin").is_file())
                recovered = self.hive("install", "--scope", "user", "--host", "antigravity", "--recover",
                                      env=self.with_host)
                self.assert_locked_and_kept(recovered)
        self.assert_refreshed_by_the_next_command()
        self.assertFalse(claim.exists())
        self.assertEqual(tree(self.stage), before)

    @windows_locks
    def test_a_locked_host_does_not_stop_the_other_host(self):
        self.prepare(("antigravity", "claude"))
        edits = self.edit_two_skills()
        other = self.setup_user_root / ".hive/marketplaces/claude/plugins/aigent-hive"
        shipped = tree(other)
        update = ("update", "--scope", "user", "--hosts", "antigravity,claude", "--apply")
        for direct in (False, True):
            with self.subTest(direct=direct):
                (other / self.SKILL).unlink()
                with held_open(self.stage / self.SKILL):
                    self.assert_locked_and_kept(self.hive(*update, env=self.with_host) if direct
                                                else self.complete_update(self.with_host))
                    self.assertEqual(tree(other), shipped, "the usable host is updated")
                    self.assertEqual(list(json.loads(self.marker.read_text(encoding="utf-8"))["hosts"]),
                                     ["antigravity"])
        self.assert_refreshed_by_the_next_command()
        self.assert_edits_kept(edits)

    @windows_locks
    def test_a_direct_install_skips_a_locked_host_and_finishes_it_after_unlock(self):
        self.prepare()
        install = ("install", "--scope", "user", "--host", "antigravity", "--apply")
        edits = self.edit_two_skills()
        for name, share in ((self.SKILL, 0), ("plugin.json", 3)):
            with self.subTest(name=name, share=share):
                before = tree(self.stage)
                with held_open(self.stage / name, share):
                    self.assert_locked_and_kept(self.hive(*install, env=self.with_host))
                self.assertEqual(tree(self.stage), before)
                completed = self.hive(*install, env=self.with_host)
                self.assertEqual(completed.returncode, 0, (completed.stdout, completed.stderr))
                self.assertFalse(self.marker.exists())
                self.assertEqual(tree(self.stage), tree(self.source))
                self.assert_edits_kept(edits)

    @windows_locks
    def test_the_first_run_of_a_new_version_skips_a_locked_host(self):
        self.prepare()
        edits = self.edit_two_skills()
        version = next(line.split('"')[1] for line in (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines()
                       if line.startswith("version = "))
        done = self.setup_user_root / f".hive/migrations/{version}.done"
        done.unlink(missing_ok=True)
        # A host record an older Hive left starts the automatic update of the first command.
        (self.setup_user_root / ".hive/install/codex.json").write_text(
            json.dumps({"schema_version": 1, "product_version": "0.16.1"}), encoding="utf-8")
        with held_open(self.stage / self.SKILL):
            self.hive("knowledge", "subjects", "list", env=self.with_host)
            entry = json.loads(self.marker.read_text(encoding="utf-8"))["hosts"]["antigravity"]
            self.assertIn("host-folder-locked", entry["reason"])
            self.assertTrue(done.is_file(), "everything else of the first run is finished")
        self.assert_refreshed_by_the_next_command()
        self.assert_edits_kept(edits)

    # #407 결함 9 재현: 등록 프로젝트 하나가 남아(`<version>.pending`, done 없음) 있고 더 오래된
    # 호스트 기록이 있으면 `first_run::migrate_before`가 `retry_pending_hosts`를 건너뛰어
    # 다시 쓸 수 있게 된 보류 호스트가 갱신되지 않는다.
    def test_407_defect_9_a_project_left_behind_does_not_block_the_skipped_host_refresh(self):
        self.prepare()
        without_host = {**self.with_host, "PATH": str(self.work_root / "no-commands")}
        self.assert_skipped(self.complete_update(without_host), "executable is unavailable", "reinstall antigravity")
        version = next(line.split('"')[1] for line in (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines()
                       if line.startswith("version = "))
        # A host record an older Hive left (the skipped host keeps its older record in a real update).
        (self.setup_user_root / ".hive/install/codex.json").write_text(
            json.dumps({"schema_version": 1, "product_version": "0.16.1"}), encoding="utf-8")
        migrations = self.setup_user_root / ".hive/migrations"
        migrations.mkdir(parents=True, exist_ok=True)
        (migrations / f"{version}.done").unlink(missing_ok=True)
        merging = self.work_root / "merging-project"
        merging.mkdir()
        (migrations / f"{version}.pending").write_text(json.dumps({
            "schema_version": 1, "to_version": version, "from_version": "0.16.1", "status": "finished",
            "pending_projects": [str(merging)], "waiting_for_merge": []}), encoding="utf-8")
        self.assert_refreshed_by_the_next_command()


class FailedFinishAdviceConformance(InstalledHostCase):
    """Upgrade contract U8 (OV170-090): the step after a failed finish ends that failure.

    Each test makes one failure class, follows the commands Hive names and then finishes. The
    completion stands in for `hive update`, which runs it: a source build has no install owner.
    """

    def failed_finish(self, env=None):
        """The result of a finish that fails twice with the same step, which is no bare rerun."""
        for _ in range(2):
            process = self.complete_update(env or self.with_host)
            self.assertNotEqual(process.returncode, 0, process.stdout)
            result = json.loads(process.stdout)
            Draft202012Validator(ACTION_RESULT_SCHEMA).validate(result)
            step = result["next_action"]
            self.assertEqual(result["data"]["resume_command"], step)
            self.assertFalse(step.startswith(("hive update", "`hive update", "run `hive update")), step)
            self.assertNotIn("\n", step)
        return result

    def follow(self, command, **values):
        for name, value in values.items():
            command = command.replace(f"<{name}>", value)
        # A person's shell takes the quotes away; the paths hold no space or quote.
        words = command.replace("'", "").split(" ")
        self.assertEqual(words[0], "hive")
        process = subprocess.run([str(self.hive_binary), *words[1:]], env=self.with_host, input="",
                                 capture_output=True, text=True, encoding="utf-8", timeout=120)
        self.assertEqual(process.returncode, 0, (command, process.stdout, process.stderr))
        return json.loads(process.stdout)

    @staticmethod
    def commands(step):
        return re.findall(r"`(hive [^`]+)`", step)

    def assert_finishes(self):
        process = self.complete_update(self.with_host)
        self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
        return json.loads(process.stdout)

    def interrupt_a_setup(self):
        patch = self.work_root / "patch.json"
        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
                                     "answers": {"persona": {"id": "friendly"}}}), encoding="utf-8")
        process = self.hive("setup", "--scope", "user", "--answers", str(patch), "--input-channel", "agent",
                            "--apply", "--summary", env={**self.with_host, "HIVE_USER_SETUP_INTERRUPT_AFTER": "0"})
        self.assertEqual(process.returncode, 87, (process.stdout, process.stderr))

    def settings(self):
        return self.setup_user_root / ".hive/config/user-setup.yml"

    def test_an_operation_that_cannot_continue_is_cleared_then_the_update_finishes(self):
        self.prepare()
        self.interrupt_a_setup()
        with self.settings().open("a", encoding="utf-8") as stream:
            stream.write("# changed by the user\n")
        clear, finish = self.commands(self.failed_finish()["next_action"])
        self.assertIn("--non-interactive --confirm", finish)
        self.assertTrue(self.follow(clear)["data"]["backup"])
        self.assert_finishes()

    def test_an_unreadable_settings_file_comes_back_from_an_earlier_backup(self):
        self.prepare()
        self.assert_finishes()
        good = self.settings().read_bytes()
        earlier = {item["name"] for item in self.follow(
            f"hive storage backup list --user-root {self.setup_user_root} --output json")["data"]["items"]}
        self.settings().write_text("{{{ not yaml", encoding="utf-8")
        listing, restore, _ = self.commands(self.failed_finish()["next_action"])
        listed = {item["name"] for item in self.follow(listing)["data"]["items"]}
        backup = next(iter(earlier & listed))
        preview = self.follow(restore, backup=backup)
        digest = re.search(r"--confirm (sha256:[0-9a-f]{64})", json.dumps(preview)).group(1)
        self.follow(f"{restore} --confirm {digest}", backup=backup)
        self.assertEqual(self.settings().read_bytes(), good)
        self.assert_finishes()

    def test_a_lost_backup_folder_can_be_replaced_by_the_default(self):
        self.prepare()
        folder = self.work_root / "chosen"
        folder.mkdir()
        self.follow(f"hive setup --scope user --backup-dir {folder / 'hive'} --user-root {self.setup_user_root} --output json")
        shutil.rmtree(folder)
        folder.write_text("not a folder", encoding="utf-8")
        default, _ = self.commands(self.failed_finish()["next_action"])
        self.follow(default)
        self.assert_finishes()

    def test_missing_settings_ask_for_answers(self):
        self.prepare()
        self.settings().unlink()
        step = self.failed_finish()["next_action"]
        show, answer, _ = self.commands(step)
        self.assertNotIn("hive update", step)
        self.follow(show)
        self.follow(answer, **{"patch-file": str(self.work_root / "answers.json")})

    def test_a_host_that_refuses_is_named_with_its_cause(self):
        self.prepare()
        name = "agy.py" if os.name == "nt" else "agy"
        program = self.work_root / "commands" / name
        working = program.read_text(encoding="utf-8")
        program.write_text(f"#!{os.sys.executable}\nraise SystemExit(9)\n", encoding="utf-8")
        step = self.failed_finish()["next_action"]
        self.assertIn("antigravity host activation failed", step)
        program.write_text(working, encoding="utf-8")
        self.assert_finishes()

    def test_a_setup_that_was_cut_off_is_finished_by_the_step_without_a_result(self):
        """The updating program's step when the new program ended without a result."""
        self.prepare()
        self.interrupt_a_setup()
        root = self.setup_user_root
        shown = self.follow(f"hive setup --scope user --user-root {root} --show --output json")
        self.assertEqual(shown["data"]["pending_state"], "confirmed")
        self.follow(f"hive setup --scope user --user-root {root} --resume --non-interactive --output json")
        self.assert_finishes()


class CodexPluginListingConformance(Phase1CliTestCase):
    """OV170-260: another marketplace that keeps Codex from listing every plugin never stops the
    refresh of Hive's own plugin, and a Codex that still gives no answer is recorded and shown.
    """

    FOREIGN = b'[marketplaces.other]\r\nsource = "https://example.invalid/other.git"\r\n\r\n[plugins."tool@other"]\r\nenabled = true\r\n'

    def setUp(self):
        super().setUp()
        commands = self.work_root / "commands"
        commands.mkdir()
        fixture = REPOSITORY_ROOT / "tests/fixtures/native-orchestration/plugin-host-stub.py"
        program = fixture.read_text(encoding="utf-8")
        for host in ("codex", "claude"):
            # The fixture reads the host from its own file name.
            if os.name == "nt":
                (commands / f"{host}.py").write_text(program, encoding="utf-8")
                python = subprocess.list2cmdline([os.sys.executable])
                (commands / f"{host}.cmd").write_text(f'@{python} "%~dp0\\{host}.py" %*\r\n', encoding="utf-8")
            else:
                (commands / host).write_text(f"#!{os.sys.executable}\n{program}", encoding="utf-8")
                (commands / host).chmod(0o700)
        self.calls = self.work_root / "host-calls"
        self.environment = {**os.environ, "PATH": str(commands), "HIVE_TEST_HOST_CALLS": str(self.calls),
                            "HIVE_TEST_HOST_LOG": str(self.work_root / "host-actions")}
        self.marker = self.setup_user_root / ".hive/install/pending-host-refresh.json"
        self.codex_config = self.setup_user_root / ".codex/config.toml"
        self.codex_config.parent.mkdir(parents=True, exist_ok=True)
        self.codex_config.write_bytes(self.FOREIGN)

    def hive(self, *arguments, listing=None):
        environment = dict(self.environment)
        if listing:
            environment["HIVE_TEST_CODEX_LISTING"] = listing
        return subprocess.run([str(self.hive_binary), *arguments, "--user-root", str(self.setup_user_root)],
                              env=environment, input="", capture_output=True, text=True, encoding="utf-8", timeout=100)

    def install(self, listing=None):
        (self.setup_user_root / ".hive/config/user-setup.yml").unlink()
        answers = self.work_root / "answers.json"
        answers.write_text(json.dumps(minimal_answers(["codex", "claude"])), encoding="utf-8")
        installed = self.hive("setup", "--scope", "user", "--answers", str(answers), "--apply",
                              "--output", "json", listing=listing)
        self.assertEqual(installed.returncode, 0, (installed.stdout, installed.stderr))
        self.assertFalse(self.marker.exists())

    def complete_update(self, listing=None):
        completed = self.hive("__complete-user-update", "--interaction", "non-interactive", listing=listing)
        self.assertEqual(completed.returncode, 0, (completed.stdout, completed.stderr))
        return json.loads(completed.stdout)

    def make_older(self, host):
        """Record the installed plugin copy as one from an earlier test build of this version."""
        install = self.setup_user_root / ".hive/install"
        record = json.loads((install / f"{host}.json").read_text(encoding="utf-8"))
        older = f"{record['product_version']}-test.1"
        packages = json.loads((install / "host-packages.json").read_text(encoding="utf-8"))
        digest = hashlib.sha256((install / f"{host}.json").read_bytes()).hexdigest()
        self.assertEqual(packages["hosts"][host]["record_digest"], f"sha256:{digest}")
        packages["hosts"][host]["package_version"] = older
        (install / "host-packages.json").write_text(json.dumps(packages), encoding="utf-8")
        return older

    def assert_only_hive_changed_in_codex(self):
        self.assertEqual(self.codex_config.read_bytes(), self.FOREIGN)
        for call in self.calls.read_text(encoding="utf-8").splitlines():
            if any(verb in call for verb in (" add ", " remove ", " install ", " update ", " upgrade ")):
                self.assertIn("aigent-hive", call)

    def test_a_hanging_full_listing_does_not_stop_the_codex_refresh(self):
        # CP-1, CP-3 and CP-7: the fixture sleeps 600 seconds on the full listing.
        self.install(listing="full-hangs")
        result = self.complete_update(listing="full-hangs")
        self.assertNotIn("pending_host_refresh", result["data"])
        self.assertNotIn("codex plugin list --json", self.calls.read_text(encoding="utf-8").splitlines())
        self.assert_only_hive_changed_in_codex()

    def test_an_older_codex_uses_the_full_listing(self):
        # CP-2.
        self.install(listing="old-arguments")
        self.assertIn("codex plugin list --json", self.calls.read_text(encoding="utf-8").splitlines())
        self.assert_only_hive_changed_in_codex()

    def test_a_codex_without_an_answer_is_recorded_shown_and_refreshed_by_the_next_update(self):
        # CP-4 to CP-7. An unreadable answer takes the same path as a timeout (`usage sensor
        # timed out`) without the two-minute wait.
        self.install()
        older = self.make_older("codex")
        result = self.complete_update(listing="unreadable")
        self.assertEqual(result["data"]["unverified_hosts"], ["codex"])
        self.assertEqual(list(json.loads(self.marker.read_text(encoding="utf-8"))["hosts"]), ["codex"])
        entry = result["data"]["pending_host_refresh"]["codex"]
        self.assertEqual(entry["installed_version"], older)
        self.assertIn("hive update", entry["next"])

        doctor = self.shown("doctor", "--output", "json")
        self.assertEqual(json.loads(doctor)["code"], "hive.doctor-host-refresh-pending")
        self.assertEqual(json.loads(doctor)["data"]["pending_host_refresh"]["codex"]["installed_version"], older)
        # A folder outside any project: the hooks Claude Code and Codex run at session start.
        folder = self.work_root / "plain-folder"
        folder.mkdir()
        event = json.dumps({"hook_event_name": "SessionStart", "source": "startup", "cwd": str(folder)})
        for hook in (("workspace", "hook", "session-start", "--stdin-json", "--user-root", str(self.setup_user_root)),
                     ("project", "sync", "--hook", "codex", "--stdin-json")):
            with self.subTest(hook=hook[0]):
                shown = self.shown(*hook, input=event, cwd=folder)
                self.assertIn(older, json.loads(shown)["hookSpecificOutput"]["additionalContext"])
                # OV170-367: the Codex model also gets the preview-browser rule; the screen does not.
                context = json.loads(shown)["hookSpecificOutput"]["additionalContext"]
                self.assertEqual("`@Browser`" in context, hook[0] == "project")
                self.assertNotIn("@Browser", json.loads(shown).get("systemMessage", ""))

        # An ordinary command the same day does not ask the silent Codex again.
        before = self.calls.read_text(encoding="utf-8")
        self.hive("knowledge", "subjects", "list", "--output", "json")
        self.assertEqual(self.calls.read_text(encoding="utf-8"), before)
        self.assertTrue(self.marker.is_file())

        result = self.complete_update()
        self.assertFalse(self.marker.exists())
        self.assertNotIn("pending_host_refresh", result["data"])
        packages = json.loads((self.setup_user_root / ".hive/install/host-packages.json").read_text(encoding="utf-8"))
        self.assertNotEqual(packages["hosts"]["codex"]["package_version"], older)
        self.assert_only_hive_changed_in_codex()

    def test_the_first_command_refreshes_the_copies_of_an_earlier_test_of_this_version(self):
        # OV170-299: `npm install -g` replaced only the program, and the done marker of this
        # product version already exists.
        self.install()
        version = json.loads((self.setup_user_root / ".hive/install/codex.json").read_text(
            encoding="utf-8"))["product_version"]
        done = self.setup_user_root / ".hive/migrations" / f"{version}.done"
        done.parent.mkdir(parents=True, exist_ok=True)
        done.write_text(json.dumps({"schema_version": 1, "version": version}), encoding="utf-8")
        packages = self.setup_user_root / ".hive/install/host-packages.json"
        current = json.loads(packages.read_text(encoding="utf-8"))["hosts"]["codex"]["package_version"]
        for host in ("codex", "claude"):
            older = self.make_older(host)
        settings = self.setup_user_root / ".hive/config/user-setup.yml"
        saved = settings.read_bytes()

        # Codex gives no answer: Claude is refreshed, and Codex is named with its next step.
        first = self.hive("knowledge", "subjects", "list", "--output", "json", listing="unreadable")
        json.loads(first.stdout)  # stdout stays the command's own JSON
        self.assertIn(f"Hive {version}", first.stderr)
        notice = next(line for line in first.stderr.splitlines() if older in line)
        self.assertIn("codex", notice)
        self.assertIn("`hive update`", notice)
        hosts = json.loads(packages.read_text(encoding="utf-8"))["hosts"]
        self.assertEqual((hosts["codex"]["package_version"], hosts["claude"]["package_version"]), (older, current))
        self.assertTrue(done.is_file())

        # A second command does nothing more; with Codex back, the next refresh finishes it.
        self.assertNotIn("Hive", self.hive("knowledge", "subjects", "list", "--output", "json").stderr)
        self.marker.unlink()
        second = self.hive("knowledge", "subjects", "list", "--output", "json")
        self.assertIn(f"Hive {version}", second.stderr)
        self.assertNotIn(older, second.stderr)
        hosts = json.loads(packages.read_text(encoding="utf-8"))["hosts"]
        self.assertEqual({entry["package_version"] for entry in hosts.values()}, {current})
        self.assertEqual(settings.read_bytes(), saved)
        self.assert_only_hive_changed_in_codex()

    def shown(self, *arguments, input="", cwd=None):
        home = str(self.setup_user_root)
        process = subprocess.run([str(self.hive_binary), *arguments], input=input, capture_output=True, text=True,
                                 encoding="utf-8", timeout=60, cwd=cwd,
                                 env={**self.environment, "HOME": home, "USERPROFILE": home})
        self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
        self.assertTrue(process.stdout.strip(), process.stderr)
        return process.stdout
