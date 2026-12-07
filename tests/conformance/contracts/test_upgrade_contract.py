#!/usr/bin/env python3
"""Upgrade contract U1, U4, U5 and U8 (docs/architecture/upgrade-contract.md, OV170-088).

Every run uses a disposable user root. No real home folder, host or provider is touched.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from tests.conformance.support.harness import Phase1CliTestCase

ROOT = Path(__file__).resolve().parents[3]
PROGRESS = ".hive/config/setup-progress/user.yml"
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

    def test_every_state_file_is_registered(self) -> None:
        check = load_script("check-state-registry.py")
        entries = check.registry_entries(ROOT)
        self.assertTrue(check.covered(".hive/config/setup-progress/user.yml", entries))
        self.assertFalse(check.covered(".hive/unregistered.json", entries))
        missing = [item for item in check.constants(ROOT) if not check.covered(item["path"], entries)]
        self.assertEqual(missing, [])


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
            share = Path(directory) / "share/aigent-hive"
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


if __name__ == "__main__":
    unittest.main()
