"""Behavior tests for the Windows adapter; never targets the running Codex app."""
from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "crates/hive-cli/src/usage_monitor/windows.ps1"


@unittest.skipUnless(os.name == "nt", "Windows process handles and Task Scheduler adapter")
class WindowsUsageMonitor(unittest.TestCase):
    def test_cold_adapter_rejects_unknown_operation_within_native_deadline(self):
        executable = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        with tempfile.TemporaryDirectory(prefix="hive-monitor-cold-") as directory:
            root = Path(directory)
            environment = {key: os.environ[key] for key in ["SystemRoot", "WINDIR", "COMSPEC", "PATHEXT"]
                           if key in os.environ}
            for key in ["PATH", "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"]:
                path = root / key
                path.mkdir()
                environment[key] = str(path)
            environment["PSModuleAnalysisCachePath"] = str(root / "module-cache")
            environment["HIVE_TEST_MONITOR_SCRIPT"] = SCRIPT.read_text(encoding="utf-8")
            result = subprocess.run([str(executable), "-NoLogo", "-NoProfile", "-NonInteractive",
                "-Command", "& ([scriptblock]::Create([Environment]::GetEnvironmentVariable('HIVE_TEST_MONITOR_SCRIPT')))"],
                env=environment, input=b'{"operation":"fixture-unknown"}', capture_output=True, timeout=5)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, b"")
        self.assertIn(b"Unsupported monitor operation", result.stderr)

    def powershell(self, source: str) -> dict:
        executable = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        with tempfile.TemporaryDirectory(prefix="hive-monitor-test-") as directory:
            fixture_script = Path(directory) / "fixture.ps1"
            fixture_script.write_text(source, encoding="utf-8-sig")
            result = subprocess.run([str(executable), "-NoProfile", "-NonInteractive", "-File", str(fixture_script)],
                                    capture_output=True, timeout=25)
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", errors="replace")[-2000:])
        return json.loads(result.stdout.decode("utf-8-sig"))

    def adapter_functions(self) -> str:
        source = SCRIPT.read_text(encoding="utf-8")
        # Scheduler behavior tests supply their own cmdlets; never replace those
        # stubs with real OS effects. Native imports are checked by the hosted flow.
        scheduler_import = "Import-Module -Name ($PSHOME + '\\Modules\\ScheduledTasks\\ScheduledTasks.psd1')"
        self.assertEqual(source.count(scheduler_import), 1)
        source = source.replace(scheduler_import, "# scheduler supplied by the fixture")
        # Exercise production functions and switch without accepting arbitrary product targets.
        return source.replace("$request = [Console]::In.ReadToEnd() | ConvertFrom-Json", "# request supplied by the fixture")

    def test_former_app_termination_operation_is_rejected(self):
        script=self.adapter_functions().replace("exit 1", "throw")
        source="$request=[pscustomobject]@{operation='halt';roots=@()}\ntry {\n"+script+r"""
 throw 'Former termination operation remained available'
} catch {
 if($_.Exception.Message -notmatch 'Unsupported monitor operation'){throw}
 @{rejected=$true} | ConvertTo-Json -Compress
}
"""
        self.assertTrue(self.powershell(source)["rejected"])

    def test_discovered_current_app_identities_round_trip_to_exact_handle_time(self):
        source = "$request=[pscustomobject]@{operation='inspect'}\n$raw = & {\n" + self.adapter_functions() + r"""
}
$data=$raw | ConvertFrom-Json
foreach($root in $data.roots) {
  try {
    $p=[Diagnostics.Process]::GetProcessById([int]$root.pid)
    if($p.StartTime.ToUniversalTime().Ticks -ne [long]$root.created_ticks){throw 'Precision lost in cached identity'}
  } catch [ArgumentException] { }
}
@{valid=$true;scope='read-only-app-discovery'} | ConvertTo-Json -Compress
"""
        self.assertTrue(self.powershell(source)["valid"])

    def test_register_collision_and_foreign_task_removal_are_refused(self):
        # Real task registration is not needed to prove that foreign tasks stay untouched.
        script = self.adapter_functions().replace("exit 1", "throw")
        for operation in ("register", "unregister"):
            source = """
function Get-ScheduledTask { [pscustomobject]@{Description='foreign';Actions=@([pscustomobject]@{Execute='foreign';Arguments='foreign'})} }
function Register-ScheduledTask { throw 'Unexpected registration' }
function Unregister-ScheduledTask { throw 'Unexpected removal' }
$request=[pscustomobject]@{operation='OP';task_name='AigentHive-UsageMonitor-0123456789abcdef';executable='owned';arguments='owned'}
$rejected=$false
try {
""".replace("'OP'", repr(operation)) + script + """
} catch { $rejected=$true }
if(-not $rejected){throw 'Foreign task accepted'}
@{rejected=$rejected} | ConvertTo-Json -Compress
"""
            self.assertTrue(self.powershell(source)["rejected"])

    def test_exact_scheduler_replay_does_not_repeat_registration_or_running_start(self):
        script = self.adapter_functions().replace("exit 1", "throw")
        fixture = r"""
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
$task=[pscustomobject]@{Description='Aigent Hive version-bound Codex usage monitor';
 Actions=@([pscustomobject]@{Execute='owned';Arguments='owned'});
 Principal=[pscustomobject]@{UserId=$identity.User.Value;LogonType=3;RunLevel=0};
 Settings=[pscustomobject]@{Enabled=$true};State='Running'}
function Get-ScheduledTask {$task}
function Register-ScheduledTask {throw 'Unexpected duplicate registration'}
function Start-ScheduledTask {throw 'Unexpected duplicate start'}
$request=[pscustomobject]@{operation='OP';task_name='AigentHive-UsageMonitor-0123456789abcdef';executable='owned';arguments='owned';allow_existing_exact=$true}
"""
        for identity in ["$identity.User.Value", "([Environment]::UserName)"]:
            for operation, field in [("register", "registered"), ("start", "started"), ("inspect-task", "owned")]:
                source = fixture.replace("UserId=$identity.User.Value", "UserId=" + identity).replace("'OP'", repr(operation))
                result = self.powershell(source + script)
                self.assertTrue(result[field])
                if operation != "inspect-task":
                    self.assertTrue(result["reused"])

    def test_a_task_an_earlier_hive_registered_is_still_owned(self):
        """OV170-255: the older description marks an owned task only when Hive names it."""
        script = self.adapter_functions().replace("exit 1", "throw")
        fixture = r"""
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
$task=[pscustomobject]@{Description='Aigent Hive version-bound Codex usage protection';
 Actions=@([pscustomobject]@{Execute='owned';Arguments='owned'});
 Principal=[pscustomobject]@{UserId=$identity.User.Value;LogonType=3;RunLevel=0};
 Settings=[pscustomobject]@{Enabled=$true};State='Running'}
function Get-ScheduledTask {$task}
$request=[pscustomobject]@{operation='inspect-task';task_name='AigentHive-UsageMonitor-0123456789abcdef';executable='owned';arguments='owned';former_task_description=FORMER}
"""
        for former, owned in [("'Aigent Hive version-bound Codex usage protection'", True), ("$null", False)]:
            self.assertEqual(self.powershell(fixture.replace("FORMER", former) + script)["owned"], owned)

    def test_scheduler_replay_preserves_disabled_foreign_owner_and_elevated_tasks(self):
        script = self.adapter_functions().replace("exit 1", "throw")
        fixture = r"""
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
$task=[pscustomobject]@{Description='Aigent Hive version-bound Codex usage monitor';
 Actions=@([pscustomobject]@{Execute='owned';Arguments='owned'});
 Principal=[pscustomobject]@{UserId=$identity.User.Value;LogonType=3;RunLevel=0};
 Settings=[pscustomobject]@{Enabled=$true};State='Ready'}
function Get-ScheduledTask {$task}
function Register-ScheduledTask {throw 'Unexpected registration'}
function Start-ScheduledTask {throw 'Unexpected start'}
function Unregister-ScheduledTask {throw 'Unexpected removal'}
function Stop-ScheduledTask {throw 'Unexpected stop'}
$request=[pscustomobject]@{operation='OP';task_name='AigentHive-UsageMonitor-0123456789abcdef';executable='owned';arguments='owned';allow_existing_exact=$true}
CHANGE
$rejected=$false
try {
"""
        for change in ["$task.Principal.UserId='foreign-user'", "$task.Principal.RunLevel=1", "$task.Settings.Enabled=$false"]:
            operations = ("register", "start") if "Enabled" in change else ("register", "start", "unregister")
            for operation in operations:
                source = fixture.replace("'OP'", repr(operation)).replace("CHANGE", change) + script + r"""
} catch {$rejected=$true}
if(-not $rejected){throw 'Changed task accepted'}
@{rejected=$true}|ConvertTo-Json -Compress
"""
                self.assertTrue(self.powershell(source)["rejected"])


class NoExternalStop(unittest.TestCase):
    """UM-4 (ADR-0032): Hive has no code that stops or interrupts another program's work."""

    # Codex Desktop's private pipe, the app-server interrupt and the removed options.
    FORBIDDEN = ("codex-ipc", "turn/interrupt", "thread-follower", "HiveDesktopPipe", "desktop-stop on",
                 "--confirm-session-interruption", "terminationBehavior", "stopReason")

    def test_the_program_has_no_call_that_stops_another_programs_work(self):
        found = []
        for path in sorted((ROOT / "crates").rglob("*")):
            if path.suffix not in {".rs", ".ps1"} or "tests" in path.parts or path.name.endswith("tests.rs"):
                continue
            text = path.read_text(encoding="utf-8").split("#[cfg(test)]\nmod tests {", 1)[0]
            found += [f"{path.relative_to(ROOT)}: {word}" for word in self.FORBIDDEN if word in text]
        self.assertEqual(found, [])

    def test_the_monitor_ends_only_its_own_helper_processes(self):
        folder = ROOT / "crates/hive-cli/src/usage_monitor"
        sources = [ROOT / "crates/hive-cli/src/usage_monitor.rs", *folder.rglob("*.rs"), *folder.rglob("*.ps1")]
        for path in sources:
            text = path.read_text(encoding="utf-8")
            for word in ("Stop-Process", "taskkill", "CloseMainWindow", "TerminateProcess", ".Kill("):
                self.assertNotIn(word, text, f"{path.name} can end a foreign process")

    def test_no_shipped_hook_answer_ends_a_turn_or_blocks_a_request(self):
        hook = (ROOT / "crates/hive-cli/src/usage_tools/hook.rs").read_text(encoding="utf-8")
        for word in ('"continue"', '"block"', '"terminate"', '"decision": "deny"'):
            self.assertNotIn(word, hook)
        # The one refusal is the start of a new subagent or session.
        self.assertEqual(hook.count('"permissionDecision": "deny"'), 1)


if __name__ == "__main__":
    unittest.main()
