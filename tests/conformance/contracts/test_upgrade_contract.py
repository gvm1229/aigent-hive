#!/usr/bin/env python3
"""Upgrade contract U1-U5, U7 and U8 (docs/architecture/upgrade-contract.md; OV170-088, OV170-089, OV170-090).

Every run uses a disposable user root. No real home folder, host or provider is touched.
"""

from __future__ import annotations

import base64
import contextlib
import datetime
import hashlib
import importlib.util
import json
import os
import platform
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import tomllib
import unittest
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote
from zipfile import ZipFile

from tests.conformance.support.harness import (
    Phase1CliTestCase,
    REPOSITORY_ROOT,
    snapshot_tree,
    write_operational_user_setup,
)

ROOT = Path(__file__).resolve().parents[3]
PROGRESS = ".hive/config/setup-progress/user.yml"
GUIDE = ".hive/guides/discord-usage-notifications.html"
DAMAGED = {
    "broken-bytes": b"{{{ not yaml",
    "foreign-document": b"not: a-progress-record\n",
    "other-schema": (
        b"schema_version: 9\nanswer_schema_version: 2\nquestion_revision: 1\n"
        b"catalog_digest: sha256:0\nbinding: {scope: user, target_id: x, path_digest: y}\n"
    ),
}


def load_script(name: str):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), ROOT / "scripts" / name)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


class StaticUpgradeContract(unittest.TestCase):
    def test_volatile_identity_check_rejects_a_stored_inode(self) -> None:
        check = load_script("check-volatile-identity.py")
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "crates/sample/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text(
                "#[derive(Serialize)]\nstruct Record {\n    name: String,\n    ino: u64,\n"
                "    root_identity: (u64, u64),\n}\n"
                "fn identity(m: &M) -> String { sha256_digest(&m.dev().to_le_bytes()) }\n",
                encoding="utf-8",
            )
            names = {finding["name"] for finding in check.scan(Path(directory))}
        self.assertEqual(names, {"Record.ino", "Record.root_identity", "identity"})

    def test_volatile_identity_check_follows_other_reads_and_serializers(self) -> None:
        """OV170-224 item 5: Unix and Win32 identity reads, file times, `Sha256`, YAML and TOML."""
        check = load_script("check-volatile-identity.py")
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "crates/sample/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text(
                "fn unix_time(m: &M) -> Vec<u8> { Sha256::digest(m.mtime().to_le_bytes()).to_vec() }\n"
                "fn created(m: &M) -> String { serde_yaml::to_string(&m.created()).unwrap() }\n"
                "fn windows(h: H) -> String { let i = GetFileInformationByHandle(h); "
                "toml::to_string(&i.nFileIndexLow).unwrap() }\n"
                "fn volume(i: &I) -> Vec<u8> { let mut s = Sha256::new(); "
                "s.update(i.dwVolumeSerialNumber.to_le_bytes()); s.finalize().to_vec() }\n"
                "fn pretty(m: &M) -> String { serde_json::to_string_pretty(&m.accessed()).unwrap() }\n"
                "fn same_run(a: &M, b: &M) -> bool { a.mtime() == b.mtime() }\n",
                encoding="utf-8",
            )
            names = {finding["name"] for finding in check.scan(Path(directory))}
        self.assertEqual(names, {"unix_time", "created", "windows", "volume", "pretty"})

    def test_state_registry_check_rejects_user_data_without_a_schema(self) -> None:
        check = load_script("check-state-registry.py")
        with tempfile.TemporaryDirectory() as directory:
            registry = Path(directory) / check.REGISTRY
            registry.parent.mkdir(parents=True)
            registry.write_text(
                "pub const STATE_REGISTRY: &[StateEntry] = &[\n"
                '    user(".hive/a.json", Field, "a"),\n'
                '    user(".hive/b/", PerRecord, "b"),\n'
                '    user(".hive/c.yml", "c"),\n'
                '    derived(".hive/d/", StartEmpty, "d"),\n];\n',
                encoding="utf-8",
            )
            self.assertEqual(check.missing_schema(Path(directory)), [".hive/c.yml"])
        self.assertEqual(check.missing_schema(ROOT), [])

    def test_update_first_check_rejects_state_reads_before_the_handoff(self) -> None:
        check = load_script("check-update-first.py")
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / check.SOURCE
            target.parent.mkdir(parents=True)
            text = (ROOT / check.SOURCE).read_text(encoding="utf-8")
            tampered = text.replace(
                "    let language = selected_language(&user_root);",
                "    let _store = crate::user_setup::ProgressStore::open(&user_root, None);\n"
                "    let language = selected_language(&user_root);",
                1,
            )
            self.assertNotEqual(tampered, text)
            target.write_text(tampered, encoding="utf-8")
            problems = check.check(Path(directory))
        self.assertTrue(any("ProgressStore" in problem for problem in problems), problems)

    def test_update_first_check_rejects_saved_host_reads_before_the_install(self) -> None:
        # OV170-103 A1: a broken saved record never stops the new program from being installed.
        check = load_script("check-update-first.py")
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / check.SOURCE
            target.parent.mkdir(parents=True)
            text = (ROOT / check.SOURCE).read_text(encoding="utf-8")
            tampered = text.replace(
                "    write_prompt(output, context.language, installed_owner, &target, asks)?;",
                "    let _hosts = refresher.authenticated_hosts(context.user_root)?;\n"
                "    write_prompt(output, context.language, installed_owner, &target, asks)?;",
                1,
            )
            self.assertNotEqual(tampered, text)
            target.write_text(tampered, encoding="utf-8")
            problems = check.check(Path(directory))
        self.assertTrue(any("authenticated_hosts" in problem for problem in problems), problems)
        self.assertEqual(check.check(ROOT), [])

    def test_update_first_check_follows_helpers_into_submodules(self) -> None:
        """OV170-224 item 5: a state read in a submodule helper reached before the handoff fails."""
        check = load_script("check-update-first.py")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            shutil.copytree(ROOT / check.SOURCE.with_suffix(""), root / check.SOURCE.with_suffix(""))
            shutil.copy2(ROOT / check.SOURCE, root / check.SOURCE)
            self.assertEqual(check.check(root), [])
            output = root / check.SOURCE.with_suffix("") / "output.rs"
            text = output.read_text(encoding="utf-8")
            tampered = re.sub(r"(fn help\([^{]*\{)", r"\1\n    let _ = crate::project_registry::load();",
                              text, count=1)
            self.assertNotEqual(tampered, text)
            output.write_text(tampered, encoding="utf-8")
            replacement = root / check.SOURCE.with_suffix("") / "direct_replacement.rs"
            text = replacement.read_text(encoding="utf-8")
            tampered = re.sub(r"(fn load\([^{]*\{)", r"\1\n    let _ = ProgressStore::open();", text, count=1)
            self.assertNotEqual(tampered, text)
            replacement.write_text(tampered, encoding="utf-8")
            problems = check.check(root)
        self.assertTrue(any("output::help" in problem and "crate::project_registry::load" in problem
                            for problem in problems), problems)
        self.assertTrue(any("direct_replacement::load uses ProgressStore" in problem
                            for problem in problems), problems)

    def test_every_hive_created_path_type_declares_a_cleanup_rule(self) -> None:
        check = load_script("check-state-registry.py")
        self.assertEqual(check.missing_cleanup(ROOT), [])
        self.assertEqual(check.uncovered_staging(ROOT), [])
        self.assertEqual(check.missing_target(ROOT), [])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            registry = root / check.REGISTRY
            registry.parent.mkdir(parents=True)
            registry.write_text(
                "pub const STATE_REGISTRY: &[StateEntry] = &[\n"
                '    user(".hive/a.json", Field, Keep, "a"),\n'
                '    derived(".hive/b/", StartEmpty, RetainDays(7), "b"),\n'
                '    derived(".hive/c/", StartEmpty, "c"),\n'
                '    derived(".hive/d/", Recompute, Orphaned, "d"),\n'
                '    derived(".hive/e/", Recompute, Orphaned, "e"),\n];\n'
                "pub const CLEANUP_TARGETS: &[CleanupTarget] = &[\n"
                '    target(Base::HiveRoot, ".hive/b", "", RetainDays(7), "b"),\n'
                '    target(Base::HiveRoot, ".hive/d", "", Orphaned, "d"),\n'
                '    target(Base::InstallPrefix, "bin", ".hive-install-", StaleUnlocked, "x"),\n];\n',
                encoding="utf-8",
            )
            installer = root / "scripts" / "install.ps1"
            installer.parent.mkdir(parents=True)
            installer.write_text(
                "$a = Join-Path $bin ('.hive-install-' + [Guid]::NewGuid())\n"
                "$b = Join-Path $share ('.new-staging-' + [Guid]::NewGuid())\n",
                encoding="utf-8",
            )
            self.assertEqual(check.missing_cleanup(root), [".hive/c/"])
            self.assertEqual(check.missing_target(root), [".hive/e/"])
            self.assertEqual(
                check.uncovered_staging(root),
                [{"file": "scripts/install.ps1", "name": ".new-staging-"}],
            )

    def test_every_state_file_is_registered(self) -> None:
        check = load_script("check-state-registry.py")
        entries = check.registry_entries(ROOT)
        self.assertTrue(check.covered(".hive/config/setup-progress/user.yml", entries))
        self.assertFalse(check.covered(".hive/unregistered.json", entries))
        missing = [item for item in check.constants(ROOT) if not check.covered(item["path"], entries)]
        self.assertEqual(missing, [])


class WrittenStateIsRegistered(Phase1CliTestCase):
    """U4: every file a real install and setup writes under `.hive/` is in the state registry.

    `StaticUpgradeContract.test_every_state_file_is_registered` checks path constants only; a
    path built at run time escapes it. This runs the commands and walks what they wrote.
    """

    def test_files_written_by_install_and_setup_are_registered(self) -> None:
        from tests.conformance.integration.test_real_old_install import (
            USER_ANSWERS,
            RealOldInstall,
        )

        check = load_script("check-state-registry.py")
        entries = check.registry_entries(ROOT)
        case = self.work_root / "written-state"
        root, project = case / "home", case / "project"
        root.mkdir(parents=True)
        project.mkdir()
        RealOldInstall.fake_codex(self, case / "fake-bin")
        environment = {key: value for key, value in os.environ.items() if not key.startswith("HIVE_")}
        environment.update({
            "PATH": str(case / "fake-bin") + os.pathsep + environment.get("PATH", ""),
            "HOME": str(root), "USERPROFILE": str(root), "CODEX_HOME": str(root / ".codex"),
            "HIVE_TEST_USER_ROOT": str(root), "HIVE_TEST_HOST_STATE": str(case / "host.json"),
        })
        answers = case / "user-answers.yml"
        answers.write_text(USER_ANSWERS, encoding="utf-8")
        run = RealOldInstall.run_program
        run(self, self.hive_binary, environment, "install", "--scope", "user", "--host", "codex",
            "--user-root", str(root), "--apply", "--output", "json")
        run(self, self.hive_binary, environment, "setup", "--scope", "user", "--answers", str(answers),
            "--user-root", str(root), "--apply", "--output", "json")
        run(self, self.hive_binary, environment, "setup", "--target", str(project), "--answers",
            str(REPOSITORY_ROOT / "tests/fixtures/setup/answers-no-role-no-hook.yml"),
            "--capabilities", str(REPOSITORY_ROOT / "tests/fixtures/setup/capabilities-codex-host-native.json"),
            "--user-root", str(root), "--apply", "--output", "json")

        def unregistered(base: Path) -> set[str]:
            written = [path.relative_to(base).as_posix() for path in (base / ".hive").rglob("*")
                       if path.is_file()]
            self.assertTrue(written, base)
            return {path for path in written if not check.covered(path, entries)}

        self.assertEqual(unregistered(root), set())
        self.assertEqual(unregistered(project), set())


INSTALLER_FUNCTIONS = r"""
$errors = $null
$tokens = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($env:HIVE_INSTALLER_PATH, [ref]$tokens, [ref]$errors)
if ($errors.Count -ne 0) { throw ($errors | Out-String) }
foreach ($name in @("Assert-SafeDirectoryChain", "Move-PendingReplacementRecord")) {
    $function = $ast.Find({ param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name }, $true)
    if ($null -eq $function) { throw "installer function missing: $name" }
    Invoke-Expression $function.Extent.Text
}
Move-PendingReplacementRecord -SharePath $env:HIVE_SHARE
Move-PendingReplacementRecord -SharePath $env:HIVE_SHARE
"""


class InstallerPendingReplacement(unittest.TestCase):
    """U1: a pending replacement whose retired image is locked never blocks a newer install."""

    def test_pending_record_is_set_aside_instead_of_refusing_the_install(self) -> None:
        shell = shutil.which("powershell.exe") or shutil.which("pwsh.exe") or shutil.which("pwsh")
        if shell is None:
            self.skipTest("PowerShell is not available on this host")
        installer = (ROOT / "scripts/install.ps1").read_text(encoding="utf-8")
        self.assertNotIn("finish the previous replacement with hive update first", installer)
        with tempfile.TemporaryDirectory() as directory:
            # The installer refuses linked folders in the install path, and the macOS temporary
            # folder sits under the /var link, so hand it the real path (/private/var).
            share = Path(directory).resolve() / "share/aigent-hive"
            share.mkdir(parents=True)
            record = b'{"schema_version":1,"backup_name":".hive-replace-backup-locked"}'
            (share / "replacement-pending.json").write_bytes(record)
            process = subprocess.run(
                [shell, "-NoProfile", "-NonInteractive", "-Command", INSTALLER_FUNCTIONS],
                env={**os.environ, "HIVE_INSTALLER_PATH": str(ROOT / "scripts/install.ps1"),
                     "HIVE_SHARE": str(share)},
                check=False, capture_output=True, text=True,
            )
            self.assertEqual(process.returncode, 0, process.stderr)
            self.assertFalse((share / "replacement-pending.json").exists())
            retired = list((share / "replacement-retired").iterdir())
            self.assertEqual([path.read_bytes() for path in retired], [record])


INSTALLER_FILES = r"""
$ErrorActionPreference = 'Stop'
$errors = $null
$tokens = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($env:HIVE_INSTALLER_PATH, [ref]$tokens, [ref]$errors)
if ($errors.Count -ne 0) { throw ($errors | Out-String) }
foreach ($name in @("Copy-StagedProgram", "Move-InstallFile")) {
    $function = $ast.Find({ param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name }, $true)
    if ($null -eq $function) { throw "installer function missing: $name" }
    Invoke-Expression $function.Extent.Text
}
Copy-StagedProgram -Source $env:HIVE_NEW -Destination $env:HIVE_STAGED
$written = (Get-Item -LiteralPath $env:HIVE_STAGED -Force).LastWriteTimeUtc
if (([DateTime]::UtcNow - $written).TotalMinutes -gt 10) { throw "staged program dated $written" }
# Another Hive command cleans the replaced program up at the same moment.
function Remove-Item {
    param([string]$LiteralPath, [switch]$Force)
    [IO.File]::Delete($LiteralPath)
    Microsoft.PowerShell.Management\Remove-Item -LiteralPath $LiteralPath -Force
}
Move-InstallFile -Source $env:HIVE_STAGED -Destination $env:HIVE_PROGRAM -Replace $true
"""


class InstallerStagedProgram(unittest.TestCase):
    """OV170-393: npm dates every packaged file 1985. The cleanup of installed Hive versions takes a
    staged program with that date for an abandoned one, so both installers date it now."""

    PACKAGED = 499162500

    def test_the_windows_installer_dates_the_staged_program_now(self) -> None:
        shell = shutil.which("powershell.exe") or shutil.which("pwsh.exe") or shutil.which("pwsh")
        if shell is None:
            self.skipTest("PowerShell is not available on this host")
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory).resolve()
            new, program = folder / "new.exe", folder / "hive.exe"
            new.write_bytes(b"new program")
            os.utime(new, (self.PACKAGED, self.PACKAGED))
            program.write_bytes(b"old program")
            process = subprocess.run(
                [shell, "-NoProfile", "-NonInteractive", "-Command", INSTALLER_FILES],
                env={**os.environ, "HIVE_INSTALLER_PATH": str(ROOT / "scripts/install.ps1"), "HIVE_NEW": str(new),
                     "HIVE_STAGED": str(folder / ".hive-install-1"), "HIVE_PROGRAM": str(program)},
                check=False, capture_output=True, text=True)
            self.assertEqual(process.returncode, 0, process.stderr)
            self.assertEqual({path.name: path.read_bytes() for path in folder.iterdir()},
                             {"new.exe": b"new program", "hive.exe": b"new program"})

    def test_the_shell_installer_dates_the_program_now(self) -> None:
        shell = shutil.which("sh")
        if shell is None or shutil.which("tar") is None:
            self.skipTest("a POSIX shell with tar is not available on this host")
        installer = (ROOT / "scripts/install.sh").read_text(encoding="utf-8")
        extract = [line for line in installer.splitlines() if line.startswith("tar -x")]
        self.assertEqual(len(extract), 1)
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            with tarfile.open(folder / "hive.tgz", "w:gz") as package:
                for name in ("package/bin/hive", "package/LICENSE"):
                    entry = tarfile.TarInfo(name)
                    entry.mtime = self.PACKAGED
                    package.addfile(entry)
            subprocess.run([shell, "-c", extract[0]], cwd=folder, check=True, capture_output=True,
                           env={**os.environ, "work": ".", "archive": "hive.tgz"})
            self.assertLess(time.time() - (folder / "package/bin/hive").stat().st_mtime, 600)


class EscapeCommandsOnDamagedState(Phase1CliTestCase):
    def progress(self, action: str) -> tuple[list[str], subprocess.CompletedProcess[str], dict]:
        command = [
            str(self.hive_binary), "setup", "--progress", action, "--scope", "user",
            "--user-root", str(self.setup_user_root), "--output", "json",
        ]
        process = subprocess.run(command, cwd=ROOT, check=False, capture_output=True, text=True)
        return command, process, json.loads(process.stdout)

    def assert_no_repeat(self, command: list[str], result: dict) -> None:
        """U8: a failure never sends the user back to the command that just failed."""
        repeated = {" ".join(command), " ".join(["hive", *command[1:]])}
        self.assertNotIn(result.get("next_action"), repeated, result)

    def plant(self, data: bytes) -> Path:
        path = self.setup_user_root / PROGRESS
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_escape_commands_work_on_damaged_state(self) -> None:
        for name, data in DAMAGED.items():
            with self.subTest(case=name):
                path = self.plant(data)
                command, process, result = self.progress("clear")
                self.assert_no_repeat(command, result)
                self.assertEqual(process.returncode, 0, result)
                self.assertFalse(path.exists())
                backup = self.setup_user_root / result["data"]["backup"] / "files" / PROGRESS
                self.assertEqual(backup.read_bytes(), data)
                shutil.rmtree(self.setup_user_root / "hive-backups")

    def test_damaged_derived_state_is_quarantined(self) -> None:
        expected_field = {"broken-bytes": "document", "foreign-document": "document",
                          "other-schema": "document"}
        for name, data in DAMAGED.items():
            with self.subTest(case=name):
                path = self.plant(data)
                command, process, result = self.progress("status")
                self.assert_no_repeat(command, result)
                self.assertEqual(process.returncode, 0, result)
                item = result["data"]["quarantined"][0]
                self.assertEqual(item["path"], PROGRESS)
                self.assertEqual(item["field"], expected_field[name])
                self.assertIn(item["field"], result["message"])
                self.assertFalse(path.exists())
                self.assertEqual((self.setup_user_root / item["moved_to"]).read_bytes(), data)
                self.assertEqual(
                    (self.setup_user_root / item["backup"] / "files" / PROGRESS).read_bytes(), data
                )


def claim_folder(relative: str) -> str:
    """The claim folder an interrupted write leaves beside `relative`."""
    digest = hashlib.sha256(relative.encode("utf-8")).hexdigest()
    return f"{relative.rsplit('/', 1)[0]}/.hive-user-claim-{digest}"


# Damaged derived state around setup progress (OV170-088 item d): every file at once.
DAMAGED_AROUND_PROGRESS = {
    PROGRESS: b"{{{ not yaml",
    f"{claim_folder(PROGRESS)}/claimed.bin": b"orphan claim",
    ".hive/config/setup-progress/writes/" + "a" * 64 + ".json": b"{broken",
    ".hive/config/setup-progress/monitor-handoff.json": b"[]",
    ".hive/config/setup-progress/monitor-activation.json": b'{"schema_version": 1}',
    ".hive/config/setup-progress/abandoned/" + "c" * 64 + ".yml": b"not: a-draft\n",
    ".hive/history/lifecycle/" + "b" * 64 + ".json": b"not json",
}

# Escape commands (U8): each must finish on damaged state without validating it first.
ESCAPE_COMMANDS = (
    ("setup", "--progress", "status", "--scope", "user"),
    ("setup", "--progress", "clear", "--scope", "user"),
    ("setup", "--discard-pending", "--scope", "user"),
    ("storage",),
    ("storage", "backup", "list"),
    ("prune", "--dry-run"),
    ("uninstall", "--dry-run"),
)


class EscapeCommandTable(Phase1CliTestCase):
    def plant(self) -> None:
        for relative, data in DAMAGED_AROUND_PROGRESS.items():
            path = self.setup_user_root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)

    def test_every_escape_command_finishes_on_damaged_state(self) -> None:
        for arguments in ESCAPE_COMMANDS:
            with self.subTest(command=" ".join(arguments)):
                self.plant()
                command = [
                    str(self.hive_binary), *arguments,
                    "--user-root", str(self.setup_user_root), "--output", "json",
                ]
                process = subprocess.run(
                    command, cwd=ROOT, check=False, capture_output=True, text=True,
                    encoding="utf-8",
                )
                result = json.loads(process.stdout)
                self.assertEqual(process.returncode, 0, result)
                repeated = {" ".join(command), " ".join(["hive", *arguments])}
                self.assertNotIn(result.get("next_action"), repeated, result)
                for relative in (".hive", "hive-backups"):
                    shutil.rmtree(self.setup_user_root / relative, ignore_errors=True)

    def test_status_sets_aside_an_orphan_claim_and_reports_it(self) -> None:
        relative = f"{claim_folder(PROGRESS)}/claimed.bin"
        path = self.setup_user_root / relative
        path.parent.mkdir(parents=True)
        path.write_bytes(b"orphan claim")
        process = subprocess.run(
            [str(self.hive_binary), "setup", "--progress", "status", "--scope", "user",
             "--user-root", str(self.setup_user_root), "--output", "json"],
            cwd=ROOT, check=False, capture_output=True, text=True, encoding="utf-8",
        )
        result = json.loads(process.stdout)
        self.assertEqual(process.returncode, 0, result)
        item = result["data"]["quarantined"][0]
        self.assertEqual((item["path"], item["field"]), (relative, "interrupted_write"))
        self.assertFalse(path.parent.exists())
        self.assertEqual((self.setup_user_root / item["moved_to"]).read_bytes(), b"orphan claim")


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

    def user_root(self, *projects: Path, wiki: bool = False) -> Path:
        root = self.work_root / "home"
        config = root / ".hive/config"
        config.mkdir(parents=True)
        if wiki:
            # The Markdown global Wiki is on, so the project catalog applies (cross-project knowledge).
            write_operational_user_setup(root)
        entries = "".join(
            f"  - id: {project.name}\n    root: {json.dumps(str(project))}\n    enabled: true\n"
            "    language: en\n    visibility: project-private\n"
            for project in projects
        )
        (config / "projects.yml").write_text(f"schema_version: 1\nprojects:\n{entries}", encoding="utf-8")
        return root

    def marker(self, root: Path, suffix: str) -> Path:
        return root / ".hive/migrations" / f"{PRODUCT_VERSION}.{suffix}"

    def assert_catalog(self, root: Path, projects: list[Path]) -> None:
        """Every registered project has a project-catalog entry and a card (U2, PR-A)."""
        structure = load_script("update-matrix/structure.py")
        self.assertEqual(structure.catalog_violations(root), [])
        cards = sorted((root / structure.CARDS).glob("collection-*.json"))
        self.assertEqual(len(cards), len(projects))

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
        root = self.user_root(*projects, wiki=True)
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
        self.assert_catalog(root, projects)

        before = {project: snapshot_tree(project) for project in projects}
        second = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertNotIn(f"Hive {PRODUCT_VERSION}", second.stderr)
        for project in projects:
            self.assertEqual(snapshot_tree(project), before[project], "a second run changes nothing")

    def test_lost_markers_rerun_changes_nothing(self) -> None:
        """`.hive/migrations/` is rebuildable: after a finished conversion, losing it (deleted or
        quarantined) makes the next command redo nothing to the user root or any project."""
        projects = [self.predecessor("0.16.1", "lost-0161"), self.predecessor("0.9.1", "lost-091")]
        root = self.user_root(*projects)
        self.start_pending(root)
        first = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertTrue(self.marker(root, "done").is_file(), first.stderr)

        shutil.rmtree(root / ".hive/migrations")
        # Worst case: the loss leaves a `pending` marker, which forces a full redo.
        self.start_pending(root)
        markers = ".hive/migrations"
        before_root = {path: entry for path, entry in snapshot_tree(root).items()
                       if not path.startswith(markers)}
        before = {project: snapshot_tree(project) for project in projects}
        again = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(again.returncode, 0, again.stderr)
        json.loads(again.stdout)
        self.assertNotIn(f"Hive {PRODUCT_VERSION}", again.stderr, "nothing to convert is reported")
        after_root = {path: entry for path, entry in snapshot_tree(root).items()
                      if not path.startswith(markers)}
        self.assertEqual(sorted(after_root), sorted(before_root), "no new backup or user-root file")
        self.assertEqual(after_root, before_root, "user-root bytes unchanged")
        for project in projects:
            self.assertEqual(snapshot_tree(project), before[project], f"{project.name} unchanged")

    def test_half_converted_installation_finishes_after_the_markers_are_lost(self) -> None:
        """A conversion stopped after its first project, then `.hive/migrations/` lost (deleted or
        quarantined): leftover old structure alone restarts the conversion and nothing old stays."""
        converted = self.predecessor("0.16.1", "half-first")
        stopped = self.predecessor("0.9.1", "half-second")
        root = self.user_root(converted, stopped)
        self.start_pending(root)
        # Stop the run after the first project: the second one waits for a merge in progress.
        merge_head = stopped / ".git/MERGE_HEAD"
        merge_head.write_text(subprocess.run(["git", "rev-parse", "HEAD"], cwd=stopped, check=True,
                                             capture_output=True, text=True).stdout, encoding="utf-8")
        first = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assert_current_structure(converted)
        self.assertTrue((stopped / OLD_SETTINGS[0]).exists(), "the second project is still old")
        self.assertFalse(self.marker(root, "done").exists())

        shutil.rmtree(root / ".hive/migrations")
        merge_head.unlink()
        again = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertTrue(self.marker(root, "done").is_file(), again.stderr)
        for project in (converted, stopped):
            self.assert_current_structure(project)

    def test_damaged_pending_marker_never_skips_the_conversion(self) -> None:
        """A quarantined or damaged `pending` marker mid-conversion leads to a redo, never a skip."""
        project = self.predecessor("0.16.1", "damaged-pending")
        root = self.user_root(project)
        pending = self.start_pending(root)
        pending.write_bytes(b"\x00{{ not json")
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.marker(root, "done").is_file(), result.stderr)
        self.assert_current_structure(project)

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

    def seed_dev_ledger_done(self, name: str) -> tuple[Path, Path]:
        """OV170-099: the real-PC state after 0.17.0-test.15/16. A done marker recording no
        project, over a registered project still in the old structure whose base ledger came
        from a 0.17.0 development build (product 0.17.0, no package_version)."""
        project = self.predecessor("0.16.1", name)
        root = self.user_root(project)
        stale = load_script("update-matrix/stale_state.py")
        self.assertIsNone(stale.apply_dev_ledger_done(root, project, PRODUCT_VERSION))
        self.git(project, "add", "-A")
        self.git(project, "commit", "--quiet", "-m", "development build base")
        self.assertTrue(self.marker(root, "done").is_file())
        self.assertFalse((project / ".hive/project.toml").exists())
        return root, project

    def assert_done_lists(self, root: Path, projects: list[Path]) -> None:
        done = json.loads(self.marker(root, "done").read_text(encoding="utf-8"))
        self.assertEqual(done["projects"], [str(project) for project in projects])
        self.assertEqual(done["projects_migrated"], len(done["projects"]))

    # The same seed under `hive update`: Rust `a_done_marker_over_a_development_base_heals_on_the_next_update`
    # (project_upgrade.rs). A successful `hive update` here would need a full user install.
    def test_done_marker_over_a_development_ledger_heals_on_a_command_in_the_project(self) -> None:
        """U2 (OV170-099): an ordinary command run in the project converts it (only that
        project is checked, with `stat` calls); a command elsewhere leaves it for later."""
        root, project = self.seed_dev_ledger_done("dev-ledger-command")
        elsewhere = subprocess.run(
            [str(self.hive_binary), "migration", "guide", "--output", "json"],
            cwd=self.work_root, check=False, text=True, capture_output=True, env=self.environment(root))
        self.assertEqual(elsewhere.returncode, 0, elsewhere.stderr)
        self.assertFalse((project / ".hive/project.toml").exists(), "only the current project is checked")
        result = subprocess.run(
            [str(self.hive_binary), "migration", "guide", "--output", "json"],
            cwd=project, check=False, text=True, capture_output=True, env=self.environment(root))
        self.assertEqual(result.returncode, 0, result.stderr)
        json.loads(result.stdout)
        self.assert_current_structure(project)
        self.assert_done_lists(root, [project])
        self.assertIn(project.name, result.stderr)
        before = snapshot_tree(project)
        again = subprocess.run(
            [str(self.hive_binary), "migration", "guide", "--output", "json"],
            cwd=project, check=False, text=True, capture_output=True, env=self.environment(root))
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual(snapshot_tree(project), before, "a second command changes nothing")

    USER_LINE = "\nUser line kept by every conversion.\n"
    USER_EDITED = ".agents/skills/knowledge-recall/SKILL.md"

    def old_development_project(self, name: str, version: str = "0.14.0") -> Path:
        """OV170-100: the real-PC shape. A base a 0.17.0 development build wrote (product 0.17.0,
        no package_version) whose inventory is an OLDER release's (here the real `version`
        project), in the old structure, with a local edit to one listed file and a user file."""
        project = self.predecessor(version, name)
        stale = load_script("update-matrix/stale_state.py")
        ledger = project / ".hive/config/project-base.json"
        document = json.loads(ledger.read_bytes())
        self.assertNotEqual(document["product_version"], PRODUCT_VERSION)
        changed = stale.development_ledger(document, PRODUCT_VERSION)
        ledger.write_bytes(stale.canonical_json(changed) + b"\n")
        self.assertIn(self.USER_EDITED, [entry["path"] for entry in changed["files"]])
        # The development build also wrote its Skill provider record for 0.17.0, unbound to a
        # package (the real-PC shape); the knowledge folder stays as the older release left it.
        providers = project / ".hive/config/skill-providers.json"
        record = json.loads(providers.read_bytes())
        record["product_version"] = PRODUCT_VERSION
        providers.write_bytes(json.dumps(record, separators=(",", ":")).encode("utf-8") + b"\n")
        self.assertTrue((project / ".hive/knowledge/Wiki/index.md").is_file())
        with (project / self.USER_EDITED).open("a", encoding="utf-8", newline="\n") as handle:
            handle.write(self.USER_LINE)
        (project / "notes.md").write_bytes(b"user notes\r\n")
        self.git(project, "add", "-A")
        self.git(project, "commit", "--quiet", "-m", "development build base")
        return project

    def test_an_older_inventory_development_base_converts_and_keeps_user_bytes(self) -> None:
        """U2 (OV170-100): a development-build base whose inventory differs from this binary
        converts like a project with no base: files that still equal that base take the new
        bytes, every other file keeps its bytes. It never fails only for the inventory."""
        project = self.old_development_project("old-dev-base")
        edited = (project / self.USER_EDITED).read_bytes()
        root = self.user_root(project)
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("did not convert", result.stderr)
        self.assert_current_structure(project)
        self.assertEqual((project / self.USER_EDITED).read_bytes(), edited, "the user edit stays")
        self.assertEqual((project / "notes.md").read_bytes(), b"user notes\r\n")
        self.assertFalse(self.marker(root, "pending").exists(), result.stderr)
        self.assertTrue(self.marker(root, "done").is_file())
        before = snapshot_tree(project)
        again = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual(snapshot_tree(project), before, "a second run changes nothing")

    def test_a_project_without_a_base_and_a_development_provider_record_rebuilds(self) -> None:
        """U2 (OV170-100): the rebuild path. Its disposable render is not this project (other
        settings and Skill providers), so its base is written unbound and the sync after the
        merge never needs the two Skill sets to match: plugin Skills are no mismatch."""
        project = self.old_development_project("no-base-rebuild")
        (project / ".hive/config/project-base.json").unlink()
        self.git(project, "add", "-A")
        self.git(project, "commit", "--quiet", "-m", "no base")
        edited = (project / self.USER_EDITED).read_bytes()
        root = self.user_root(project)
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("did not convert", result.stderr)
        self.assert_current_structure(project)
        self.assertEqual((project / self.USER_EDITED).read_bytes(), edited, "the user edit stays")
        self.assertEqual((project / "notes.md").read_bytes(), b"user notes\r\n")
        before = snapshot_tree(project)
        again = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual(snapshot_tree(project), before, "a second run changes nothing")

    def test_read_only_commands_never_convert(self) -> None:
        """U2 (OV170-100): `update --check`, `--version`, `doctor` and the per-prompt hook
        (`knowledge prompt-context`) only look: no migration marker, no project write, no backup."""
        project = self.old_development_project("read-only")
        root = self.user_root(project)
        before = snapshot_tree(project)
        hook = json.dumps({"prompt": "hello", "cwd": str(project), "hook_event_name": "UserPromptSubmit"})
        for command, stdin in [
            (["update", "--check", "--user-root", str(root), "--output", "json"], ""),
            (["update", "--user-root", str(root), "--check", "--output", "json"], ""),
            (["--version"], ""),
            (["doctor"], ""),
            (["doctor", "--target", str(project)], ""),
            (["knowledge", "prompt-context", "--stdin-json"], hook),
        ]:
            with self.subTest(command=command):
                subprocess.run([str(self.hive_binary), *command], cwd=project, check=False, text=True,
                               capture_output=True, input=stdin, env=self.environment(root), timeout=60)
                self.assertFalse((root / ".hive/migrations").exists(), command)
                self.assertFalse((root / "hive-backups").exists(), command)
                self.assertEqual(snapshot_tree(project), before, command)

    def test_one_failing_project_leaves_the_others_converted(self) -> None:
        """U2 (OV170-100): one project that cannot convert (its `project.lock` is a folder) is
        put back exactly as it was and recorded as failed; the other projects still convert."""
        good = self.old_development_project("converts")
        broken = self.predecessor("0.16.1", "cannot-convert")
        (broken / ".hive/project.lock").mkdir()
        (broken / ".hive/project.lock/keep").write_text("x", encoding="utf-8")
        before = snapshot_tree(broken)
        root = self.user_root(good, broken)
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_current_structure(good)
        self.assertEqual(snapshot_tree(broken), before, "a failed conversion leaves no partial write")
        self.assertFalse(self.marker(root, "done").exists())
        pending = json.loads(self.marker(root, "pending").read_text(encoding="utf-8"))
        self.assertEqual(pending["status"], "failed")
        self.assertEqual([entry["project"] for entry in pending["failed"]], [str(broken)])
        self.assertEqual(pending["pending_projects"], [str(broken)])
        self.assertIn(good.name, result.stderr)

    def test_a_project_left_unconverted_keeps_the_run_pending(self) -> None:
        """U2: no done marker while a registered project still needs conversion; the pending
        marker names it."""
        stopped = self.predecessor("0.9.1", "pending-merge")
        root = self.user_root(stopped)
        self.start_pending(root)
        (stopped / ".git/MERGE_HEAD").write_text(
            subprocess.run(["git", "rev-parse", "HEAD"], cwd=stopped, check=True, capture_output=True,
                           text=True).stdout, encoding="utf-8")
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.marker(root, "done").exists())
        pending = json.loads(self.marker(root, "pending").read_text(encoding="utf-8"))
        self.assertEqual(pending["pending_projects"], [str(stopped)])

    def test_current_installation_is_never_touched(self) -> None:
        """U2: a converted installation (done marker) is neither read nor written again. Old
        project structure left without any marker is converted; see the half-converted test."""
        project = self.predecessor("0.16.1", "untouched")
        root = self.user_root(project, wiki=True)
        self.start_pending(root)
        converted = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(converted.returncode, 0, converted.stderr)
        self.assert_catalog(root, [project])
        before_root, before = snapshot_tree(root), snapshot_tree(project)
        result = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(snapshot_tree(root), before_root)
        self.assertEqual(snapshot_tree(project), before)

    def test_mixed_version_root_converts_once_and_keeps_newer_files(self) -> None:
        """U3/U9 (다): one user root holds user data of different versions, older and newer than
        this Hive. One command converts every project, keeps every user value and leaves a file
        of a newer version byte for byte; a second run changes nothing."""
        corpus = REPOSITORY_ROOT / "tests/fixtures/schema-corpus"
        projects = [self.predecessor("0.16.1", "mixed-0161"), self.predecessor("0.9.1", "mixed-091")]
        root = self.user_root(*projects)
        config = root / ".hive/config"
        # Older user data: user setup v1 and a v0 user roster with the old [gods] table.
        shutil.copyfile(corpus / "user-setup/v1/0.13-operational.yml", config / "user-setup.yml")
        shutil.copyfile(corpus / "roster/v0/0.16-gods-table.toml", root / ".hive/roster.toml")
        # The 0.16.1 project roster is v0 too, the 0.9.1 project answers are v1.
        shutil.copyfile(corpus / "roster/v0/0.16-gods-table.toml", projects[0] / ".hive/roster.toml")
        # Newer than this Hive: written by a later version, read only.
        newer = {config / "folder-workspaces.toml": b"schema_version = 99\nfuture_choice = 'kept'\n",
                 projects[1] / ".hive/roster.toml": b"schema_version = 99\n[future]\nkept = true\n"}
        for path, content in newer.items():
            path.write_bytes(content)
        kept = {path: path.read_bytes() for path in (
            config / "user-setup.yml", root / ".hive/roster.toml",
            projects[0] / ".hive/setup-answers.yml", projects[1] / ".hive/setup-answers.yml")}
        self.start_pending(root)

        first = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(first.returncode, 0, first.stderr)
        json.loads(first.stdout)
        self.assertTrue(self.marker(root, "done").is_file(), first.stderr)
        for project in projects:
            self.assert_current_structure(project)
        # The project upgrade renames the old table exactly as the Rust migration link does
        # (`upgrade::migration_chain`, expected file of the same sample).
        self.assertEqual((projects[0] / ".hive/roster.toml").read_bytes(),
                         (corpus / "roster/expected/v0/0.16-gods-table.toml").read_bytes())
        for path, content in newer.items():
            self.assertEqual(path.read_bytes(), content, f"{path.name}: a newer file stays byte for byte")
        # Files no rewrite joins to the next version keep their bytes and every user value
        # (`KEPT_AS_WRITTEN` in `upgrade::migration_chain`). The user roster is renamed by the
        # user-level `hive update`, which this root without an installed host does not run.
        for path, content in kept.items():
            self.assertEqual(path.read_bytes(), content, f"{path}: user data keeps its bytes")
        # ADR-0031 (Q5): the first-run report lists the readable old-format files once with the
        # command that prints the AI agent prompt; the done marker keeps the list and the prompt.
        listed = ["~/.hive/config/user-setup.yml", "~/.hive/roster.toml",
                  "mixed-0161/.hive/roster.toml", "mixed-091/.hive/setup-answers.yml"]
        self.assertIn("hive migration old-formats", first.stderr)
        for label in listed:
            self.assertIn(label, first.stderr)
        old_formats = json.loads(self.marker(root, "done").read_text(encoding="utf-8"))["old_formats"]
        self.assertEqual(sorted(entry["path"] for entry in old_formats["files"]), sorted(listed))
        self.assertNotIn(str(root), old_formats["agent_prompt"])
        self.assertNotIn("mixed-091/.hive/roster.toml", first.stderr, "a newer roster is not old")

        before_root, before = snapshot_tree(root), {project: snapshot_tree(project) for project in projects}
        second = self.run_hive(root, "migration", "guide", "--output", "json")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertNotIn(f"Hive {PRODUCT_VERSION}", second.stderr)
        self.assertEqual(snapshot_tree(root), before_root, "a second run changes nothing in the user root")
        for project in projects:
            self.assertEqual(snapshot_tree(project), before[project], f"{project.name}: a second run changes nothing")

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
                    *[f"0.15.{n}" for n in range(4)], "0.16.0", "0.16.1",
                    # OV170-103: the 0.17.0 form adds the optional handoff protocol number.
                    "0.17.0"]
        self.assertEqual(sorted(parents), sorted(expected))
        self.assertEqual(len(parents), 26)

    def test_schema_corpus_check_passes(self) -> None:
        """U3: every old-format sample reads in this program and none was deleted."""
        result = subprocess.run([sys.executable, "scripts/check-schema-corpus.py", "--output", "json"],
                                cwd=REPOSITORY_ROOT, check=False, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(json.loads(result.stdout)["failures"], [])

    def test_schema_corpus_check_names_unlisted_registry_entries(self) -> None:
        """U3: versioned user data in the state registry is a sample kind or a pending item, once."""
        spec = importlib.util.spec_from_file_location(
            "check_schema_corpus", REPOSITORY_ROOT / "scripts/check-schema-corpus.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        inventory = json.loads((module.CORPUS / "inventory.json").read_text(encoding="utf-8"))
        self.assertEqual(module.check_registry(inventory), [])
        registered = module.versioned_user_entries()
        self.assertIn(".hive/config/user-setup.yml", registered)
        self.assertNotIn(".hive/knowledge/", registered)
        dropped = inventory["pending"][0]["registry"]
        inventory["pending"] = inventory["pending"][1:] + [
            {"registry": ".hive/not-registered.json", "reason": "test"},
            {"registry": ".hive/config/user-setup.yml", "reason": "test"},
        ]
        failures = module.check_registry(inventory)
        self.assertEqual(sorted(failures), sorted([
            ".hive/config/user-setup.yml: listed more than once in inventory.json",
            f"{dropped}: versioned user data in STATE_REGISTRY needs a corpus kind or a pending item",
            ".hive/not-registered.json: not a versioned user-data entry of STATE_REGISTRY",
        ]))


class HistoricalHandoffRuns(Phase1CliTestCase):
    """U7/U9 (나): every historical handoff form runs, not only parses, and gives the action,
    status and exit number its form file expects. Each form runs on its own disposable user
    root after an install and a user setup, with fake Codex and Claude hosts and no network."""

    def setUp(self) -> None:
        super().setUp()
        from tests.conformance.integration import test_project_lifecycle as lifecycle

        self.lifecycle = lifecycle.ProjectLifecycleConformance
        self.fake_bin = self.work_root / "fake-bin"
        self.fake_bin.mkdir()
        self.host_log = self.work_root / "host-commands.jsonl"
        for host in ("codex", "claude"):
            self.lifecycle._write_fake_host(self, host)

    def environment(self, user_root: Path) -> dict[str, str]:
        environment = {key: value for key, value in os.environ.items() if not key.startswith("HIVE_")}
        environment.update({
            "PATH": str(self.fake_bin) + os.pathsep + environment.get("PATH", ""),
            # The fake hosts keep their state beside the log: one log for each user root, so
            # that forms can run side by side.
            "HIVE_TEST_HOST_LOG": f"{self.host_log}.{user_root.name}", "HIVE_TEST_USER_ROOT": str(user_root),
            "USERPROFILE" if os.name == "nt" else "HOME": str(user_root),
        })
        return environment

    def installed_root(self, name: str) -> Path:
        """A user root after `install` for both hosts and a user setup, as a parent leaves it."""
        root = self.work_root / name
        root.mkdir()
        environment = self.environment(root)
        for host in ("codex", "claude"):
            installed = subprocess.run(
                [str(self.hive_binary), "install", "--scope", "user", "--host", host, "--user-root",
                 str(root), "--apply", "--output", "json"],
                check=False, text=True, encoding="utf-8", capture_output=True, env=environment)
            self.assertEqual(installed.returncode, 0, installed.stdout + installed.stderr)
        answers = self.lifecycle.write_user_setup_answers(self, f"answers-{name}", hosts=["codex", "claude"])
        applied = subprocess.run(
            [str(self.hive_binary), "setup", "--scope", "user", "--answers", str(answers), "--user-root",
             str(root), "--apply", "--output", "json"],
            check=False, text=True, encoding="utf-8", capture_output=True, env=environment)
        self.assertEqual(applied.returncode, 0, applied.stdout + applied.stderr)
        return root

    def run_form(self, arguments: list[str], root: Path, *, terminal: bool) -> tuple[int, dict]:
        command = [str(self.hive_binary), *[argument.replace("{user_root}", str(root)) for argument in arguments]]
        if not terminal:
            process = subprocess.run(command, check=False, text=True, encoding="utf-8", capture_output=True,
                                     stdin=subprocess.DEVNULL, env=self.environment(root), timeout=300)
            return process.returncode, json.loads(process.stdout)
        return self.run_in_terminal(command, root)

    def run_in_terminal(self, command: list[str], root: Path) -> tuple[int, dict]:
        """Standard input and error on a pseudo-terminal, as a person's terminal; every question
        is answered with Enter (its default). Standard output stays the JSON result."""
        import pty
        import threading

        primary, secondary = pty.openpty()
        process = subprocess.Popen(command, stdin=secondary, stderr=secondary, stdout=subprocess.PIPE,
                                   text=True, encoding="utf-8", env=self.environment(root))
        os.close(secondary)
        screen = bytearray()

        def answer() -> None:
            try:
                while chunk := os.read(primary, 65536):
                    screen.extend(chunk)
                    if screen.rstrip(b" ").endswith(b">"):
                        os.write(primary, b"\r")
                        screen.extend(b"\n")
            except OSError:
                pass

        reader = threading.Thread(target=answer, daemon=True)
        reader.start()
        try:
            stdout, _ = process.communicate(timeout=300)
        finally:
            if process.poll() is None:
                process.kill()
                process.communicate()
            os.close(primary)
        self.assertTrue(stdout.strip(), screen.decode("utf-8", "replace")[-2000:])
        return process.returncode, json.loads(stdout)

    def test_every_historical_handoff_form_runs_to_its_expected_result(self) -> None:
        ran = 0
        # Each run has its own user root, and almost all the time is spent in `hive` processes:
        # the runs start side by side, one per processor, and each form is checked in order.
        with ThreadPoolExecutor(max_workers=os.cpu_count() or 1) as pool:
            def start(arguments: list[str], name: str, terminal: bool):
                return pool.submit(lambda: self.run_form(arguments, self.installed_root(name), terminal=terminal))

            rows = []
            for path in sorted((REPOSITORY_ROOT / "tests/fixtures/handoff-forms").glob("*.json")):
                for index, form in enumerate(json.loads(path.read_text(encoding="utf-8"))["forms"]):
                    arguments = form["arguments"]
                    terminal = arguments[arguments.index("--interaction") + 1] == "terminal" \
                        if "--interaction" in arguments else False
                    name = f"{path.stem}-{index}"
                    # Without a terminal the same form gives the contracted unfinished row.
                    no_terminal = start(arguments, name + "-no-tty", False) if terminal else None
                    # No pseudo-terminal on Windows: the terminal row runs on Linux and macOS.
                    complete = None if terminal and os.name == "nt" else start(arguments, name, terminal)
                    rows.append((f"{path.stem}[{index}]", form["expected"], no_terminal, complete))
            for label, expected, no_terminal, complete in rows:
                with self.subTest(form=label):
                    if no_terminal is not None:
                        code, result = no_terminal.result()
                        self.assertEqual((code, result["action"], result["status"], result["code"]),
                                         (2, expected["action"], "needs-input", "hive.update-input-pending"))
                        if complete is None:
                            ran += 1
                            continue
                    code, result = complete.result()
                    self.assertEqual(code, result["exit_code"], result)
                    self.assertEqual(
                        {"action": result["action"], "status": result["status"], "exit_code": code},
                        expected, result.get("message"))
                    ran += 1
        self.assertEqual(ran, 10)


USER_PROJECTION = ".hive/install/user-projection.json"
DAMAGE_KINDS = {
    "broken-bytes": b"{{{ damaged \x00\xff",
    "foreign-document": b"not: [what, hive, wrote\n",
    "empty": b"",
}


class DamagedDerivedStateNeverStopsTheUpdate(HistoricalHandoffRuns):
    """U4 (OV170-088): damage to derived state never stops the update or an ordinary command.

    The targets come from the state registry: every derived file a real install and user setup
    wrote, plus every derived file path the product code names. Nothing is excluded."""

    # The parent's own test runs once, in the parent.
    test_every_historical_handoff_form_runs_to_its_expected_result = None

    def derived_targets(self, root: Path) -> list[str]:
        check = load_script("check-state-registry.py")
        entries = check.registry_entries(ROOT)

        def derived(path: str) -> bool:
            owner = max((entry for entry in entries
                         if path == entry[0] or (entry[0].endswith("/") and path.startswith(entry[0]))),
                        key=lambda entry: len(entry[0]), default=None)
            return owner is not None and owner[1] == "derived"

        written = sorted(path.relative_to(root).as_posix() for path in (root / ".hive").rglob("*")
                         if path.is_file())
        named = sorted({item["path"] for item in check.constants(ROOT)
                        if "." in item["path"].rsplit("/", 1)[-1][1:]})
        return [path for path in dict.fromkeys(written + named)
                if derived(path)]

    def test_an_update_finishes_over_damaged_derived_state(self) -> None:
        root = self.installed_root("damaged-derived")
        targets = self.derived_targets(root)
        for required in (".hive/config/user-active-skills.yml", ".hive/config/user-setup-progress.yml",
                         PROGRESS, ".hive/migrations/0.17.0.done", ".hive/install/host-packages.json",
                         ".hive/install/codex.json", ".hive/install/claude.json", USER_PROJECTION,
                         ".hive/index/rag-dirty.json", ".hive/index/rag-generation.json",
                         ".hive/index/.knowledge.lock"):
            self.assertIn(required, targets)
        self.assertGreaterEqual(len(targets), 40, targets)
        complete = ["__complete-user-update", "--user-root", "{user_root}", "--interaction",
                    "non-interactive", "--protocol", "1"]
        ordinary = ["knowledge", "subjects", "list", "--user-root", "{user_root}", "--output", "json"]
        for kind, data in DAMAGE_KINDS.items():
            with self.subTest(damage=kind):
                for relative in targets:
                    path = root / relative
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(data)
                for arguments in (complete, ordinary, complete):
                    code, result = self.run_form(arguments, root, terminal=False)
                    self.assertEqual(code, 0, result)
                    self.assertEqual(result["status"], "success", result)


class DamagedUserProjectionRecordHeals(HistoricalHandoffRuns):
    """OV170-325: a damaged or missing `user-projection.json` is rebuilt by every command that
    refreshes Hive, whatever state the global guidance files are in. The user's bytes outside
    the Hive block and a user line in the Hive directive stay."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    START, END = b"<!-- AIGENT-HIVE:USER:START -->", b"<!-- AIGENT-HIVE:USER:END -->\n"
    ABOVE, BELOW = b"# My rules\r\n\r\nkeep  me\n\n", b"\nmy tail\n\nno newline at the end"
    GUIDANCE = (".claude/CLAUDE.md", ".codex/AGENTS.md")
    DIRECTIVE = ".agents/directives/00-hive-user.md"
    UPDATE = ["__complete-user-update", "--user-root", "{user_root}", "--interaction",
              "non-interactive", "--protocol", "1"]
    INSTALL = ["install", "--scope", "user", "--hosts", "codex,claude", "--user-root", "{user_root}",
               "--apply", "--output", "json"]
    ORDINARY = ["knowledge", "subjects", "list", "--user-root", "{user_root}", "--output", "json"]

    @staticmethod
    def damage(record: Path, kind: str) -> None:
        content = record.read_bytes()
        record.unlink()
        if kind == "cut":
            record.write_bytes(content[:len(content) // 2])
        elif kind == "empty":
            record.write_bytes(b"")
        elif kind == "foreign":
            record.write_bytes(b"[1, 2]\n")
        elif kind == "folder":
            record.mkdir()
            (record / "note.txt").write_bytes(b"mine")
        elif kind == "interrupted":
            claim = record.parent.parent.parent / claim_folder(USER_PROJECTION)
            claim.mkdir()
            (claim / "claimed.bin").write_bytes(content)
            (claim / "replacement.bin").write_bytes(b"{}")

    def guidance(self, block: bytes, state: str) -> bytes:
        body = block[len(self.START):-len(self.END)]
        middle = {
            "block": block,
            "no block": b"",
            "no end marker": self.START + body,
            "two blocks": block + block,
            "edited block": self.START + body + b"- my own line\n" + self.END,
        }[state]
        return self.ABOVE + middle + self.BELOW

    def check(self, *cases: tuple[str, str, list[str]]) -> None:
        root = self.installed_root(f"projection-{cases[0][0]}")
        for case in cases:
            self.check_case(root, *case)

    def check_case(self, root: Path, kind: str, state: str, command: list[str]) -> None:
        label = f"{kind}, {state}, {command[0]}"
        record = root / USER_PROJECTION
        blocks = {name: (root / name).read_bytes() for name in self.GUIDANCE}
        for name, content in blocks.items():
            blocks[name] = content[content.index(self.START):content.index(self.END) + len(self.END)]
            (root / name).write_bytes(self.guidance(blocks[name], state))
        note = b"\nMy own note stays.\n"
        directive = (root / self.DIRECTIVE).read_bytes().removesuffix(note) + note
        (root / self.DIRECTIVE).write_bytes(directive)
        self.damage(record, kind)
        if command is self.ORDINARY:
            # Hosts that still hold an older Hive make the first ordinary command update them.
            packages = root / ".hive/install/host-packages.json"
            note = json.loads(packages.read_bytes())
            for host in note["hosts"].values():
                host["package_version"] = "0.16.1"
            packages.write_bytes(json.dumps(note).encode("utf-8"))
        # A file without a block gets it at its end; any other state keeps the block's place.
        healed = [self.ABOVE + self.BELOW + b"\n" + block if state == "no block"
                  else self.guidance(block, "block") for block in blocks.values()]
        expected = [directive, *healed]
        records = []
        for _ in range(2):
            code, result = self.run_form(command, root, terminal=False)
            self.assertEqual((code, result["status"]), (0, "success"), f"{label}: {result}")
            self.assertEqual([(root / name).read_bytes() for name in (self.DIRECTIVE, *blocks)],
                             expected, label)
            records.append(record.read_bytes())
        self.assertEqual(json.loads(records[0])["schema_version"], 2, label)
        self.assertEqual(records[0], records[1], f"{label}: the second run changed the record")
        self.assertEqual(list((root / ".hive/install").glob(".hive-user-claim-*")), [], label)

    def test_every_refresh_rebuilds_the_record_and_keeps_user_bytes(self) -> None:
        # The record and the guidance files are repaired by separate code, so each damage meets
        # one guidance state. Rust tests cover every damage with every state of Hive's own files.
        cases = [("cut", "block", self.UPDATE), ("empty", "no block", self.UPDATE),
                 ("foreign", "no end marker", self.UPDATE), ("missing", "two blocks", self.INSTALL),
                 ("folder", "edited block", self.ORDINARY), ("interrupted", "no end marker", self.INSTALL)]
        with ThreadPoolExecutor(max_workers=3) as pool:
            for run in [pool.submit(self.check, *cases[at:at + 2]) for at in range(0, len(cases), 2)]:
                run.result()


@contextlib.contextmanager
def no_read_permission(root: Path, *relatives: str, stuck: bool = False):
    """Takes the permission to read files away and gives it back wherever Hive moved them, so the
    disposable folder can be deleted. A `stuck` file cannot be moved either: Windows denies (R),
    other systems also close its folder for changes."""
    folders = {(root / relative).parent for relative in relatives} if stuck and os.name != "nt" else set()
    modes = {root / relative: (root / relative).stat().st_mode & 0o777 for relative in relatives}

    def grant(path: Path) -> None:
        if os.name == "nt":
            allow = ["icacls", str(path), "/remove:d", "*S-1-1-0"]
            if subprocess.run(allow, check=False, capture_output=True).returncode != 0:
                # Denied (R) also hides the permissions from everyone but the owner. On a GitHub
                # runner the owner is the group of administrators, so take the file over first.
                subprocess.run(["takeown", "/F", str(path)], check=True, capture_output=True)
                subprocess.run(allow, check=True, capture_output=True)
        else:
            path.chmod(modes.get(path, 0o600) if path.stat().st_mode & 0o777 == 0 else path.stat().st_mode & 0o777)

    try:
        for relative in relatives:
            if os.name == "nt":
                # Everyone, by its language-neutral name; RD is the right to read the data.
                subprocess.run(["icacls", str(root / relative), "/deny",
                                f"*S-1-1-0:({'R' if stuck else 'RD'})"], check=True, capture_output=True)
            else:
                (root / relative).chmod(0)
        for folder in folders:
            folder.chmod(0o500)
        yield
    finally:
        for folder in folders:
            folder.chmod(0o700)
        moved = [path for path in (root / ".hive/quarantine").rglob("*") if path.is_file()]
        for path in [root / relative for relative in relatives] + moved:
            if stuck or path.exists():
                grant(path)


@unittest.skipIf(hasattr(os, "geteuid") and os.geteuid() == 0, "root reads files without permission")
class UnreadableRecordNeverStopsTheUpdate(HistoricalHandoffRuns):
    """OV170-394: a record of Hive that this account may not read is set aside unread and built
    again, and the result names it. A user's file is never set aside: the update refuses before
    any change and names the missing permission."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    UPDATE = DamagedUserProjectionRecordHeals.UPDATE
    RECORDS = (USER_PROJECTION, ".hive/install/codex.json", ".hive/install/claude.json",
               ".hive/config/user-active-skills.yml", PROGRESS, GUIDE)

    def test_every_record_is_set_aside_and_built_again(self) -> None:
        root = self.installed_root("no-permission")
        for relatives in [(USER_PROJECTION,), self.RECORDS]:
            with self.subTest(records=relatives):
                before = {relative: (root / relative).read_bytes() for relative in relatives}
                with no_read_permission(root, *relatives):
                    code, result = self.run_form(self.UPDATE, root, terminal=False)
                    self.assertEqual((code, result["status"]), (0, "success"), result)
                    skipped = {item["path"]: item for item in result["data"]["backup_skipped"]}
                    self.assertEqual(set(skipped), set(relatives))
                    for relative in relatives:
                        self.assertEqual(skipped[relative]["reason"], "no-permission")
                        self.assertIn(relative, result["message"])
                        self.assertTrue((root / relative).read_bytes(), relative)
                for relative, content in before.items():
                    self.assertEqual((root / skipped[relative]["moved_to"]).read_bytes(), content)
                self.assertEqual(json.loads((root / USER_PROJECTION).read_bytes())["schema_version"], 2)
                manifests = [json.loads(path.read_bytes())["skipped"]
                             for path in (root / "hive-backups").glob("update-*/manifest.json")]
                # The backup never holds the progress and the guide, so only the result names them.
                self.assertIn(sorted(set(relatives) - {PROGRESS, GUIDE}), [sorted(names) for names in manifests])
                code, result = self.run_form(self.UPDATE, root, terminal=False)
                self.assertEqual((code, result["status"]), (0, "success"), result)
                self.assertNotIn("backup_skipped", result["data"])

    def test_a_stuck_file_stops_only_an_update_that_needs_it(self) -> None:
        """OV170-423: `(R)` on Windows refuses reading and moving a file."""
        root = self.installed_root("stuck")
        others = lambda: {  # noqa: E731
            path.relative_to(root).as_posix(): path.read_bytes()
            for folder in (".hive/config", ".hive/install", ".claude", ".codex")
            for path in (root / folder).rglob("*") if path.is_file() and path.suffix != ".lock"}
        old = (root / GUIDE).read_bytes()
        with no_read_permission(root, GUIDE, stuck=True):
            for _ in range(2):
                code, result = self.run_form(self.UPDATE, root, terminal=False)
                self.assertEqual((code, result["status"]), (0, "success"), result)
                [left] = result["data"]["backup_skipped"]
                self.assertEqual((left["path"], left["moved_to"]), (GUIDE, None))
                self.assertIn("os error", left["move_error"])
                self.assertIn(GUIDE, result["message"])
                _, doctor = self.run_form(["doctor", "--output", "json"], root, terminal=False)
                self.assertEqual(doctor["data"]["unreadable_files"], [GUIDE])
                self.assertIn(GUIDE, doctor["next_action"])
        _, doctor = self.run_form(["doctor", "--output", "json"], root, terminal=False)
        self.assertEqual(doctor["data"]["unreadable_files"], [])
        self.assertEqual((root / GUIDE).read_bytes(), old)
        for relative in (USER_PROJECTION, ".hive/install/codex.json"):
            with self.subTest(file=relative):
                before = others()
                with no_read_permission(root, relative, stuck=True):
                    code, result = self.run_form(self.UPDATE, root, terminal=False)
                    self.assertNotEqual(code, 0, result)
                    self.assertIn(relative, result["next_action"])
                    self.assertRegex(result["next_action"], "permission|권한")
                self.assertEqual(others(), before)
        code, result = self.run_form(self.UPDATE, root, terminal=False)
        self.assertEqual((code, result["status"]), (0, "success"), result)
        self.assertNotIn("backup_skipped", result["data"])

    def test_a_user_file_is_never_set_aside(self) -> None:
        root = self.installed_root("no-permission-user")
        for relative in (".hive/config/user-setup.yml", ".claude/CLAUDE.md"):
            with self.subTest(file=relative):
                with no_read_permission(root, relative):
                    code, result = self.run_form(self.UPDATE, root, terminal=False)
                    self.assertNotEqual(code, 0, result)
                    self.assertIn(relative, result["next_action"])
                    self.assertRegex(result["next_action"], "permission|권한")
                    self.assertNotIn("backup restore", result["next_action"])
                self.assertFalse((root / ".hive/quarantine").exists())
                code, result = self.run_form(self.UPDATE, root, terminal=False)
                self.assertEqual((code, result["status"]), (0, "success"), result)


class DamagedPluginFolderHeals(HistoricalHandoffRuns):
    """OV170-344: whatever blocks a file of `.hive/marketplaces/`, the next update or install
    moves it to `.hive/quarantine/` and puts Hive's files back."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    PLUGIN = ".hive/marketplaces/claude/plugins/aigent-hive"
    SKILL = f"{PLUGIN}/skills/product-update/SKILL.md"
    UPDATE = DamagedUserProjectionRecordHeals.UPDATE
    INSTALL = DamagedUserProjectionRecordHeals.INSTALL

    def test_every_blocked_place_is_cleared(self) -> None:
        cases = [
            ("folder", self.SKILL, self.UPDATE),
            ("folder", f"{self.PLUGIN}/.claude-plugin/plugin.json", self.INSTALL),
            ("folder", ".hive/marketplaces/claude/.claude-plugin/marketplace.json", self.UPDATE),
            ("file", f"{self.PLUGIN}/skills", self.UPDATE),
            ("file", ".hive/marketplaces/claude", self.INSTALL),
            ("file", ".hive/marketplaces", self.UPDATE),
        ]
        root = self.installed_root("plugin-folder")
        marketplaces = root / ".hive/marketplaces"
        for number, (kind, relative, command) in enumerate(cases, start=1):
            with self.subTest(kind=kind, path=relative, command=command[0]):
                healthy = snapshot_tree(marketplaces)
                note = f"mine {number}".encode()
                path = root / relative
                if path.is_dir():
                    shutil.rmtree(path)
                else:
                    path.unlink()
                if kind == "folder":
                    path.mkdir()
                    (path / "note.txt").write_bytes(note)
                else:
                    path.write_bytes(note)
                code, result = self.run_form(command, root, terminal=False)
                self.assertEqual((code, result["status"]), (0, "success"), result)
                self.assertEqual(result["data"]["plugin_folder_recovery"][0]["moved"][0]["path"], relative)
                self.assertEqual(snapshot_tree(marketplaces), healthy)
                kept = [file.read_bytes() for file in (root / ".hive/quarantine").rglob("*") if file.is_file()]
                self.assertIn(note, kept)
                code, result = self.run_form(command, root, terminal=False)
                self.assertEqual((code, result["status"]), (0, "success"), result)
                self.assertNotIn("plugin_folder_recovery", result.get("data") or {})


class UserFileWhereANewHiveFileBelongs(HistoricalHandoffRuns):
    """OV170-357: a file, folder or parent file that the user made where this version ships a new
    file never stops the update. The user's content is saved and Hive's file is installed."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    NEW = "skills/wrap-up/SKILL.md"
    UPDATE = DamagedUserProjectionRecordHeals.UPDATE
    INSTALL = ["update", "--scope", "user", "--hosts", "codex,claude", "--user-root", "{user_root}", "--apply"]

    def forget(self, root: Path, host: str) -> bytes:
        """Makes `host`'s install look like a release that did not ship the Skill yet."""
        record = root / f".hive/install/{host}.json"
        manifest = json.loads(record.read_bytes())
        folder = f".hive/marketplaces/{host}/plugins/aigent-hive/skills/wrap-up/"
        shipped = (root / folder / "SKILL.md").read_bytes()
        entries = [entry for entry in manifest["entries"] if not entry["path"].startswith(folder)]
        self.assertLess(len(entries), len(manifest["entries"]))
        packaged = "".join(
            f"{entry['path']}\0{entry['digest']}\n" for entry in entries
            if entry["ownership"] in ("immutable-plugin-package", "host-skill-projection", "host-adapter-metadata"))
        source = "sha256:" + hashlib.sha256(packaged.encode()).hexdigest()
        head = "\0".join([host, manifest["product_version"], manifest["host_version_range"],
                          manifest["guidance_path"], source]) + "\n"
        rows = "".join("\0".join([
            entry["path"], entry["digest"], "1" if entry["executable"] else "0",
            "-" if entry["unix_mode"] is None else f"{entry['unix_mode']:o}", entry["ownership"]]) + "\n"
            for entry in entries)
        manifest.update(entries=entries, source_release_digest=source,
                        plan_digest="sha256:" + hashlib.sha256((head + rows).encode()).hexdigest())
        record.write_text(json.dumps(manifest), encoding="utf-8")
        shutil.rmtree(root / folder)
        return shipped

    def test_the_update_finishes_for_one_host_and_for_every_host(self) -> None:
        root = self.installed_root("new-file")
        for number, hosts in enumerate((("claude",), ("codex", "claude")), start=1):
            with self.subTest(hosts=hosts):
                shipped, mine = {}, {}
                for host in hosts:
                    shipped[host] = self.forget(root, host)
                    path = root / f".hive/marketplaces/{host}/plugins/aigent-hive/{self.NEW}"
                    path.parent.mkdir()
                    mine[host] = f"my own {host} notes {number}\n".encode()
                    path.write_bytes(mine[host])
                for _ in range(2):
                    code, result = self.run_form(self.UPDATE, root, terminal=False)
                    self.assertEqual((code, result["status"]), (0, "success"), result)
                    self.assertNotIn("unverified_hosts", result["data"], result)
                    self.assertTrue(result["data"]["help_url"].endswith("#conflict"), result)
                    named = [file["path"] for file in result["data"]["user_edits"]["files"]]
                    for host in hosts:
                        relative = f".hive/marketplaces/{host}/plugins/aigent-hive/{self.NEW}"
                        self.assertEqual((root / relative).read_bytes(), shipped[host])
                        self.assertIn(relative, named)
                        copies = [copy.read_bytes() for copy in (root / ".hive/backups/user-edits").iterdir()]
                        self.assertIn(mine[host], copies)

    def test_a_direct_update_says_the_same_in_text_and_json(self) -> None:
        root = self.installed_root("new-file-direct")
        for host in ("codex", "claude"):
            self.forget(root, host)
            folder = root / f".hive/marketplaces/{host}/plugins/aigent-hive/skills/wrap-up"
            folder.mkdir()
            (folder / "SKILL.md").write_bytes(b"mine\n")
        command = [argument.replace("{user_root}", str(root)) for argument in self.INSTALL]
        text = subprocess.run([str(self.hive_binary), *command], check=False, text=True, encoding="utf-8",
                              capture_output=True, stdin=subprocess.DEVNULL, env=self.environment(root), timeout=300)
        self.assertEqual(text.returncode, 0, text.stdout + text.stderr)
        code, result = self.run_form([*self.INSTALL, "--output", "json"], root, terminal=False)
        self.assertEqual(code, 0, result)
        self.assertIn(result["data"]["help_url"], text.stdout)
        self.assertEqual(len(result["data"]["user_edits"]["files"]), 2)
        for file in result["data"]["user_edits"]["files"]:
            self.assertIn(file["path"], text.stdout)

    def test_a_blocked_place_of_a_new_file_is_cleared(self) -> None:
        root = self.installed_root("new-file-blocked")
        for kind in ("folder", "file"):
            with self.subTest(kind=kind):
                shipped = self.forget(root, "claude")
                skill = root / ".hive/marketplaces/claude/plugins/aigent-hive/skills/wrap-up"
                if kind == "folder":
                    (skill / "SKILL.md").mkdir(parents=True)
                    (skill / "SKILL.md/note.txt").write_bytes(b"mine")
                else:
                    skill.write_bytes(b"mine")
                code, result = self.run_form(self.UPDATE, root, terminal=False)
                self.assertEqual((code, result["status"]), (0, "success"), result)
                self.assertNotIn("unverified_hosts", result["data"], result)
                self.assertEqual((skill / "SKILL.md").read_bytes(), shipped)


class UnusualUserDirectiveNeverStopsTheUpdate(HistoricalHandoffRuns):
    """OV170-344: a global directive that is not UTF-8 text, and a record of 0.7.0 or 0.9.0 that
    no longer fits the saved settings, never stop the update."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    DIRECTIVE = DamagedUserProjectionRecordHeals.DIRECTIVE
    UPDATE = DamagedUserProjectionRecordHeals.UPDATE

    def update(self, root: Path) -> None:
        for _ in range(2):
            code, result = self.run_form(self.UPDATE, root, terminal=False)
            self.assertEqual((code, result["status"]), (0, "success"), result)

    def test_text_in_another_encoding(self) -> None:
        root = self.installed_root("directive-encoding")
        path = root / self.DIRECTIVE
        original = path.read_bytes()
        mine = original + b"- my own rule\n"
        cases = {
            "a line in another encoding": (original + b"- \xb3\xbb\xb0\xa1\n",) * 2,
            "UTF-16": (b"\xff\xfe" + mine.decode("utf-8").encode("utf-16-le"), mine),
            "binary": (b"{{{ damaged \x00\xff", original),
        }
        for name, (stored, expected) in cases.items():
            with self.subTest(name):
                path.write_bytes(stored)
                self.update(root)
                self.assertEqual(path.read_bytes(), expected)
                if stored != expected:
                    copies = [copy.read_bytes() for copy in
                              (root / "hive-backups").glob(f"*/files/{self.DIRECTIVE}")]
                    self.assertIn(stored, copies)

    def test_a_record_of_an_old_release_that_does_not_fit_the_settings(self) -> None:
        root = self.installed_root("older-record")
        path, record = root / self.DIRECTIVE, root / USER_PROJECTION
        current = path.read_bytes()
        older = current + b"- An earlier Hive rule that this release replaced.\n"
        for version in ("0.7.0", "0.9.0"):
            for note in (b"", b"\nMy own note stays.\n"):
                with self.subTest(version=version, edited=bool(note)):
                    entries = json.loads(record.read_bytes())["entries"]
                    for entry in entries:
                        if entry["path"] == self.DIRECTIVE:
                            entry["digest"] = "sha256:" + hashlib.sha256(older).hexdigest()
                    record.write_text(json.dumps({
                        "schema_version": 1, "product_version": version,
                        "setup_digest": "sha256:" + "0" * 64, "entries": entries}), encoding="utf-8")
                    path.write_bytes(older + note)
                    self.update(root)
                    self.assertEqual(json.loads(record.read_bytes())["schema_version"], 2)
                    # An unchanged file is Hive's and gets the new text; an edited one stays.
                    self.assertEqual(path.read_bytes(), older + note if note else current)


class UserNotesNeverStopHive(HistoricalHandoffRuns):
    """OV170-361: any file a user leaves in the knowledge folders keeps its bytes, and install,
    setup, update and the knowledge commands finish without it. Rust tests cover every shape."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    WIKI = ".hive/knowledge/Wiki"
    CLAIMS = ".hive/knowledge/Claims"
    NOTES = {
        f"{WIKI}/plain.md": (b"# My note\n", "no-header"),
        f"{WIKI}/empty.md": (b"", "empty"),
        f"{WIKI}/broken.md": (b"---\nid: [a\n---\nbody\n", "broken-header"),
        f"{WIKI}/binary.md": (bytes(range(256)), "not-text"),
        f"{CLAIMS}/user-root/plain.md": (b"# My note\n", "no-header"),
        f"{CLAIMS}/my-folder/a.md": (b"mine\n", "unknown-collection"),
    }

    def commands(self, root: Path, answers: Path) -> dict[str, list[str]]:
        user, target = ["--user-root", "{user_root}"], ["--target", "{user_root}"]
        return {
            "install": DamagedUserProjectionRecordHeals.INSTALL,
            "update": DamagedUserProjectionRecordHeals.UPDATE,
            "setup": ["setup", "--scope", "user", "--answers", str(answers), *user, "--apply", "--output", "json"],
            "remember": ["knowledge", "remember", "--scope", "global", "--user-statement", "Buttons are filled.",
                         "--claim-key", "buttons", "--kind", "preference", "--subject", "design/buttons", *user,
                         "--output", "json"],
            "retrieve": ["knowledge", "retrieve", *target, "--scope", "auto", "--query", "filled buttons",
                         "--output", "json"],
            "rebuild": ["index", "rebuild", *user, "--output", "json"],
            "list": ["knowledge", "list", *target, *user, "--output", "json"],
            "lint": ["knowledge", "lint", *target, *user, "--output", "json"],
            "doctor": ["doctor", "--output", "json"],
        }

    def run_all(self, root: Path, name: str) -> dict[str, dict]:
        answers = self.lifecycle.write_user_setup_answers(self, f"again-{name}", hosts=["codex", "claude"])
        results = {}
        for label, command in self.commands(root, answers).items():
            if label in ("install", "update", "setup"):
                # Without its index each of them looks at the Markdown again.
                shutil.rmtree(root / ".hive/index", ignore_errors=True)
            code, results[label] = self.run_form(command, root, terminal=False)
            self.assertEqual((code, results[label]["status"]), (0, "success"), f"{label}: {results[label]}")
        return results

    def test_notes_stay_and_are_named(self) -> None:
        root = self.installed_root("notes")
        for relative, (content, _) in self.NOTES.items():
            (root / relative).parent.mkdir(parents=True, exist_ok=True)
            (root / relative).write_bytes(content)
        results = self.run_all(root, "notes")
        for relative, (content, _) in self.NOTES.items():
            self.assertEqual((root / relative).read_bytes(), content, relative)
        self.assertEqual(len(results["retrieve"]["data"]["hits"]), 1, results["retrieve"])
        named = {relative.removesuffix("/a.md"): reason for relative, (_, reason) in self.NOTES.items()}
        for label in ("install", "rebuild", "doctor"):
            notes = results[label]["data"]["left_out_notes"]
            self.assertEqual(notes["count"], len(named), label)
            for note in notes["files"]:
                self.assertEqual(note["reason"], named[note["path"]], label)
        found = {issue["locator"] for issue in results["lint"]["data"]["issues"] if issue["code"] == "left-out-note"}
        self.assertEqual(found, set(named))
        self.assertFalse((root / ".hive/backups/knowledge-notes").exists(), "nothing had to move")

    def test_an_item_in_the_place_of_a_hive_file_moves_unchanged(self) -> None:
        places = ("setup", f"{self.WIKI}/index.md"), ("update", self.WIKI), ("install", self.CLAIMS)
        root = self.installed_root("places")
        answers = self.lifecycle.write_user_setup_answers(self, "again-places", hosts=["codex", "claude"])
        for label, relative in places:
            with self.subTest(command=label, path=relative):
                path, content = root / relative, f"mine {label}".encode()
                if path.suffix:
                    path.unlink()
                    path.mkdir()
                    (path / "inside.txt").write_bytes(content)
                else:
                    shutil.rmtree(path, ignore_errors=True)
                    path.write_bytes(content)
                command = self.commands(root, answers)[label]
                if label != "update":
                    # An agent looks first; a preview succeeds and changes nothing.
                    preview = ["--dry-run" if word == "--apply" else word for word in command]
                    code, result = self.run_form(preview, root, terminal=False)
                    self.assertEqual((code, result["status"]), (0, "success"), result)
                    self.assertTrue(path.exists())
                code, result = self.run_form(command, root, terminal=False)
                self.assertEqual((code, result["status"]), (0, "success"), result)
                self.assertEqual([note["path"] for note in result["data"]["left_out_notes"]["files"]], [relative])
                kept = [file.read_bytes() for file in (root / ".hive/backups/knowledge-notes").rglob("*")
                        if file.is_file()]
                self.assertIn(content, kept)
                self.assertTrue((root / self.WIKI / "index.md").is_file())


class InterruptedInstallFinishes(HistoricalHandoffRuns):
    """OV170-328: an install that was killed after its journal was gone leaves a file only in its
    claim folder. The next command puts it back, also when two commands start together."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    def test_the_next_install_or_update_puts_the_missing_file_back(self) -> None:
        install = ["install", "--scope", "user", "--hosts", "codex,claude", "--user-root", "{user_root}",
                   "--apply", "--output", "json"]
        update = ["__complete-user-update", "--user-root", "{user_root}", "--interaction",
                  "non-interactive", "--protocol", "1"]
        root = self.installed_root("interrupted")
        logos = [f".hive/marketplaces/{host}/plugins/aigent-hive/assets/hive-logo-plugin.png"
                 for host in ("codex", "claude")]
        content = [(root / logo).read_bytes() for logo in logos]
        for name, commands in (("two installs", (install, install)), ("update", (update,))):
            with self.subTest(command=name):
                for logo, data in zip(logos, content, strict=True):
                    claim = root / claim_folder(logo)
                    claim.mkdir()
                    (root / logo).rename(claim / "claimed.bin")
                    (claim / "replacement.bin").write_bytes(data)
                shutil.rmtree(root / ".hive/backups/user-install")
                with ThreadPoolExecutor(max_workers=2) as pool:
                    runs = [pool.submit(self.run_form, command, root, terminal=False) for command in commands]
                    for run in runs:
                        code, result = run.result()
                        self.assertEqual(code, 0, result)
                self.assertEqual([(root / logo).read_bytes() for logo in logos], content)
                self.assertEqual(list((root / ".hive").rglob(".hive-user-claim-*")), [])
                self.assertFalse((root / ".hive/install-transactions").exists())


class ConcurrentInstalls(HistoricalHandoffRuns):
    """OV170-336: real Hive processes that install, update and start sessions in one user root at
    the same time take turns; each one succeeds and none undoes another one's work."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None
    INSTALL = ["install", "--scope", "user", "--hosts", "codex,claude", "--user-root", "{user_root}",
               "--apply", "--output", "json"]
    UPDATE = ["__complete-user-update", "--user-root", "{user_root}", "--interaction",
              "non-interactive", "--protocol", "1"]

    def look(self, root: Path, mode: str) -> tuple[int, dict]:
        return self.run_form([mode if word == "--apply" else word for word in self.INSTALL], root, terminal=False)

    def together(self, root: Path, commands: list[list[str]]) -> None:
        with ThreadPoolExecutor(max_workers=len(commands)) as pool:
            runs = [pool.submit(self.run_form, command, root, terminal=False) for command in commands]
            for run in runs:
                code, result = run.result()
                self.assertEqual(code, 0, result)

    def assert_settled(self, root: Path) -> None:
        self.assertEqual(list((root / ".hive").rglob(".hive-user-claim-*")), [])
        self.assertFalse((root / ".hive/install-transactions").exists())
        self.assertFalse((root / ".hive/config/setup-apply-holder.lock").exists())
        code, result = self.look(root, "--validate")
        self.assertEqual(code, 0, result)

    def test_first_installs_on_an_empty_home_take_turns(self) -> None:
        root = self.work_root / "empty"
        root.mkdir()
        code, result = self.look(root, "--dry-run")
        self.assertEqual(code, 0, result)
        self.assertEqual(snapshot_tree(root), {}, "a preview creates nothing")
        self.together(root, [self.INSTALL] * 3)
        self.assert_settled(root)
        plugins = snapshot_tree(root / ".hive/marketplaces")
        self.together(root, [self.INSTALL])
        self.assert_settled(root)
        self.assertEqual(snapshot_tree(root / ".hive/marketplaces"), plugins)

    def test_an_update_finishes_among_installs_and_session_starts(self) -> None:
        root = self.installed_root("busy")
        manifest = root / ".hive/marketplaces/claude/plugins/aigent-hive/.claude-plugin/plugin.json"
        version = json.loads(manifest.read_text(encoding="utf-8"))["version"]
        cache = root / ".claude/plugins/cache/aigent-hive/aigent-hive" / version
        shutil.copytree(manifest.parents[1], cache)
        skill = cache / "skills/product-update/SKILL.md"
        skill.write_bytes(skill.read_bytes() + b"\nmy line\n")
        edited = skill.read_bytes()
        folder = self.work_root / "plain-folder"
        folder.mkdir()
        done = []

        def sessions() -> int:
            started = 0
            while not done or not started:
                hook = subprocess.run(
                    [str(self.hive_binary), "workspace", "hook", "session-start", "--stdin-json",
                     "--user-root", str(root)],
                    input=json.dumps({"cwd": str(folder), "session_id": f"s{started}"}), check=False, text=True,
                    encoding="utf-8", capture_output=True, env=self.environment(root), timeout=60)
                self.assertEqual(hook.returncode, 0, hook.stderr)
                started += 1
            return started

        with ThreadPoolExecutor(max_workers=2) as pool:
            running = [pool.submit(sessions) for _ in range(2)]
            try:
                self.together(root, [self.UPDATE, self.INSTALL, self.UPDATE])
            finally:
                done.append(True)
            for run in running:
                self.assertGreater(run.result(), 0)
        # Only now: a session start that still runs holds the lock for a moment itself.
        self.assert_settled(root)
        source = root / ".hive/marketplaces/claude/plugins/aigent-hive/skills/product-update/SKILL.md"
        self.assertEqual(source.read_bytes(), edited, "the change of the user is kept")

    def test_a_killed_install_blocks_nobody(self) -> None:
        root = self.work_root / "killed"
        root.mkdir()
        command = [str(self.hive_binary), *[word.replace("{user_root}", str(root)) for word in self.INSTALL]]
        process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, env=self.environment(root))
        try:
            deadline = time.monotonic() + 120
            while not (root / ".hive/install-transactions/codex.json").exists():
                self.assertIsNone(process.poll(), "the install ended before it was killed")
                self.assertLess(time.monotonic(), deadline)
                time.sleep(0.005)
        finally:
            process.kill()
            process.wait()
        self.together(root, [self.INSTALL, self.INSTALL])
        self.assert_settled(root)


class LocalRegistry(ThreadingHTTPServer):
    """The npm registry with the Hive packages of one computer and nothing else."""

    daemon_threads = True

    def __init__(self, archives: list[Path]) -> None:
        super().__init__(("127.0.0.1", 0), LocalRegistryAnswers)
        self.url = f"http://127.0.0.1:{self.server_port}"
        self.archives = {archive.name: archive.read_bytes() for archive in archives}
        self.packages: dict[str, dict] = {}
        for archive in archives:
            with tarfile.open(archive, "r:gz") as package:
                manifest = json.load(package.extractfile("package/package.json"))
            digest = base64.b64encode(hashlib.sha512(self.archives[archive.name]).digest()).decode()
            manifest["dist"] = {"tarball": f"{self.url}/{archive.name}", "integrity": f"sha512-{digest}"}
            known = self.packages.setdefault(
                manifest["name"], {"name": manifest["name"], "dist-tags": {"latest": "0.1.0"}, "versions": {}})
            known["versions"][manifest["version"]] = manifest
            known["dist-tags"]["test"] = manifest["version"]


class LocalRegistryAnswers(BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        path = unquote(self.path).lstrip("/")
        package = self.server.packages.get(path)
        body = json.dumps(package).encode() if package else self.server.archives.get(path)
        self.send_response(200 if body else 404)
        self.send_header("Content-Length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, *_arguments: object) -> None:
        pass


class OverlappingProgramUpdates(HistoricalHandoffRuns):
    """OV170-363: several `hive update` of one npm install at the same time. npm itself replaces the
    packages; one update does it, the others wait and find the work done."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None
    OLD, NEW = "0.17.0-test.1", "0.17.0-test.2"
    ROUNDS = 1

    def setUp(self) -> None:
        super().setUp()
        self.outputs: dict[int, tuple] = {}
        self.npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
        if not self.npm or not shutil.which("node"):
            self.skipTest("Node.js and npm are unavailable")
        if b"HIVE_TEST_UPDATE_FIXTURE" not in self.hive_binary.read_bytes():
            self.skipTest("only a source build of Hive reads its registry from a folder")
        # The only place where a source build accepts a prepared registry answer.
        (ROOT / "tests/work").mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(prefix="overlap-", dir=ROOT / "tests/work", ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.work_root = Path(folder.name).resolve()
        (self.work_root / "fixture-only").write_text("0.14.0-direct-fixture", encoding="utf-8")
        self.home = self.installed_root("home")
        self.prefix = self.work_root / "prefix"
        self.prefix.mkdir()
        self.modules = self.prefix / ("node_modules" if os.name == "nt" else "lib/node_modules")
        self.program = self.program_to_pack()
        archives = [archive for version in (self.OLD, self.NEW) for archive in self.pack(version)]
        registry = LocalRegistry(archives)
        self.addCleanup(registry.server_close)
        threading.Thread(target=registry.serve_forever, daemon=True).start()
        self.addCleanup(registry.shutdown)
        (self.work_root / "registry.json").write_text(json.dumps(registry.packages["aigent-hive"]), encoding="utf-8")
        commands = self.prefix if os.name == "nt" else self.prefix / "bin"
        self.variables = self.environment(self.home)
        self.variables.update({
            "HIVE_TEST_UPDATE_FIXTURE": str(self.work_root), "NPM_CONFIG_PREFIX": str(self.prefix),
            "NPM_CONFIG_CACHE": str(self.work_root / "npm-cache"), "NPM_CONFIG_REGISTRY": registry.url,
            "NPM_CONFIG_AUDIT": "false", "NPM_CONFIG_FUND": "false", "NPM_CONFIG_UPDATE_NOTIFIER": "false",
            "PATH": str(commands) + os.pathsep + self.variables["PATH"],
        })
        self.command = commands / ("hive.cmd" if os.name == "nt" else "hive")
        self.install_old()

    def program_to_pack(self) -> Path:
        """The program under test. Hive refuses an installed program over 128 MiB, and on Linux the
        debugging information alone makes a source build larger."""
        if self.hive_binary.stat().st_size <= 128 * 1024 * 1024:
            return self.hive_binary
        strip = shutil.which("strip")
        if not strip:
            self.skipTest("no strip program to make the source build small enough")
        program = self.work_root / "stripped" / self.hive_binary.name
        program.parent.mkdir()
        shutil.copy2(self.hive_binary, program)
        subprocess.run([strip, "-S", str(program)], check=True, capture_output=True)
        return program

    def pack(self, version: str) -> list[Path]:
        """The two packages of one version, made from the program under test."""
        system = {"win32": "win32", "darwin": "darwin"}.get(sys.platform, "linux")
        machine = "arm64" if platform.machine().lower() in {"arm64", "aarch64"} else "x64"
        native = f"@aigent-hive/{system}-{machine}"
        common = {"version": version, "aigentHive": {"productVersion": version.split("-")[0]}}
        archives = []
        for name, extra, files in (
            (native, {"os": [system], "cpu": [machine]}, {f"bin/{self.program.name}": self.program}),
            ("aigent-hive", {"bin": {"hive": "bin/hive.cjs"}, "optionalDependencies": {native: version}},
             {"bin/hive.cjs": ROOT / "packaging/npm/bin/hive.cjs"}),
        ):
            manifest = self.work_root / "package.json"
            manifest.write_text(json.dumps({"name": name, **common, **extra}), encoding="utf-8")
            archive = self.work_root / f"{name.split('/')[-1]}-{version}.tgz"
            with tarfile.open(archive, "w:gz", compresslevel=1) as package:
                package.add(manifest, "package/package.json")
                for place, source in files.items():
                    package.add(source, f"package/{place}")
            archives.append(archive)
        return archives

    def install_old(self) -> None:
        installed = subprocess.run([self.npm, "install", "-g", f"aigent-hive@{self.OLD}"], env=self.variables,
                                   cwd=self.work_root, check=False, capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(installed.returncode, 0, installed.stderr)

    def installed_version(self) -> str:
        native = next((self.modules / "aigent-hive/node_modules/@aigent-hive").glob("*/package.json"))
        versions = {json.loads(path.read_text(encoding="utf-8"))["version"]
                    for path in (native, self.modules / "aigent-hive/package.json")}
        self.assertEqual(len(versions), 1, versions)
        return versions.pop()

    def start(self, program: Path) -> subprocess.Popen:
        # Files instead of pipes: nobody reads a pipe while the test looks at other things.
        output, errors = (tempfile.TemporaryFile(dir=self.work_root) for _ in range(2))
        update = subprocess.Popen(
            [str(program), "update", "--channel", "test", "--non-interactive", "--confirm", "--user-root",
             str(self.home), "--output", "json"],
            stdin=subprocess.DEVNULL, stdout=output, stderr=errors, env=self.variables, cwd=self.work_root)
        self.outputs[update.pid] = (output, errors)
        self.addCleanup(errors.close)
        self.addCleanup(output.close)
        return update

    def finish(self, updates: list[subprocess.Popen]) -> list[dict]:
        results = []
        for update in updates:
            update.wait(timeout=600)
        for update in updates:
            texts = []
            for stream in self.outputs[update.pid]:
                stream.seek(0)
                texts.append(stream.read().decode("utf-8", errors="replace"))
            output, errors = texts
            self.assertEqual(update.returncode, 0, output + errors)
            results.append(json.loads(output))
        return results

    def assert_replaced_once(self, results: list[dict]) -> None:
        self.assertEqual(sorted(result["data"]["steps"]["core"] for result in results),
                         ["unchanged"] * (len(results) - 1) + ["verified"])
        self.assertEqual(self.installed_version(), self.NEW)
        self.assertEqual([path.name for path in self.modules.iterdir() if "update" in path.name], [])

    def test_overlapping_updates_replace_the_program_once(self) -> None:
        # On Windows the files of the program that runs stay in the package npm moved aside.
        program = next((self.modules / "aigent-hive/node_modules/@aigent-hive").glob("*/bin/hive*"))
        for count in (2, 5) * self.ROUNDS:
            with self.subTest(updates=count):
                self.install_old()
                updates = [self.start(program) for _ in range(count)]
                answers = []
                while any(update.poll() is None for update in updates):
                    # The command itself is missing for a moment: npm removes and writes it again.
                    if self.command.exists():
                        with contextlib.suppress(OSError):
                            answers.append(subprocess.run([str(self.command), "--version"], env=self.variables,
                                                          check=False, capture_output=True, text=True, encoding="utf-8",
                                                          errors="replace", stdin=subprocess.DEVNULL))
                self.assert_replaced_once(self.finish(updates))
                self.assertTrue(any(answer.returncode == 0 for answer in answers))
                self.assertEqual([answer.stderr for answer in answers if "reinstall" in answer.stderr], [])

    def test_overlapping_rescues_replace_the_global_program_once(self) -> None:
        cache = self.work_root / "npm-cache/_npx/1a2b/node_modules"
        subprocess.run([self.npm, "install", "--prefix", str(cache.parent), f"aigent-hive@{self.NEW}"],
                       env=self.variables, cwd=self.work_root, check=True, capture_output=True)
        program = next(cache.rglob(f"@aigent-hive/*/bin/{self.hive_binary.name}"))
        self.assert_replaced_once(self.finish([self.start(program) for _ in range(3)]))

    def test_an_update_after_a_killed_one_repairs_the_program(self) -> None:
        program = next((self.modules / "aigent-hive/node_modules/@aigent-hive").glob("*/bin/hive*"))
        note = self.modules / ".aigent-hive-update.json"
        killed = self.start(program)
        with killed:
            deadline = time.monotonic() + 120
            while not note.exists():
                self.assertIsNone(killed.poll(), "the update ended before it was killed")
                self.assertLess(time.monotonic(), deadline)
                time.sleep(0.005)
            killed.kill()
        self.finish([self.start(self.hive_copy()) for _ in range(2)])
        self.assertEqual(self.installed_version(), self.NEW)
        self.assertFalse(note.exists())
        self.assertTrue(self.command.exists())

    def hive_copy(self) -> Path:
        """What a person starts when the killed update left no `hive`: the program of `npx`."""
        cache = self.work_root / "npm-cache/_npx/1a2b/node_modules"
        if not cache.exists():
            subprocess.run([self.npm, "install", "--prefix", str(cache.parent), f"aigent-hive@{self.NEW}"],
                           env=self.variables, cwd=self.work_root, check=True, capture_output=True)
        return next(cache.rglob(f"@aigent-hive/*/bin/{self.hive_binary.name}"))


DIRECT_INSTALLER = r"""param([string]$Version = "@PRODUCT@",[string]$PackageVersion = "@PACKAGE@",[string]$Prefix,[switch]$DeferLockedBackup)
$ErrorActionPreference = 'Stop'
$errors = $null
$tokens = $null
$ast = [Management.Automation.Language.Parser]::ParseFile("@INSTALLER@", [ref]$tokens, [ref]$errors)
if ($errors.Count -ne 0) { throw ($errors | Out-String) }
foreach ($function in $ast.FindAll({ param($node)
    $node -is [Management.Automation.Language.FunctionDefinitionAst] }, $false)) { Invoke-Expression $function.Extent.Text }
# Both programs are the source build, which knows only its own package version.
function Test-HiveBinaryVersion { param($Path, $ExpectedVersion, $ExpectedPackageVersion) return $true }
Publish-DirectInstall -Binary "@NEW@" -Prefix $Prefix -Version $Version -PackageVersion $PackageVersion `
    -DeferLockedBackup:$DeferLockedBackup
"""


@unittest.skipUnless(os.name == "nt", "a source build takes a prepared direct installer only on Windows")
class DirectUpdateWhileCommandsRun(HistoricalHandoffRuns):
    """OV170-393: other Hive commands run all the time while a direct install updates itself. Their
    cleanup leaves the staged program alone, and the old program is gone once nothing runs it."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None
    start, finish = OverlappingProgramUpdates.start, OverlappingProgramUpdates.finish
    OLD, NEW = OverlappingProgramUpdates.OLD, OverlappingProgramUpdates.NEW

    def setUp(self) -> None:
        super().setUp()
        self.outputs: dict[int, tuple] = {}
        if b"HIVE_TEST_UPDATE_FIXTURE" not in self.hive_binary.read_bytes():
            self.skipTest("only a source build of Hive reads its registry from a folder")
        (ROOT / "tests/work").mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(prefix="direct-", dir=ROOT / "tests/work", ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.work_root = Path(folder.name).resolve()
        (self.work_root / "fixture-only").write_text("0.14.0-direct-fixture", encoding="utf-8")
        self.home = self.installed_root("home")
        self.bin, self.share = self.work_root / "prefix/bin", self.work_root / "prefix/share/aigent-hive"
        self.bin.mkdir(parents=True)
        self.share.mkdir(parents=True)
        self.program = self.bin / "hive.exe"
        shutil.copyfile(self.hive_binary, self.program)
        product = self.NEW.split("-")[0]
        (self.share / "install-receipt.json").write_text(json.dumps({
            "schema_version": 1, "owner": "direct", "product": "aigent-hive", "version": product,
            "package_version": self.OLD,
            "artifact_sha256": "sha256:" + hashlib.sha256(self.program.read_bytes()).hexdigest()}), encoding="utf-8")
        new = self.work_root / "new.exe"
        new.write_bytes(self.program.read_bytes() + b"new")
        os.utime(new, (InstallerStagedProgram.PACKAGED,) * 2)
        self.new_digest = hashlib.sha256(new.read_bytes()).hexdigest()
        (self.work_root / "registry.json").write_text(json.dumps({
            "dist-tags": {"latest": "0.1.0", "test": self.NEW},
            "versions": {"0.1.0": {"aigentHive": {"productVersion": "0.1.0"}},
                         self.NEW: {"aigentHive": {"productVersion": product}}}}), encoding="utf-8")
        installer = DIRECT_INSTALLER
        for name, value in {"PRODUCT": product, "PACKAGE": self.NEW, "NEW": new,
                            "INSTALLER": ROOT / "scripts/install.ps1"}.items():
            installer = installer.replace(f"@{name}@", str(value))
        (self.work_root / "installer.ps1").write_text(installer, encoding="utf-8")
        self.variables = {**self.environment(self.home), "HIVE_TEST_UPDATE_FIXTURE": str(self.work_root)}

    def ordinary_command(self) -> subprocess.CompletedProcess:
        return subprocess.run(
            [str(self.program), "knowledge", "subjects", "list", "--user-root", str(self.home), "--output", "json"],
            env=self.variables, cwd=self.work_root, check=False, capture_output=True, stdin=subprocess.DEVNULL)

    def test_the_update_succeeds_and_leaves_only_the_new_program(self) -> None:
        update = self.start(self.program)

        def keep_running() -> int:
            ran = 0
            while update.poll() is None:
                # The program is missing for a moment while it is replaced.
                with contextlib.suppress(OSError):
                    ran += self.ordinary_command().returncode == 0
            return ran

        with ThreadPoolExecutor(max_workers=4) as pool:
            commands = [pool.submit(keep_running) for _ in range(4)]
            self.assertGreater(sum(command.result() for command in commands), 0)
        result = self.finish([update])[0]
        self.assertEqual(result["data"]["steps"]["core"], "verified", result)
        self.assertEqual(hashlib.sha256(self.program.read_bytes()).hexdigest(), self.new_digest)
        # Windows lets go of an ended program a moment later.
        deadline = time.monotonic() + 30
        while (left := sorted(path.name for path in self.bin.iterdir())) != ["hive.exe"]:
            self.assertLess(time.monotonic(), deadline, left)
            time.sleep(0.5)
            self.assertEqual(self.ordinary_command().returncode, 0)
        self.assertEqual(list(self.share.glob("replacement-retired/*")), [])
        self.assertFalse((self.share / "replacement-pending.json").exists())


class NpmLauncherDuringAnUpdate(Phase1CliTestCase):
    """OV170-363: the npm launcher tells a package that is being replaced from a missing one."""

    def setUp(self) -> None:
        super().setUp()
        self.node = shutil.which("node")
        if not self.node:
            self.skipTest("Node.js is unavailable")
        self.modules = self.work_root / "node_modules"
        self.launcher = self.modules / "aigent-hive/bin/hive.cjs"
        self.launcher.parent.mkdir(parents=True)
        shutil.copyfile(ROOT / "packaging/npm/bin/hive.cjs", self.launcher)
        system = {"win32": "win32", "darwin": "darwin"}.get(sys.platform, "linux")
        machine = "arm64" if platform.machine().lower() in {"arm64", "aarch64"} else "x64"
        self.package = self.modules / f"aigent-hive/node_modules/@aigent-hive/{system}-{machine}"

    def note(self, process_id: int) -> None:
        (self.modules / ".aigent-hive-update.json").write_text(
            json.dumps({"process_id": process_id}), encoding="utf-8")

    def launch(self) -> subprocess.Popen:
        return subprocess.Popen([self.node, str(self.launcher), "--version"], stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8")

    def test_a_command_waits_for_the_program_an_update_puts_back(self) -> None:
        self.note(os.getpid())
        command = self.launch()
        # Longer than the wait for a package nobody replaces.
        time.sleep(6)
        self.assertIsNone(command.poll())
        # npm writes the parts one after the other.
        self.package.mkdir(parents=True)
        (self.package / "package.json").write_text("{}", encoding="utf-8")
        time.sleep(0.5)
        (self.package / "bin").mkdir()
        partial = self.package / "partial"
        shutil.copy2(self.hive_binary, partial)
        partial.rename(self.package / "bin" / self.hive_binary.name)
        output, errors = command.communicate(timeout=60)
        self.assertEqual(command.returncode, 0, errors)
        self.assertRegex(output, r"v\d+\.\d+\.\d+")
        self.assertEqual(errors, "")

    def test_a_missing_package_asks_for_a_reinstall(self) -> None:
        ended = subprocess.Popen([self.node, "--version"], stdout=subprocess.DEVNULL)
        ended.wait()
        for left_by_a_killed_update in (False, True):
            with self.subTest(left_by_a_killed_update=left_by_a_killed_update):
                if left_by_a_killed_update:
                    self.note(ended.pid)
                command = self.launch()
                _, errors = command.communicate(timeout=60)
                self.assertEqual(command.returncode, 5)
                self.assertIn("reinstall aigent-hive", errors)

    def test_an_update_that_takes_long_is_named_and_the_command_can_be_repeated(self) -> None:
        self.note(os.getpid())
        text = self.launcher.read_text(encoding="utf-8")
        shorter = text.replace("UPDATE_WAIT = 60_000", "UPDATE_WAIT = 1_000")
        self.assertNotEqual(shorter, text)
        self.launcher.write_text(shorter, encoding="utf-8")
        command = self.launch()
        _, errors = command.communicate(timeout=60)
        self.assertEqual(command.returncode, 75)
        self.assertIn("is being updated", errors)
        self.assertNotIn("reinstall", errors)


class UninstallFinishesOverDamagedRecords(HistoricalHandoffRuns):
    """OV170-324: `hive uninstall` finishes when a host's install record is damaged or gone, also
    after an install that was cut off. A dry run changes nothing and names what is kept."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None

    def test_one_uninstall_finishes_and_keeps_the_files_of_the_user(self) -> None:
        for kind, data in {**DAMAGE_KINDS, "missing": None}.items():
            with self.subTest(damage=kind):
                root = self.installed_root(f"uninstall-{kind}")
                for host in ("codex", "claude"):
                    record = root / f".hive/install/{host}.json"
                    record.unlink() if data is None else record.write_bytes(data)
                logo = ".hive/marketplaces/codex/plugins/aigent-hive/assets/hive-logo-plugin.png"
                claim = root / claim_folder(logo)
                claim.mkdir()
                (root / logo).rename(claim / "claimed.bin")
                skill = root / ".hive/marketplaces/claude/plugins/aigent-hive/skills/user-setup/SKILL.md"
                skill.write_bytes(edited := skill.read_bytes() + b"my line\n")
                (root / ".hive/marketplaces/claude/mine.txt").write_bytes(b"my notes")
                before = snapshot_tree(root)
                command = ["uninstall", "--user-root", "{user_root}", "--output", "json"]
                code, preview = self.run_form([*command, "--dry-run"], root, terminal=False)
                self.assertEqual(code, 0, preview)
                self.assertEqual(snapshot_tree(root), before)
                self.assertEqual([repair["host"] for repair in preview["data"]["preview"]["repairs"]],
                                 ["codex", "claude"])
                code, result = self.run_form([*command, "--confirm"], root, terminal=False)
                # The test program has no known owner, so only the program itself stays.
                self.assertEqual((code, result["code"]), (2, "hive.user-uninstall-pending"), result)
                self.assertEqual(result["data"]["steps"]["files"], "removed", result)
                for folder in (".hive/install", ".hive/marketplaces"):
                    self.assertFalse((root / folder).exists(), folder)
                kept = [path.read_bytes() for folder in (".hive/backups/user-edits", ".hive/quarantine")
                        for path in (root / folder).rglob("*") if path.is_file()]
                self.assertIn(edited, kept)
                self.assertIn(b"my notes", kept)


class UncheckedHostIsNoSuccess(HistoricalHandoffRuns):
    """OV170-330: `install --validate` ends with 5 while a selected host was not checked. Only the
    older updater that runs it after its own update still gets the success it needs (U7)."""

    test_every_historical_handoff_form_runs_to_its_expected_result = None
    VALIDATE = ["install", "--scope", "user", "--hosts", "codex,claude", "--validate", "--user-root",
                "{user_root}", "--output", "json"]

    def skip_claude(self, root: Path) -> None:
        (root / ".hive/install/pending-host-refresh.json").write_text(json.dumps({
            "schema_version": 1, "hosts": {"claude": {
                "reason": "its read-only state check gave no readable answer in time", "next": "",
                "attempted_at": 1, "set_aside": False}}}), encoding="utf-8")

    def test_a_person_gets_the_reason_and_one_next_step(self) -> None:
        root = self.installed_root("unchecked")
        code, result = self.run_form(self.VALIDATE, root, terminal=False)
        self.assertEqual((code, result["code"]), (0, "hive.user-install-multi-host-valid"), result)
        self.assertEqual(result["data"]["host_states"], {"codex": "valid", "claude": "valid"})
        self.skip_claude(root)
        code, result = self.run_form(self.VALIDATE, root, terminal=False)
        self.assertEqual((code, result["status"], result["code"]),
                         (5, "verification-failed", "hive.user-install-multi-host-unverified"), result)
        self.assertEqual(result["data"]["host_states"], {"codex": "valid", "claude": "unverified"})
        self.assertEqual(result["data"]["unverified_causes"], {"claude": "host-not-answering"})
        self.assertEqual(result["next_action"].count("`hive "), 1)
        # Only the hosts the caller chose are part of the check.
        only_codex = [*self.VALIDATE]
        only_codex[only_codex.index("codex,claude")] = "codex"
        self.assertEqual(self.run_form(only_codex, root, terminal=False)[0], 0)
        plain = [argument.replace("{user_root}", str(root)) for argument in self.VALIDATE[:-2]]
        shown = subprocess.run([str(self.hive_binary), *plain], check=False, text=True, encoding="utf-8",
                               capture_output=True, stdin=subprocess.DEVNULL, env=self.environment(root))
        self.assertEqual(shown.returncode, 5, shown.stdout)
        self.assertIn("claude", shown.stdout + shown.stderr)
        self.assertIn("hive update", shown.stdout + shown.stderr)

    @unittest.skipIf(sys.platform == "darwin", "macOS ends a copied system shell, the stand-in updater")
    def test_the_older_updater_keeps_its_success(self) -> None:
        """The parent is a program named `hive` whose first argument is `update`."""
        root = self.installed_root("older-updater")
        self.skip_claude(root)
        folder = self.work_root / "older-updater-program"
        folder.mkdir()
        environment = self.environment(root)
        command = [str(self.hive_binary),
                   *[argument.replace("{user_root}", str(root)) for argument in self.VALIDATE]]
        if os.name == "nt":
            base = Path(sys.base_prefix)
            updater = folder / "hive.exe"
            shutil.copyfile(sys._base_executable, updater)
            environment.update({"PYTHONHOME": str(base), "PATH": f"{base}{os.pathsep}{environment['PATH']}"})
            (folder / "update").write_text(
                f"import subprocess, sys\nsys.exit(subprocess.run({command!r}).returncode)\n", encoding="utf-8")
        else:
            updater = folder / "hive"
            shutil.copy(shutil.which("bash"), updater)
            (folder / "update").write_text(shlex.join(command) + "\ncode=$?\nexit $code\n", encoding="utf-8")
        process = subprocess.run([str(updater), "update"], check=False, text=True, encoding="utf-8",
                                 capture_output=True, stdin=subprocess.DEVNULL, cwd=folder, env=environment)
        self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
        result = json.loads(process.stdout)
        self.assertEqual((result["action"], result["status"]), ("ValidateHiveUser", "success"))
        self.assertEqual(result["data"]["unverified_hosts"], ["claude"])


class ScopedRememberAfterUpdate(Phase1CliTestCase):
    """U2 (cross-project PR-B): after the update rewrites the Hive-managed guidance blocks, every
    `hive knowledge remember` command in the blocks and in the installed knowledge Skills names a
    scope, and the bytes outside each block stay as they were."""

    def setUp(self) -> None:
        super().setUp()
        from tests.conformance.integration import test_project_lifecycle as lifecycle

        self.lifecycle = lifecycle.ProjectLifecycleConformance
        self.fake_bin = self.work_root / "fake-bin"
        self.fake_bin.mkdir()
        self.host_log = self.work_root / "host-commands.jsonl"
        for host in ("codex", "claude"):
            self.lifecycle._write_fake_host(self, host)

    def invoke(self, *arguments: str, environment: dict[str, str] | None = None):
        return self.lifecycle.invoke(self, *arguments, environment=environment)

    def released_guidance(self, version: str) -> dict[str, bytes]:
        """The exact guidance files a released binary wrote, wrapped in user text."""
        folder = REPOSITORY_ROOT / "tests/fixtures/managed-blocks"
        return {".claude/CLAUDE.md": (folder / f"{version}-claude.md").read_bytes(),
                ".codex/AGENTS.md": (folder / f"{version}-codex.md").read_bytes()}

    def test_managed_blocks_and_skills_name_a_scope_after_the_update(self) -> None:
        structure = load_script("update-matrix/structure.py")
        start, end = b"<!-- AIGENT-HIVE:USER:START -->", b"<!-- AIGENT-HIVE:USER:END -->\n"
        for version in ("0.16.1", "0.17.0-test.14"):
            user_root = self.work_root / f"user-scoped-{version}"
            released = self.released_guidance(version)
            for relative, content in released.items():
                self.assertTrue(structure.unscoped_remember_commands(content.decode("utf-8")), relative)
                path = user_root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(content)
            self.update_released(user_root)
            for relative, content in released.items():
                text = (user_root / relative).read_bytes()
                prefix, suffix = content[:content.index(start)], content[content.index(end) + len(end):]
                self.assertTrue(text.startswith(prefix) and text.endswith(suffix), f"{version} {relative}")
                block = structure.BLOCK.findall(text.decode("utf-8"))
                self.assertEqual(len(block), 1, relative)
                self.assertIn("hive knowledge remember --scope <global|project|both>", block[0])
                self.assertEqual(structure.unscoped_remember_commands(block[0]), [], relative)
                self.assertEqual(len(text), len(prefix) + len(start) + len(block[0].encode("utf-8")) + len(end)
                                 + len(suffix), f"{version} {relative}")
        self.check_skills_and_stale_block(structure, self.work_root / "user-scoped-0.17.0-test.14")

    def update_released(self, user_root: Path) -> None:
        """Install, then run the user setup twice: the setup, then the same rewrite an update runs."""
        environment = {"HIVE_TEST_USER_ROOT": str(user_root)}
        for host in ("codex", "claude"):
            installed, result = self.invoke("install", "--scope", "user", "--host", host,
                                            "--user-root", str(user_root), "--apply", environment=environment)
            self.assertEqual(installed.returncode, 0, installed.stderr)
        answers = self.lifecycle.write_user_setup_answers(self, f"setup-{user_root.name}", hosts=["codex", "claude"])
        for _ in range(2):
            applied, result = self.invoke("setup", "--scope", "user", "--answers", str(answers),
                                          "--user-root", str(user_root), "--apply", environment=environment)
            self.assertEqual(applied.returncode, 0, applied.stderr + json.dumps(result))

    def check_skills_and_stale_block(self, structure, user_root: Path) -> None:
        skills = sorted((user_root / ".hive/marketplaces").glob("*/plugins/aigent-hive/skills/knowledge-capture/SKILL.md"))
        self.assertEqual(len(skills), 2)
        for skill in skills:
            text = skill.read_text(encoding="utf-8")
            self.assertIn("--scope <global|project|both>", text)
            self.assertEqual(structure.unscoped_remember_commands(text), [], skill)
        self.assertEqual(structure.remember_scope_violations(user_root), [])
        stale = user_root / ".claude/CLAUDE.md"
        stale.write_text(stale.read_text(encoding="utf-8").replace(
            "--scope <global|project|both> --user-statement", "--user-statement"), encoding="utf-8")
        self.assertTrue(any(".claude/CLAUDE.md" in found for found in structure.remember_scope_violations(user_root)))


if __name__ == "__main__":
    unittest.main()
