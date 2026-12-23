#!/usr/bin/env python3
"""Hostile black-box conformance for the shipping usage-control surface."""

from __future__ import annotations

import hashlib
import json
import os
import stat
import subprocess
import time
import unittest
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker

from tests.conformance.support.harness import (
    ACTION_RESULT_SCHEMA,
    Phase1CliTestCase,
    REPOSITORY_ROOT,
    snapshot_tree,
    read_yaml,
    write_yaml,
)

RAW_ACCOUNT = "usage-guard@example.invalid"
ACCOUNT_DIGEST = "sha256:" + hashlib.sha256(RAW_ACCOUNT.encode()).hexdigest()
CODEXBAR_FIXTURE = (
    REPOSITORY_ROOT / "tests/fixtures/usage/codexbar_fixture.py"
).read_text(encoding="utf-8")
CODEX_UNSUPPORTED_FIXTURE = (
    REPOSITORY_ROOT / "tests/fixtures/usage/codex_unsupported_fixture.py"
).read_text(encoding="utf-8")

HARNESS_CONFIG = """\
schema_version = 1
harness_version = "0.7.0"
source_release_version = "0.7.0"
project_name = "usage-control"
primary_host = "codex"
usage_guard_enabled = true
codexbar_fallback_enabled = true
usage_stop_remaining_percent = 10
foreign_preserved = "exact bytes"
"""

USER_CONFIG = """\
schema_version: 1
interface_language: en
wiki:
  enabled: true
  language: both
  backend: markdown
profile:
  contexts:
    - non-developer
persona:
  id: balanced
selected_hosts:
  - codex
skills:
  mode: all
update_check:
  enabled: false
usage_guard:
  enabled: true
  stop_remaining_percent: 20
  codexbar_fallback_enabled: false
  project_overrides: {}
  discord:
    enabled: false
    request_privacy: summary
    message_fields:
      - remaining-usage
      - project
"""


class ShippingUsageControlConformance(Phase1CliTestCase):
    def manual_policy(self, fallback: bool) -> None:
        path = self.setup_user_root / ".hive/config/user-setup.yml"
        config = read_yaml(path)
        config["schema_version"] = 2
        config["interface_language"] = "ko"
        config["usage_guard"].pop("enabled", None)
        config["usage_guard"].pop("quota_reset_guard_enabled", None)
        config["usage_guard"].update({
            "enforcement_enabled": False, "warnings_enabled": True, "codexbar_fallback_enabled": fallback,
            "preflight": {"threshold_enabled": True, "reset_enabled": True,
                          "zero_quota_enabled": True, "observation_failure": "block"},
            "midway": {"enabled": True, "threshold_enabled": True, "reset_enabled": True,
                       "zero_quota_enabled": True, "observation_failure": "stop"},
        })
        write_yaml(path, config)

    def test_manual_usage_zero_is_observation_only_with_protection_off(self) -> None:
        self.manual_policy(True)
        self.write_halt(session_id="kept-manual", process_id=77, decision="usage-reset")
        marker = self.setup_user_root / ".hive/runtime/usage-guard/foreign-history.txt"
        marker.parent.mkdir(parents=True, exist_ok=True)
        marker.write_bytes(b"old opaque state must stay unchanged")
        before_user, before_project = snapshot_tree(self.setup_user_root), snapshot_tree(self.consumer)
        log = self.work_root / "manual-sensor.jsonl"
        process, result = self.invoke("usage", "show", "--host", "codex", "--user-root", str(self.setup_user_root),
                                      "--account-digest", ACCOUNT_DIGEST, sensor_case="zero",
                                      extra_environment={"FAKE_CODEXBAR_LOG": str(log)})
        self.assert_result(process, result, action="ShowUsageStatus", exit_code=0, status="success", code="hive.usage-observed")
        data = result["data"]
        self.assertEqual(data["scope"], "manual-observation")
        self.assertFalse(data["authorizes_dispatch"])
        self.assertFalse(data["writes_hive_state"])
        self.assertTrue(any(window["remaining_percent"] == 0 for window in data["snapshot"]["windows"]))
        self.assertEqual(data["snapshot"]["account_digest"], ACCOUNT_DIGEST)
        self.assertIn("사용량", result["message"])
        self.assertNotIn(RAW_ACCOUNT, process.stdout)
        calls = [json.loads(line) for line in log.read_text().splitlines()]
        self.assertEqual(sum(call[:1] == ["usage"] for call in calls), 1)
        self.assertEqual(result["changed_paths"], [])
        self.assertEqual(snapshot_tree(self.setup_user_root), before_user)
        self.assertEqual(snapshot_tree(self.consumer), before_project)

    def test_manual_usage_requires_saved_fallback_and_settings_guide_never_samples(self) -> None:
        self.manual_policy(False)
        log = self.work_root / "unwanted-manual-sensor.txt"
        program = "import os\nfrom pathlib import Path\nPath(os.environ['MANUAL_SENSOR_LOG']).write_text('called')\nraise SystemExit(89)\n"
        for name in ("codex", "codexbar"):
            script = self.fake_bin / (name + ".py" if os.name == "nt" else name)
            script.write_text(("" if os.name == "nt" else f"#!{os.sys.executable}\n") + program, encoding="utf-8")
        environment = {"MANUAL_SENSOR_LOG": str(log)}
        before = snapshot_tree(self.setup_user_root)
        process, shown = self.invoke("setup", "--scope", "user", "--show", "--user-root", str(self.setup_user_root),
                                     extra_environment=environment)
        self.assertEqual(process.returncode, 0, shown)
        self.assertTrue(any("hive usage show --host codex" in value for value in shown["data"]["manual_usage_commands"]))
        self.assertFalse(log.exists())
        for quiet in (False, True):
            command = [str(self.hive_binary), "setup", "--scope", "user", "--show", "--non-interactive",
                       "--user-root", str(self.setup_user_root), *(["--quiet"] if quiet else [])]
            view = subprocess.run(command, env={**os.environ, "PATH": str(self.fake_bin), **environment},
                                  capture_output=True, text=True, timeout=10)
            self.assertEqual(view.returncode, 0, view.stderr)
            self.assertEqual("hive usage show" in view.stderr, not quiet)
            self.assertFalse(log.exists())
        # Keep native unavailable; a fallback probe would write the separate marker.
        fallback_log = self.work_root / "forbidden-fallback.jsonl"
        self._write_fake_codexbar()
        process, result = self.invoke("usage", "show", "--host", "codex", "--user-root", str(self.setup_user_root),
                                      extra_environment={**environment, "FAKE_CODEXBAR_LOG": str(fallback_log)})
        self.assert_result(process, result, action="ShowUsageStatus", exit_code=2, status="error", code="hive.usage-observation-unavailable")
        self.assertNotIn("snapshot", result["data"])
        self.assertFalse(fallback_log.exists())
        self.assertEqual(snapshot_tree(self.setup_user_root), before)

    def test_v2_failure_notice_quiet_mode_does_not_claim_or_repeat_the_notice(self) -> None:
        path = self.setup_user_root / ".hive/config/user-setup.yml"
        config = read_yaml(path)
        config["schema_version"] = 2
        config["selected_hosts"] = ["claude"]
        config["usage_guard"].pop("enabled", None)
        config["usage_guard"].pop("quota_reset_guard_enabled", None)
        config["usage_guard"].update({
            "enforcement_enabled": True, "warnings_enabled": True, "codexbar_fallback_enabled": False,
            "preflight": {"threshold_enabled": True, "reset_enabled": False,
                          "zero_quota_enabled": False, "observation_failure": "warn"},
            "midway": {"enabled": False, "threshold_enabled": False, "reset_enabled": False,
                       "zero_quota_enabled": False, "observation_failure": "warn"},
        })
        write_yaml(path, config)
        (self.consumer / ".hive/config/harness.toml").write_text(
            HARNESS_CONFIG.replace('primary_host = "codex"', 'primary_host = "claude"'), encoding="utf-8")
        args = ("usage", "enforce", "--target", str(self.consumer), "--host", "claude",
                "--process-id", "101", "--user-root", str(self.setup_user_root))
        process, quiet = self.invoke(*args, "--session-id", "quiet", "--quiet")
        self.assertEqual(process.returncode, 0, quiet)
        self.assertEqual(quiet["code"], "hive.usage-observation-warning")
        self.assertIsNone(quiet["data"]["notice"])
        self.assertFalse((self.setup_user_root / ".hive/runtime/usage-notices").exists())
        process, first = self.invoke(*args, "--session-id", "visible")
        self.assertEqual(process.returncode, 0, first)
        self.assertEqual(first["data"]["notice"]["kind"], "observation-unavailable")
        process, repeated = self.invoke(*args, "--session-id", "different-session")
        self.assertEqual(process.returncode, 0, repeated)
        self.assertIsNone(repeated["data"]["notice"])
        config["usage_guard"]["preflight"]["observation_failure"] = "block"
        write_yaml(path, config)
        # OV160-013 U1: the strict choice applies to invalid data, not to a missing measurement.
        process, strict = self.invoke(*args, "--session-id", "strict", "--quiet")
        self.assertEqual(process.returncode, 0, strict)
        self.assertEqual(strict["code"], "hive.usage-observation-warning")

    def test_v2_master_off_skips_sensors_and_preserves_legacy_runtime(self) -> None:
        config_path = self.setup_user_root / ".hive/config/user-setup.yml"
        config = read_yaml(config_path)
        config["schema_version"] = 2
        config["usage_guard"].pop("enabled", None)
        config["usage_guard"].pop("quota_reset_guard_enabled", None)
        config["usage_guard"].update({
            "enforcement_enabled": False, "warnings_enabled": True,
            "preflight": {"threshold_enabled": True, "reset_enabled": True,
                          "zero_quota_enabled": True, "observation_failure": "block"},
            "midway": {"enabled": True, "threshold_enabled": True, "reset_enabled": True,
                       "zero_quota_enabled": True, "observation_failure": "stop"},
        })
        write_yaml(config_path, config)
        harness = self.consumer / ".hive/config/harness.toml"
        harness.write_text(HARNESS_CONFIG.replace("0.7.0", "0.13.1"), encoding="utf-8")
        halt = self.write_halt(session_id="master-off", process_id=101, decision="usage-reset")
        halt.with_name("control.json").write_bytes(b"damaged predecessor control")
        log = self.work_root / "unexpected-sensor.txt"
        program = "import os\nfrom pathlib import Path\nPath(os.environ['HIVE_SENSOR_CALL_LOG']).write_text('called')\nraise SystemExit(89)\n"
        for name in ("codex", "codexbar"):
            script = self.fake_bin / (name + ".py" if os.name == "nt" else name)
            script.write_text(("" if os.name == "nt" else f"#!{os.sys.executable}\n") + program, encoding="utf-8")
        before_project = snapshot_tree(self.consumer)
        before_user = snapshot_tree(self.setup_user_root)
        for command, action in (("enforce", "CheckUsage"), ("status", "ShowUsageStatus")):
            process, result = self.invoke(
                "usage", command, "--target", str(self.consumer), "--host", "codex",
                "--session-id", "master-off", "--process-id", "101", "--user-root", str(self.setup_user_root),
                extra_environment={"HIVE_SENSOR_CALL_LOG": str(log)},
            )
            self.assert_result(process, result, action=action, exit_code=0, status="success", code="hive.usage-disabled")
            self.assertTrue(result["data"]["policy_evaluated"])
            self.assertFalse(result["data"]["enforcement_enabled"])
            self.assertFalse(result["data"]["observation_required"])
            self.assertFalse(result["data"]["authorizes_dispatch"])
        self.assertFalse(log.exists(), "a disabled policy invoked a sensor command")
        self.assertEqual(snapshot_tree(self.consumer), before_project)
        self.assertEqual(snapshot_tree(self.setup_user_root), before_user)

        source = self.work_root / "source-fixture"
        source.mkdir()
        (source / "hive-source.json").write_text("{}", encoding="utf-8")
        source_before = snapshot_tree(source)
        process, result = self.invoke(
            "usage", "enforce", "--target", str(source), "--host", "codex",
            "--session-id", "master-off", "--process-id", "101", "--user-root", str(self.setup_user_root),
            extra_environment={"HIVE_SENSOR_CALL_LOG": str(log)},
        )
        self.assert_result(process, result, action="CheckUsage", exit_code=0, status="success", code="hive.usage-disabled")
        self.assertEqual(snapshot_tree(source), source_before)
        self.assertEqual(snapshot_tree(self.setup_user_root), before_user)
        self.assertFalse(log.exists())

        config["usage_guard"]["enforcement_enabled"] = "false"
        write_yaml(config_path, config)
        process, result = self.invoke(
            "usage", "enforce", "--target", str(self.consumer), "--host", "codex",
            "--session-id", "master-off", "--process-id", "101", "--user-root", str(self.setup_user_root),
            extra_environment={"HIVE_SENSOR_CALL_LOG": str(log)},
        )
        self.assertNotEqual(process.returncode, 0, result)
        self.assertNotEqual(result["code"], "hive.usage-disabled")
        self.assertFalse(log.exists())

    def test_zero_threshold_keeps_protection_and_rejects_exhausted_credits(self) -> None:
        process, result = self.invoke("usage", "threshold", "--target", str(self.consumer),
                                      "--remaining-percent", "0")
        self.assertEqual(process.returncode, 0, result)
        arguments = ("usage", "enforce", "--target", str(self.consumer), "--session-id", "zero-floor",
                     "--process-id", "101", "--account-digest", ACCOUNT_DIGEST)
        allowed, allowed_result = self.invoke(*arguments, sensor_case="threshold")
        self.assertEqual(allowed.returncode, 0, allowed_result)
        self.assertTrue(allowed_result["data"]["guard_enabled"])
        self.assertTrue(allowed_result["data"]["zero_quota_guard_enabled"])
        for case in ("zero", "zero-with-credits", "weekly-zero-session-high"):
            blocked, blocked_result = self.invoke(*arguments, sensor_case=case)
            self.assertEqual(blocked.returncode, 3, blocked_result)
            self.assertEqual(blocked_result["code"], "hive.usage-quota-exhausted")
        before = snapshot_tree(self.consumer)
        for value in ("-1", "0.5", "100", "00"):
            rejected, _ = self.invoke("usage", "threshold", "--target", str(self.consumer),
                                      "--remaining-percent", value)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertEqual(snapshot_tree(self.consumer), before)

    def test_global_zero_is_valid_and_preserves_a_higher_project_floor(self) -> None:
        user_root = self.work_root / "zero-user"
        config = user_root / ".hive/config/user-setup.yml"
        config.parent.mkdir(parents=True)
        config.write_text(USER_CONFIG, encoding="utf-8")
        process, result = self.invoke("usage", "threshold", "--user-root", str(user_root),
                                      "--remaining-percent", "0")
        self.assertEqual(process.returncode, 0, result)
        self.assertIn("stop_remaining_percent: 0", config.read_text(encoding="utf-8"))
        status, result = self.invoke("usage", "status", "--target", str(self.consumer),
                                    "--user-root", str(user_root), "--session-id", "zero-project",
                                    "--process-id", "101")
        self.assertEqual(status.returncode, 0, result)
        self.assertEqual(result["data"]["global_threshold_remaining_percent"], 0)
        self.assertEqual(result["data"]["threshold_remaining_percent"], 10)

    def test_global_threshold_moves_every_guarded_host_window(self) -> None:
        user_root = self.work_root / "windows-user"
        config = user_root / ".hive/config/user-setup.yml"
        config.parent.mkdir(parents=True)
        config.write_text(USER_CONFIG.replace(
            "  project_overrides: {}\n",
            "  project_overrides: {}\n  host_windows:\n    codex:\n      five_hour_limit: true\n"
            "      guard: both\n      five_hour_stop_remaining_percent: 30\n"
            "      weekly_stop_remaining_percent: 10\n"), encoding="utf-8")
        process, result = self.invoke("usage", "threshold", "--user-root", str(user_root),
                                      "--remaining-percent", "15")
        self.assertEqual(process.returncode, 0, result)
        self.assertEqual(result["code"], "hive.usage-global-threshold-updated")
        self.assertEqual(result["data"]["host_windows_updated"], ["codex"])
        text = config.read_text(encoding="utf-8")
        self.assertIn("five_hour_stop_remaining_percent: 15", text)
        self.assertIn("weekly_stop_remaining_percent: 15", text)
        status, result = self.invoke("usage", "status", "--target", str(self.consumer),
                                    "--user-root", str(user_root), "--session-id", "windows-project",
                                    "--process-id", "101")
        self.assertEqual(status.returncode, 0, result)
        self.assertEqual(result["data"]["threshold_remaining_percent"], 15)
        self.assertEqual(result["data"]["guarded_windows"], [
            {"window": "session", "threshold_remaining_percent": 15},
            {"window": "weekly", "threshold_remaining_percent": 15}])

    def test_token_summary_preserves_historical_overrun_without_guard_authority(self) -> None:
        historical = json.loads((REPOSITORY_ROOT / "tests/results/readiness-host-acceptance-2026-09-27.json").read_text(encoding="utf-8"))
        request = {
            "schema_version": 1, "budget": historical["budget"], "budget_metric": "input",
            "sources": [{"source_digest": "sha256:" + hashlib.sha256(b"normalized-measurement").hexdigest(),
                "parent_digest": None, "coverage": "own", "cache_in_input": True,
                "baseline": {"input": 0, "output": 0, "cached_input": 0},
                "baseline_sequence": 0,
                "observations": [{"sequence": 1, "counters": {
                    "input": historical["reported_input_used"], "output": 0, "cached_input": 0}}],
                "final_observed": True}],
        }
        path = self.work_root / "normalized-usage.json"
        path.write_text(json.dumps(request), encoding="utf-8")
        before = snapshot_tree(self.consumer)
        process, result = self.invoke("usage", "summarize-tokens", "--request", str(path))
        self.assertEqual(process.returncode, 0, result)
        self.assertEqual(result["data"]["overrun"], historical["budget_overrun"])
        self.assertFalse(result["data"]["within_budget"])
        self.assertFalse(result["data"]["hard_cap_enforced"])
        self.assertFalse(result["data"]["authorizes_dispatch"])
        self.assertEqual(snapshot_tree(self.consumer), before)

    def setUp(self) -> None:
        super().setUp()
        self.consumer = self.work_root / "consumer"
        config = self.consumer / ".hive/config"
        config.mkdir(parents=True)
        (config / "harness.toml").write_text(HARNESS_CONFIG, encoding="utf-8")
        (self.consumer / "sentinel.bin").write_bytes(b"user-owned\n")
        self.fake_bin = self.work_root / "fake-bin"
        self.fake_bin.mkdir()
        self._write_fake_codex_unsupported()
        self._write_fake_codexbar()

    def _write_fake_codex_unsupported(self) -> None:
        if os.name == "nt":
            script = self.fake_bin / "codex.cmd"
            python = subprocess.list2cmdline([os.sys.executable])
            script.write_text(
                f'@{python} "%~dp0\\codex.py" %*\r\n',
                encoding="utf-8",
            )
            (self.fake_bin / "codex.py").write_text(
                CODEX_UNSUPPORTED_FIXTURE,
                encoding="utf-8",
            )
            return
        script = self.fake_bin / "codex"
        script.write_text(
            f"#!{os.sys.executable}\n{CODEX_UNSUPPORTED_FIXTURE}",
            encoding="utf-8",
        )
        script.chmod(script.stat().st_mode | stat.S_IXUSR)

    def _write_fake_codexbar(self) -> None:
        if os.name == "nt":
            script = self.fake_bin / "codexbar.cmd"
            python = subprocess.list2cmdline([os.sys.executable])
            script.write_text(
                f'@{python} "%~dp0\\codexbar.py" %*\r\n',
                encoding="utf-8",
            )
            (self.fake_bin / "codexbar.py").write_text(
                CODEXBAR_FIXTURE,
                encoding="utf-8",
            )
            return
        script = self.fake_bin / "codexbar"
        script.write_text(
            f"#!{os.sys.executable}\n{CODEXBAR_FIXTURE}",
            encoding="utf-8",
        )
        script.chmod(script.stat().st_mode | stat.S_IXUSR)

    def invoke(
        self,
        *arguments: str,
        sensor_case: str | None = None,
        extra_environment: dict[str, str] | None = None,
        stdin: str | None = None,
    ) -> tuple[object, dict[str, object]]:
        environment = {
            **os.environ,
            "PATH": str(self.fake_bin) + os.pathsep + os.environ.get("PATH", ""),
            **(extra_environment or {}),
        }
        if sensor_case is not None:
            environment["FAKE_CODEXBAR_CASE"] = sensor_case
        process = subprocess.run(
            [str(self.hive_binary), *arguments, "--output", "json"],
            cwd=self.consumer,
            check=False,
            text=True,
            capture_output=True,
            input=stdin,
            timeout=5,
            env=environment,
        )
        try:
            result = json.loads(process.stdout)
        except json.JSONDecodeError as error:
            self.fail(
                f"stdout must contain exactly one JSON result: {error}\n"
                f"stdout={process.stdout!r}\nstderr={process.stderr!r}"
            )
        Draft202012Validator(
            ACTION_RESULT_SCHEMA,
            format_checker=FormatChecker(),
        ).validate(result)
        return process, result

    def write_halt(
        self,
        *,
        session_id: str,
        process_id: int,
        decision: str = "halted",
    ) -> Path:
        digest = hashlib.sha256(b"codex\0" + session_id.encode()).hexdigest()
        path = (
            self.consumer
            / ".hive/runtime/usage-guard/sessions"
            / digest
            / "halt.json"
        )
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "host_scope": "codex",
                    "session_id_digest": f"sha256:{digest}",
                    "process_id": process_id,
                    "decision": decision,
                    "selected_window": "session",
                    "threshold_remaining_percent": 10,
                    "measured_at": 1_750_000_000,
                    "evidence_digest": "sha256:" + "a" * 64,
                    "revision": 1,
                },
                separators=(",", ":"),
                sort_keys=True,
            )
            + "\n",
            encoding="utf-8",
        )
        return path

    def assert_result(
        self,
        process: object,
        result: dict[str, object],
        *,
        action: str,
        exit_code: int,
        status: str,
        code: str,
    ) -> None:
        self.assertEqual(process.returncode, exit_code, process.stderr)
        self.assertEqual(result.get("action"), action)
        self.assertEqual(result.get("exit_code"), exit_code)
        self.assertEqual(result.get("status"), status)
        self.assertEqual(result.get("code"), code)

    def assert_preflight_only(self, result: dict[str, object]) -> None:
        data = result.get("data")
        self.assertIsInstance(data, dict)
        assert isinstance(data, dict)
        self.assertEqual(data.get("scope"), "automatic-dispatch-preflight")
        self.assertIs(data.get("authorizes_dispatch"), False)

    def test_status_defaults_to_enabled_without_creating_runtime_state(self) -> None:
        before = snapshot_tree(self.consumer)

        process, result = self.invoke(
            "usage",
            "status",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "101",
        )

        self.assert_result(
            process,
            result,
            action="ShowUsageStatus",
            exit_code=0,
            status="success",
            code="hive.usage-status",
        )
        self.assertEqual(result["data"]["threshold_remaining_percent"], 10)
        self.assertTrue(result["data"]["guard_enabled"])
        self.assertEqual(result["data"]["session_override"], "absent")
        self.assertEqual(result["data"]["halt_marker"], "absent")
        self.assertEqual(result["changed_paths"], [])
        self.assertEqual(snapshot_tree(self.consumer), before)

    def test_threshold_updates_only_the_owned_root_key_and_is_idempotent(self) -> None:
        process, result = self.invoke(
            "usage",
            "threshold",
            "--target",
            str(self.consumer),
            "--remaining-percent",
            "17",
        )

        self.assert_result(
            process,
            result,
            action="SetUsageThreshold",
            exit_code=0,
            status="success",
            code="hive.usage-threshold-updated",
        )
        config = (self.consumer / ".hive/config/harness.toml").read_text(
            encoding="utf-8"
        )
        self.assertEqual(
            config,
            HARNESS_CONFIG.replace(
                "usage_stop_remaining_percent = 10",
                "usage_stop_remaining_percent = 17",
            ),
        )
        self.assertEqual(
            result["changed_paths"], [".hive/config/harness.toml"]
        )
        self.assertTrue(result["data"]["session_recheck_required"])
        self.assertEqual(
            result["data"]["stored_project_threshold_remaining_percent"], 17
        )
        self.assertEqual((self.consumer / "sentinel.bin").read_bytes(), b"user-owned\n")

        repeated, repeated_result = self.invoke(
            "usage",
            "threshold",
            "--target",
            str(self.consumer),
            "--remaining-percent",
            "17",
        )
        self.assert_result(
            repeated,
            repeated_result,
            action="SetUsageThreshold",
            exit_code=0,
            status="success",
            code="hive.usage-threshold-unchanged",
        )
        self.assertEqual(repeated_result["changed_paths"], [])

    def test_non_hive_targets_have_no_guard_control_or_runtime_state(self) -> None:
        user_root = self.work_root / "usage-non-hive-user"
        user_config = user_root / ".hive/config"
        user_config.mkdir(parents=True, exist_ok=True)
        (user_config / "user-setup.yml").write_text(USER_CONFIG, encoding="utf-8")
        targets = [self.work_root / "empty", self.work_root / "custom-agents"]
        for target in targets:
            target.mkdir()
        (targets[1] / "AGENTS.md").write_text("# Custom project\n", encoding="utf-8")

        for index, target in enumerate(targets):
            process, result = self.invoke(
                "usage",
                "enforce",
                "--target",
                str(target),
                "--host",
                "codex",
                "--session-id",
                f"non-hive-{index}",
                "--process-id",
                "900",
                "--user-root",
                str(user_root),
            )
            self.assert_result(
                process,
                result,
                action="CheckUsage",
                exit_code=0,
                status="success",
                code="hive.usage-not-configured",
            )
            self.assertIs(result["data"]["guard_enabled"], False)
            self.assertIsNone(result["data"]["threshold_remaining_percent"])
            threshold, threshold_result = self.invoke(
                "usage",
                "threshold",
                "--target",
                str(target),
                "--remaining-percent",
                "40",
            )
            self.assert_result(
                threshold,
                threshold_result,
                action="SetUsageThreshold",
                exit_code=3,
                status="blocked",
                code="hive.usage-control-blocked",
            )
            self.assertFalse((target / ".hive").exists())
        self.assertFalse((user_root / ".hive/runtime").exists())

    def test_source_uses_explicit_global_threshold_without_source_runtime(self) -> None:
        user_root = self.work_root / "source-user"
        user_config = user_root / ".hive/config"
        user_config.mkdir(parents=True, exist_ok=True)
        (user_config / "user-setup.yml").write_text(USER_CONFIG, encoding="utf-8")
        source = self.work_root / "source"
        source.mkdir()
        (source / "hive-source.json").write_text("{}\n", encoding="utf-8")

        changed, changed_result = self.invoke(
            "usage",
            "threshold",
            "--user-root",
            str(user_root),
            "--remaining-percent",
            "5",
        )
        self.assert_result(
            changed,
            changed_result,
            action="SetUsageThreshold",
            exit_code=0,
            status="success",
            code="hive.usage-global-threshold-updated",
        )
        self.assertEqual(changed_result["data"]["scope"], "global")
        self.assertTrue(changed_result["data"]["session_recheck_required"])
        self.assertEqual(
            changed_result["data"]["stored_global_threshold_remaining_percent"], 5
        )

        status, status_result = self.invoke(
            "usage",
            "status",
            "--target",
            str(source),
            "--host",
            "codex",
            "--session-id",
            "source-session",
            "--process-id",
            "901",
            "--user-root",
            str(user_root),
        )
        self.assert_result(
            status,
            status_result,
            action="ShowUsageStatus",
            exit_code=0,
            status="success",
            code="hive.usage-status",
        )
        self.assertEqual(status_result["data"]["threshold_remaining_percent"], 5)
        self.assertEqual(
            status_result["data"]["global_threshold_remaining_percent"], 5
        )
        self.assertIsNone(
            status_result["data"]["project_threshold_remaining_percent"]
        )
        self.assertFalse((source / ".hive").exists())

    def test_source_rechecks_and_removes_a_legacy_halt_in_user_runtime(self) -> None:
        user_root = self.work_root / "source-recovery-user"
        user_config = user_root / ".hive/config"
        user_config.mkdir(parents=True, exist_ok=True)
        (user_config / "user-setup.yml").write_text(
            USER_CONFIG.replace("codexbar_fallback_enabled: false", "codexbar_fallback_enabled: true"),
            encoding="utf-8",
        )
        source = self.work_root / "source-recovery"
        source.mkdir()
        (source / "hive-source.json").write_text("{}\n", encoding="utf-8")
        session_id = "source-legacy-session"
        session_digest = hashlib.sha256(
            b"codex" + bytes([0]) + session_id.encode()
        ).hexdigest()
        target_scope = hashlib.sha256(str(source).encode()).hexdigest()
        marker = (
            user_root
            / ".hive/runtime/usage-guard/targets"
            / target_scope
            / "sessions"
            / session_digest
            / "halt.json"
        )
        marker.parent.mkdir(parents=True)
        marker.write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "host_scope": "codex",
                    "session_id_digest": f"sha256:{session_digest}",
                    "process_id": 901,
                    "decision": "halted",
                    "selected_window": "weekly",
                    "threshold_remaining_percent": 20,
                    "measured_at": 1_750_000_000,
                    "evidence_digest": "sha256:" + "a" * 64,
                    "revision": 1,
                },
                separators=(",", ":"),
                sort_keys=True,
            )
            + "\n",
            encoding="utf-8",
        )

        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(source),
            "--host",
            "codex",
            "--session-id",
            session_id,
            "--process-id",
            "902",
            "--user-root",
            str(user_root),
            sensor_case="allow",
        )
        self.assert_result(
            process,
            result,
            action="CheckUsage",
            exit_code=0,
            status="success",
            code="hive.usage-allowed",
        )
        self.assertEqual(result["data"]["recheck_reason"], "legacy-format")
        self.assertFalse(marker.exists())
        self.assertFalse((source / ".hive").exists())

    def test_threshold_rejects_invalid_primary_host_without_mutation(self) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        invalid = HARNESS_CONFIG.replace(
            'primary_host = "codex"',
            'primary_host = "unsupported"',
        )
        config.write_text(invalid, encoding="utf-8")

        process, result = self.invoke(
            "usage",
            "threshold",
            "--target",
            str(self.consumer),
            "--remaining-percent",
            "17",
        )

        self.assert_result(
            process,
            result,
            action="SetUsageThreshold",
            exit_code=3,
            status="blocked",
            code="hive.usage-control-blocked",
        )
        self.assertEqual(config.read_text(encoding="utf-8"), invalid)

    def test_threshold_rejects_oversized_config_without_mutation(self) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        oversized = HARNESS_CONFIG.encode() + b"#" + b"x" * (64 * 1024)
        config.write_bytes(oversized)

        process, result = self.invoke(
            "usage",
            "threshold",
            "--target",
            str(self.consumer),
            "--remaining-percent",
            "17",
        )

        self.assert_result(
            process,
            result,
            action="SetUsageThreshold",
            exit_code=2,
            status="error",
            code="hive.invalid-input",
        )
        self.assertEqual(config.read_bytes(), oversized)

    def test_session_disable_requires_confirmation_and_never_persists_raw_id(self) -> None:
        rejected, rejected_result = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "private-session-id",
            "--process-id",
            "202",
            "--action",
            "disable",
        )
        self.assert_result(
            rejected,
            rejected_result,
            action="ControlUsageSession",
            exit_code=2,
            status="error",
            code="hive.invalid-input",
        )

        process, result = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "private-session-id",
            "--process-id",
            "202",
            "--action",
            "disable",
            "--confirm-session-disable",
        )
        self.assert_result(
            process,
            result,
            action="ControlUsageSession",
            exit_code=0,
            status="success",
            code="hive.usage-session-disabled",
        )
        runtime = self.consumer / ".hive/runtime/usage-guard"
        persisted = b"".join(
            path.read_bytes() for path in runtime.rglob("*") if path.is_file()
        )
        self.assertNotIn(b"private-session-id", persisted)

        status, status_result = self.invoke(
            "usage",
            "status",
            "--target",
            str(self.consumer),
            "--session-id",
            "private-session-id",
            "--process-id",
            "202",
        )
        self.assert_result(
            status,
            status_result,
            action="ShowUsageStatus",
            exit_code=0,
            status="success",
            code="hive.usage-status",
        )
        self.assertFalse(status_result["data"]["guard_enabled"])
        self.assertEqual(status_result["data"]["session_override"], "current")

    def test_override_is_not_transferred_to_another_session_or_process(self) -> None:
        disabled, _ = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "303",
            "--action",
            "disable",
            "--confirm-session-disable",
        )
        self.assertEqual(disabled.returncode, 0, disabled.stderr)

        for session_id, process_id, expected_override in (
            ("session-b", "303", "absent"),
            ("session-a", "404", "stale"),
        ):
            with self.subTest(session_id=session_id, process_id=process_id):
                process, result = self.invoke(
                    "usage",
                    "status",
                    "--target",
                    str(self.consumer),
                    "--session-id",
                    session_id,
                    "--process-id",
                    process_id,
                )
                self.assertEqual(process.returncode, 0, process.stderr)
                self.assertTrue(result["data"]["guard_enabled"])
                self.assertEqual(
                    result["data"]["session_override"], expected_override
                )

    def test_legacy_halt_requires_same_session_recheck_without_bypass(self) -> None:
        marker = self.write_halt(session_id="session-a", process_id=606)

        for _ in range(2):
            process, result = self.invoke(
                "usage",
                "status",
                "--target",
                str(self.consumer),
                "--session-id",
                "session-a",
                "--process-id",
                "606",
            )
            self.assert_result(
                process,
                result,
                action="ShowUsageStatus",
                exit_code=3,
                status="blocked",
                code="hive.usage-recheck-required",
            )
            self.assertTrue(result["data"]["guard_enabled"])
            self.assertEqual(result["data"]["halt_marker"], "current")
            self.assertTrue(result["data"]["session_recheck_required"])

        allowed, allowed_result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "606",
            sensor_case="allow",
        )
        self.assert_result(
            allowed,
            allowed_result,
            action="CheckUsage",
            exit_code=0,
            status="success",
            code="hive.usage-allowed",
        )
        self.assertTrue(allowed_result["data"]["guard_enabled"])
        self.assertEqual(
            allowed_result["data"]["halt_transition"], "cleared-after-recheck"
        )
        self.assertFalse(marker.exists())
        self.assertFalse(marker.with_name("control.json").exists())

    def test_halt_marker_is_not_replayed_to_another_binding(self) -> None:
        self.write_halt(session_id="session-a", process_id=707)
        for session_id, process_id, expected in (
            ("session-b", "707", "absent"),
            ("session-a", "808", "stale"),
        ):
            process, result = self.invoke(
                "usage",
                "status",
                "--target",
                str(self.consumer),
                "--session-id",
                session_id,
                "--process-id",
                process_id,
            )
            self.assertEqual(process.returncode, 0, process.stderr)
            self.assertTrue(result["data"]["guard_enabled"])
            self.assertEqual(result["data"]["halt_marker"], expected)

    def test_enforce_rechecks_a_legacy_halt_from_another_process_without_bypass(
        self,
    ) -> None:
        self.write_halt(session_id="replayed-session", process_id=707)
        sensor_log = self.work_root / "replay-sensor.log"
        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "replayed-session",
            "--process-id",
            "808",
            sensor_case="allow",
            extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log)},
        )

        self.assert_result(
            process,
            result,
            action="CheckUsage",
            exit_code=0,
            status="success",
            code="hive.usage-allowed",
        )
        self.assertTrue(sensor_log.exists())
        self.assertFalse(
            self.consumer
            .joinpath(".hive/runtime/usage-guard/sessions")
            .joinpath(
                hashlib.sha256(b"codex" + bytes([0]) + b"replayed-session").hexdigest()
            )
            .joinpath("halt.json")
            .exists()
        )

    def test_enable_and_toggle_apply_only_to_the_current_binding(self) -> None:
        disabled, _ = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "505",
            "--action",
            "disable",
            "--confirm-session-disable",
        )
        self.assertEqual(disabled.returncode, 0, disabled.stderr)

        enabled, enabled_result = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "505",
            "--action",
            "enable",
        )
        self.assert_result(
            enabled,
            enabled_result,
            action="ControlUsageSession",
            exit_code=0,
            status="success",
            code="hive.usage-session-enabled",
        )

        missing_confirmation, result = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "505",
            "--action",
            "toggle",
        )
        self.assert_result(
            missing_confirmation,
            result,
            action="ControlUsageSession",
            exit_code=2,
            status="error",
            code="hive.invalid-input",
        )

        toggled_off, toggled_off_result = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "505",
            "--action",
            "toggle",
            "--confirm-session-disable",
        )
        self.assert_result(
            toggled_off,
            toggled_off_result,
            action="ControlUsageSession",
            exit_code=0,
            status="success",
            code="hive.usage-session-disabled",
        )

        toggled_on, toggled_on_result = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-a",
            "--process-id",
            "505",
            "--action",
            "toggle",
        )
        self.assert_result(
            toggled_on,
            toggled_on_result,
            action="ControlUsageSession",
            exit_code=0,
            status="success",
            code="hive.usage-session-enabled",
        )

    def test_enforce_allows_a_fresh_session_window_without_persisting_sensor_payload(
        self,
    ) -> None:
        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-allow",
            "--process-id",
            "901",
            "--account-digest",
            ACCOUNT_DIGEST,
            sensor_case="allow",
        )

        self.assert_result(
            process,
            result,
            action="CheckUsage",
            exit_code=0,
            status="success",
            code="hive.usage-allowed",
        )
        self.assertEqual(result["data"]["selected_window"], "session")
        self.assertEqual(result["data"]["host_scope"], "codex")
        self.assert_preflight_only(result)
        marker_path = self.consumer / result["changed_paths"][0]
        marker = json.loads(marker_path.read_text(encoding="utf-8"))
        self.assertEqual(marker["decision"], "observed")
        self.assertTrue(result["data"]["quota_reset_guard_baseline_updated"])
        self.assertNotIn(RAW_ACCOUNT, marker_path.read_text(encoding="utf-8"))
        self.assertNotIn(RAW_ACCOUNT, process.stdout)

    def test_claude_capture_is_sanitized_session_bound_and_native_limited(self) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            config.read_text(encoding="utf-8").replace(
                'primary_host = "codex"',
                'primary_host = "claude"',
            ),
            encoding="utf-8",
        )
        raw_session = "claude-private-session"
        reset = int(time.time()) + 3600
        capture, capture_result = self.invoke(
            "usage",
            "capture",
            "--host",
            "claude",
            "--target",
            str(self.consumer),
            "--stdin-json",
            stdin=json.dumps(
                {
                    "session_id": raw_session,
                    "version": "2.1.90",
                    "cwd": "/private/repository",
                    "transcript_path": "/private/transcript.jsonl",
                    "rate_limits": {
                        "five_hour": {
                            "used_percentage": 90,
                            "resets_at": reset,
                        },
                        "seven_day": {
                            "used_percentage": 1,
                            "resets_at": reset + 3600,
                        },
                    },
                }
            ),
        )
        self.assert_result(
            capture,
            capture_result,
            action="CaptureUsage",
            exit_code=0,
            status="success",
            code="hive.usage-capture-recorded",
        )
        capture_path = self.consumer / capture_result["changed_paths"][0]
        persisted = capture_path.read_text(encoding="utf-8")
        self.assertNotIn(raw_session, persisted)
        self.assertNotIn("/private/", persisted)

        sensor_log = self.work_root / "claude-sensor.log"
        enforced, enforced_result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            raw_session,
            "--process-id",
            "990",
            sensor_case="allow",
            extra_environment={
                "FAKE_CODEXBAR_LOG": str(sensor_log),
                "FAKE_CODEXBAR_PROVIDER": "claude",
            },
        )
        self.assert_result(
            enforced,
            enforced_result,
            action="CheckUsage",
            exit_code=3,
            status="blocked",
            code="hive.usage-limited",
        )
        self.assertEqual(enforced_result["data"]["selected_window"], "session")
        self.assertFalse(sensor_log.exists(), "native limited must not call CodexBar")

    def test_antigravity_capture_blocks_low_pool_without_fallback_or_raw_identity(self) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(config.read_text(encoding="utf-8").replace(
            'primary_host = "codex"', 'primary_host = "antigravity"'), encoding="utf-8")
        reset = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 3600))
        payload = {
            "conversation_id": "antigravity-private-session",
            "session_id": "antigravity-private-session",
            "version": "1.1.18", "email": RAW_ACCOUNT,
            "transcript_path": "/private/transcript",
            "quota": {
                "gemini-weekly": {"remaining_fraction": .9, "reset_time": reset},
                "3p-weekly": {"remaining_fraction": .01, "reset_time": reset},
            },
        }
        process, result = self.invoke("usage", "capture", "--host", "antigravity",
            "--target", str(self.consumer), "--stdin-json", stdin=json.dumps(payload))
        self.assertEqual(process.returncode, 0, result)
        capture_path = self.consumer / result["changed_paths"][0]
        persisted = capture_path.read_text(encoding="utf-8")
        for secret in [RAW_ACCOUNT, payload["conversation_id"], "/private/"]:
            self.assertNotIn(secret, persisted)
        sensor_log = self.work_root / "antigravity-fallback.log"
        process, result = self.invoke("usage", "enforce", "--target", str(self.consumer),
            "--session-id", payload["conversation_id"], "--process-id", "991",
            "--account-digest", ACCOUNT_DIGEST, sensor_case="allow",
            extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log), "FAKE_CODEXBAR_PROVIDER": "antigravity"})
        self.assert_result(process, result, action="CheckUsage", exit_code=3,
            status="blocked", code="hive.usage-limited")
        self.assertFalse(sensor_log.exists())
        before = capture_path.read_bytes()
        del payload["quota"]["3p-weekly"]
        process, result = self.invoke("usage", "capture", "--host", "antigravity",
            "--target", str(self.consumer), "--stdin-json", stdin=json.dumps(payload))
        self.assertNotEqual(process.returncode, 0)
        self.assertEqual(capture_path.read_bytes(), before)

    def test_desktop_get_usage_relay_is_strict_session_bound_and_gates_slots(self) -> None:
        # OV170-175: the desktop get_usage answer reaches Hive only through an agent relay.
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            config.read_text(encoding="utf-8").replace(
                'primary_host = "codex"', 'primary_host = "claude"'
            ),
            encoding="utf-8",
        )
        reset = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() + 3600))
        answer = {"plan": {"status": "ok", "plan": "Max", "windows": [
            {"label": "5-hour limit", "percentUsed": 30, "resetsAt": reset, "resetsIn": "1h"},
            {"label": "Weekly \u00b7 all models", "percentUsed": 37, "resetsAt": reset,
             "resetsIn": "1h"},
        ], "extraUsage": {"enabled": False, "currency": "USD"}}}
        binding = ("--target", str(self.consumer), "--session-id", "desktop-session",
            "--process-id", "77")
        relay = ("usage", "relay", "--host", "claude", "--source", "ccd.get_usage")
        process, result = self.invoke("usage", "relay", "status", *binding)
        self.assert_result(process, result, action="CheckUsageRelay", exit_code=3,
            status="blocked", code="hive.usage-relay-required")
        process, result = self.invoke(*relay, *binding, "--stdin-json",
            stdin=json.dumps({"five_hour": 30, "weekly": 37}))
        self.assert_result(process, result, action="RelayUsage", exit_code=4,
            status="unsupported", code="hive.usage-relay-schema-unknown")
        process, result = self.invoke(*relay, *binding, "--stdin-json", stdin=json.dumps(answer))
        self.assert_result(process, result, action="RelayUsage", exit_code=0,
            status="success", code="hive.usage-relay-recorded")
        self.assertEqual(result["data"]["trust"], "agent-relayed")
        persisted = (self.consumer / result["changed_paths"][0]).read_text(encoding="utf-8")
        for absent in ["Max", "USD", "desktop-session", "resetsIn"]:
            self.assertNotIn(absent, persisted)
        process, result = self.invoke("usage", "relay", "status", *binding)
        self.assert_result(process, result, action="CheckUsageRelay", exit_code=0,
            status="success", code="hive.usage-relay-current")
        self.assertEqual(result["data"]["max_slots"], 3)
        foreign = (*binding[:-1], "78")
        process, result = self.invoke(*relay, *foreign, "--stdin-json", stdin=json.dumps(answer))
        self.assert_result(process, result, action="RelayUsage", exit_code=3,
            status="blocked", code="hive.usage-relay-session-mismatch")

    def test_antigravity_native_unsupported_never_uses_codexbar(self) -> None:
        # Google's Antigravity terms prohibit third-party tools such as CodexBar from
        # accessing Antigravity, so only its own statusLine callback counts.
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            config.read_text(encoding="utf-8").replace(
                'primary_host = "codex"',
                'primary_host = "antigravity"',
            ),
            encoding="utf-8",
        )
        sensor_log = self.work_root / "antigravity-sensor.log"
        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "antigravity-session",
            "--process-id",
            "991",
            "--account-digest",
            ACCOUNT_DIGEST,
            sensor_case="allow",
            extra_environment={
                "FAKE_CODEXBAR_LOG": str(sensor_log),
                "FAKE_CODEXBAR_PROVIDER": "antigravity",
            },
        )
        self.assertNotEqual(result.get("code"), "hive.usage-allowed", result)
        self.assertFalse(sensor_log.exists(), "Antigravity must never call CodexBar")

        process, result = self.invoke(
            "usage",
            "fallback-install",
            "--host",
            "antigravity",
            "--dry-run",
        )
        self.assertNotEqual(process.returncode, 0, result)
        self.assertIn("Antigravity terms", json.dumps(result))

    def test_enforce_rechecks_a_latched_marker_and_blocks_quota_increase(
        self,
    ) -> None:
        sensor_log = self.work_root / "sensor.log"
        arguments = (
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-limited",
            "--process-id",
            "902",
            "--account-digest",
            ACCOUNT_DIGEST,
        )
        first, first_result = self.invoke(
            *arguments,
            sensor_case="threshold",
            extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log)},
        )
        self.assert_result(
            first,
            first_result,
            action="CheckUsage",
            exit_code=3,
            status="blocked",
            code="hive.usage-limited",
        )
        self.assertEqual(first_result["data"]["selected_window"], "session")
        self.assertEqual(len(sensor_log.read_text(encoding="utf-8").splitlines()), 2)
        marker_path = self.consumer / first_result["changed_paths"][0]
        marker = json.loads(marker_path.read_text(encoding="utf-8"))
        self.assertEqual(marker["host_scope"], "codex")
        self.assertEqual(marker["process_id"], 902)
        self.assertEqual(marker["decision"], "halted")
        self.assertEqual(marker["schema_version"], 2)
        self.assertEqual(marker["threshold_remaining_percent"], 10)
        self.assertEqual(marker["revision"], 1)
        self.assertNotIn(RAW_ACCOUNT, marker_path.read_text(encoding="utf-8"))

        repeated, repeated_result = self.invoke(
            *arguments,
            sensor_case="allow",
            extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log)},
        )
        self.assert_result(
            repeated,
            repeated_result,
            action="CheckUsage",
            exit_code=3,
            status="blocked",
            code="hive.usage-reset",
        )
        self.assertEqual(len(sensor_log.read_text(encoding="utf-8").splitlines()), 4)
        self.assertEqual(json.loads(marker_path.read_text(encoding="utf-8"))["decision"], "usage-reset")

        # A fresh request can proceed without acknowledging or disabling protection.
        resumed, resumed_result = self.invoke(*arguments, sensor_case="allow",
            extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log)})
        self.assertEqual(resumed.returncode, 0, resumed.stderr)
        self.assertEqual(resumed_result["code"], "hive.usage-allowed")
        self.assertEqual(json.loads(marker_path.read_text(encoding="utf-8"))["decision"], "observed")
        self.assertEqual(len(sensor_log.read_text(encoding="utf-8").splitlines()), 6)
        restarted = list(arguments)
        restarted[restarted.index("--process-id") + 1] = "915"
        process, result = self.invoke(*restarted, sensor_case="allow")
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result["code"], "hive.usage-allowed")
        limited_again, limited_result = self.invoke(*restarted, sensor_case="threshold")
        self.assertEqual(limited_again.returncode, 3)
        self.assertEqual(limited_result["code"], "hive.usage-limited")

    def test_reset_comparison_reestablishes_baseline_after_process_change_or_expiry(self) -> None:
        for stale in ("process-changed", "expired"):
            with self.subTest(stale=stale):
                arguments = ["usage", "enforce", "--target", str(self.consumer),
                             "--session-id", "stale-reset-" + stale, "--process-id", "902"]
                first, result = self.invoke(*arguments, sensor_case="allow")
                self.assertEqual(first.returncode, 0, first.stderr)
                marker_path = self.consumer / result["changed_paths"][0]
                if stale == "process-changed":
                    arguments[-1] = "915"
                else:
                    marker = json.loads(marker_path.read_bytes())
                    marker["measured_at"] -= 120
                    for snapshot in marker["snapshots"]:
                        snapshot["measured_at_unix_seconds"] -= 120
                        snapshot["expires_at_unix_seconds"] -= 120
                    marker_path.write_text(json.dumps(marker), encoding="utf-8")
                fresh, result = self.invoke(*arguments, sensor_case="remaining-increase")
                self.assertEqual(fresh.returncode, 0, result)
                self.assertEqual(result["code"], "hive.usage-allowed")
                self.assertTrue(result["data"]["quota_reset_guard_enabled"])
                self.assertEqual(json.loads(marker_path.read_bytes())["decision"], "observed")
                for sensor_case, code in (("threshold", "hive.usage-limited"),
                                          ("zero", "hive.usage-quota-exhausted")):
                    blocked, result = self.invoke(*arguments, sensor_case=sensor_case)
                    self.assertEqual(blocked.returncode, 3, blocked.stderr)
                    self.assertEqual(result["code"], code)

    def test_first_resume_does_not_repeat_a_reset_already_handled_by_the_monitor(self) -> None:
        arguments = ("usage", "enforce", "--target", str(self.consumer), "--session-id", "handled-reset", "--process-id", "902")
        first, result = self.invoke(*arguments, sensor_case="allow")
        self.assertEqual(first.returncode, 0, first.stderr)
        marker_path = self.consumer / result["changed_paths"][0]
        before_reset = marker_path.read_bytes()
        refill, result = self.invoke(*arguments, sensor_case="remaining-increase")
        self.assertEqual(refill.returncode, 3, refill.stderr)
        marker = json.loads(marker_path.read_text(encoding="utf-8"))
        monitor = self.consumer / ".hive/runtime/usage-monitor/state.json"
        monitor.parent.mkdir(parents=True, exist_ok=True)
        monitor.write_text(json.dumps({"schema_version": 2, "generation": 1,
            "baseline": marker["snapshots"], "last_reset_dispatched_at": marker["measured_at"],
            "last_success": marker["measured_at"], "heartbeat": marker["measured_at"], "incident": None}), encoding="utf-8")
        marker_path.write_bytes(before_reset)  # A different observer still has the old baseline.
        resumed, result = self.invoke(*arguments, sensor_case="remaining-increase")
        self.assertEqual(resumed.returncode, 0, resumed.stderr)
        self.assertEqual(result["code"], "hive.usage-allowed")
        limited, result = self.invoke(*arguments, sensor_case="threshold")
        self.assertEqual(limited.returncode, 3, limited.stderr)
        self.assertEqual(result["code"], "hive.usage-limited")

    def test_reset_only_opt_out_preserves_threshold_and_is_bound_to_session_process(self) -> None:
        binding = ("--target", str(self.consumer), "--session-id", "reset-only",
                   "--process-id", "902")
        config_before = (self.consumer / ".hive/config/harness.toml").read_bytes()
        first, _ = self.invoke("usage", "enforce", *binding, sensor_case="allow")
        self.assertEqual(first.returncode, 0, first.stderr)
        disabled, result = self.invoke("usage", "session", *binding,
            "--action", "disable-reset-guard", "--confirm-reset-guard-disable")
        self.assertEqual(disabled.returncode, 0, disabled.stderr)
        self.assertTrue(result["data"]["guard_enabled"])
        self.assertFalse(result["data"]["quota_reset_guard_enabled"])
        self.assertFalse(result["data"]["authorizes_dispatch"])
        self.assertTrue(result["data"]["session_recheck_required"])
        increased, result = self.invoke("usage", "enforce", *binding,
                                        sensor_case="remaining-increase")
        self.assertEqual(increased.returncode, 0, increased.stderr)
        self.assertEqual(result["code"], "hive.usage-allowed")
        self.assertFalse(result["data"]["quota_reset_guard_enabled"])
        self.assertEqual((self.consumer / ".hive/config/harness.toml").read_bytes(), config_before)
        for variant in (binding, (*binding[:-1], "903"),
                        ("--target", str(self.consumer), "--session-id", "other", "--process-id", "902")):
            shown, status = self.invoke("usage", "status", *variant)
            self.assertEqual(shown.returncode, 0, shown.stderr)
            self.assertTrue(status["data"]["guard_enabled"])
            self.assertEqual(status["data"]["quota_reset_guard_enabled"], variant != binding)
        for case, code in (("threshold", "hive.usage-limited"), ("malformed", "hive.usage-unknown")):
            stopped, result = self.invoke("usage", "enforce", *binding, sensor_case=case)
            self.assertEqual(stopped.returncode, 3, stopped.stderr)
            self.assertEqual(result["code"], code)
        allowed, _ = self.invoke("usage", "enforce", *binding, sensor_case="allow")
        self.assertEqual(allowed.returncode, 0, allowed.stderr)
        enabled, result = self.invoke("usage", "session", *binding, "--action", "enable-reset-guard")
        self.assertEqual(enabled.returncode, 0, enabled.stderr)
        self.assertTrue(result["data"]["quota_reset_guard_enabled"])
        self.invoke("usage", "enforce", *binding, sensor_case="allow")
        reset, result = self.invoke("usage", "enforce", *binding, sensor_case="remaining-increase")
        self.assertEqual(reset.returncode, 3, reset.stderr)
        self.assertEqual(result["code"], "hive.usage-reset")
        changed, result = self.invoke("usage", "session", *binding,
            "--action", "disable-reset-guard", "--confirm-reset-guard-disable")
        self.assertEqual(changed.returncode, 0, changed.stderr)
        self.assertTrue(result["data"]["guard_enabled"])
        self.assertFalse(result["data"]["quota_reset_guard_enabled"])

    def test_reset_only_confirmation_cannot_disable_the_whole_guard(self) -> None:
        binding = ("--target", str(self.consumer), "--session-id", "reset-consent",
                   "--process-id", "902")
        before = snapshot_tree(self.consumer)
        for arguments in (
            ("--action", "disable-reset-guard"),
            ("--action", "disable-reset-guard", "--confirm-session-disable"),
            ("--action", "disable", "--confirm-reset-guard-disable"),
            ("--action", "enable", "--confirm-reset-guard-disable"),
        ):
            with self.subTest(arguments=arguments):
                refused, result = self.invoke("usage", "session", *binding, *arguments)
                self.assertEqual(refused.returncode, 2, refused.stderr)
                self.assertEqual(result["changed_paths"], [])
                self.assertEqual(snapshot_tree(self.consumer), before)

    def test_ordinary_disable_keeps_zero_guard_until_separate_opt_out(self) -> None:
        latched, latched_result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-bypass",
            "--process-id",
            "903",
            sensor_case="threshold",
        )
        self.assertEqual(latched.returncode, 3, latched.stderr)
        self.assertEqual(latched_result["code"], "hive.usage-limited")
        disabled, _ = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-bypass",
            "--process-id",
            "903",
            "--action",
            "disable",
            "--confirm-session-disable",
        )
        self.assertEqual(disabled.returncode, 0, disabled.stderr)

        empty_path = self.work_root / "empty-path"
        empty_path.mkdir()
        binding = ("--target", str(self.consumer), "--session-id", "session-bypass", "--process-id", "903")
        unknown, unknown_result = self.invoke("usage", "enforce", *binding,
                                             extra_environment={"PATH": str(empty_path)})
        # A session opt-out turns a missing measurement into a non-blocking result without a halt.
        self.assertEqual(unknown.returncode, 0, unknown_result)
        self.assertTrue(unknown_result["data"]["zero_quota_guard_enabled"])
        self.assertEqual(unknown_result["code"], "hive.usage-session-bypassed")
        self.assertFalse(unknown_result["data"]["observation_available"])
        self.assertFalse(any("halt" in path for path in unknown_result["changed_paths"]))
        opted_out, opt_out_result = self.invoke("usage", "session", *binding,
            "--action", "disable-zero-quota-guard", "--confirm-zero-quota-guard-disable")
        self.assertEqual(opted_out.returncode, 0, opt_out_result)
        bypassed, bypassed_result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-bypass",
            "--process-id",
            "903",
            extra_environment={"PATH": str(empty_path)},
        )
        self.assert_result(
            bypassed,
            bypassed_result,
            action="CheckUsage",
            exit_code=0,
            status="success",
            code="hive.usage-session-bypassed",
        )
        self.assert_preflight_only(bypassed_result)

        enabled, _ = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-bypass",
            "--process-id",
            "903",
            "--action",
            "enable",
        )
        self.assertEqual(enabled.returncode, 0, enabled.stderr)
        # The non-blocking unknown kept the latched measurement as the reset baseline, so the
        # first recheck reports the increase once; the next request rechecks normally.
        reset, reset_result = self.invoke("usage", "enforce", *binding, sensor_case="allow")
        self.assertEqual(reset.returncode, 3, reset_result)
        self.assertEqual(reset_result["code"], "hive.usage-reset")
        blocked, blocked_result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "session-bypass",
            "--process-id",
            "903",
            sensor_case="allow",
        )
        self.assertEqual(blocked.returncode, 0, blocked.stderr)
        self.assertEqual(blocked_result["code"], "hive.usage-allowed")
        self.assertFalse(blocked_result["data"]["zero_quota_guard_enabled"])

    def test_zero_quota_overrides_session_disable_and_cannot_be_acknowledged(self) -> None:
        binding = ("--target", str(self.consumer), "--session-id", "zero-bypass", "--process-id", "907")
        disabled, _ = self.invoke("usage", "session", *binding, "--action", "disable", "--confirm-session-disable")
        self.assertEqual(disabled.returncode, 0)
        for case in ("zero", "weekly-zero-session-high"):
            process, result = self.invoke("usage", "enforce", *binding, sensor_case=case)
            self.assertEqual(process.returncode, 3, result)
            self.assertEqual(result["code"], "hive.usage-quota-exhausted")
            self.assertTrue(result["data"]["zero_quota_guard_enabled"])
            self.assertFalse(result["data"]["guard_enabled"])
            self.assertFalse(result["data"]["active_turn_interruption_verified"])
            halted, status = self.invoke("usage", "status", *binding)
            self.assertEqual(halted.returncode, 3, status)
            rejected, _ = self.invoke("usage", "session", *binding, "--action", "acknowledge-reset", "--confirm-reset", status["data"]["halt_digest"])
            self.assertNotEqual(rejected.returncode, 0)
        restored, result = self.invoke("usage", "enforce", *binding, sensor_case="one-window-low")
        self.assertEqual(restored.returncode, 0, result)
        self.assertEqual(result["code"], "hive.usage-allowed")

    def test_enforce_uses_weekly_only_as_fallback_and_supports_unique_account(
        self,
    ) -> None:
        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "weekly-only",
            "--process-id",
            "904",
            sensor_case="weekly-only",
        )
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result["code"], "hive.usage-allowed")
        self.assertEqual(result["data"]["selected_window"], "weekly")
        self.assert_preflight_only(result)

        duplicate, duplicate_result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "ambiguous-account",
            "--process-id",
            "905",
            sensor_case="duplicate-account",
        )
        self.assertEqual(duplicate.returncode, 3, duplicate.stderr)
        self.assertEqual(duplicate_result["code"], "hive.usage-unknown")
        self.assertEqual(duplicate_result["data"]["selected_window"], "unknown")

    def test_unknown_sensor_state_is_latched_without_raw_payload(self) -> None:
        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "unknown",
            "--process-id",
            "906",
            "--account-digest",
            ACCOUNT_DIGEST,
            sensor_case="malformed",
        )
        self.assertEqual(process.returncode, 3, process.stderr)
        self.assertEqual(result["code"], "hive.usage-unknown")
        marker = (self.consumer / result["changed_paths"][0]).read_text(
            encoding="utf-8"
        )
        self.assertNotIn(RAW_ACCOUNT, marker)
        self.assertNotIn("{not-json", marker)
        self.assertEqual(json.loads(marker)["decision"], "usage-unknown")

    def test_enforce_rejects_malformed_oversized_and_symlink_halt_markers(
        self,
    ) -> None:
        session_id = "hostile-marker"
        digest = hashlib.sha256(b"codex\0" + session_id.encode()).hexdigest()
        marker = (
            self.consumer
            / ".hive/runtime/usage-guard/sessions"
            / digest
            / "halt.json"
        )
        marker.parent.mkdir(parents=True)
        invalid_evidence = (
            json.dumps(
                {
                    "schema_version": 1,
                    "host_scope": "codex",
                    "session_id_digest": "sha256:" + digest,
                    "process_id": 907,
                    "decision": "halted",
                    "selected_window": "session",
                    "threshold_remaining_percent": 10,
                    "measured_at": 1_750_000_000,
                    "evidence_digest": "raw-provider-payload",
                    "revision": 1,
                },
                separators=(",", ":"),
                sort_keys=True,
            )
            + "\n"
        ).encode()
        marker.write_bytes(b"{not-json\n")
        recovered, recovered_result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            session_id,
            "--process-id",
            "907",
            sensor_case="allow",
        )
        self.assert_result(
            recovered,
            recovered_result,
            action="CheckUsage",
            exit_code=0,
            status="success",
            code="hive.usage-allowed",
        )
        self.assertEqual(json.loads(marker.read_text(encoding="utf-8"))["decision"], "observed")
        self.assertTrue(recovered_result["data"]["quota_reset_guard_baseline_updated"])
        self.assertNotIn("{not-json", marker.read_text(encoding="utf-8"))

        for payload in (b"x" * (16 * 1024 + 1), invalid_evidence):
            with self.subTest(size=len(payload)):
                marker.write_bytes(payload)
                process, result = self.invoke(
                    "usage",
                    "enforce",
                    "--target",
                    str(self.consumer),
                    "--session-id",
                    session_id,
                    "--process-id",
                    "907",
                    sensor_case="allow",
                )
                self.assertEqual(process.returncode, 3, process.stderr)
                self.assertEqual(result["code"], "hive.usage-control-blocked")
                self.assertEqual(marker.read_bytes(), payload)

        if os.name != "nt":
            outside = self.work_root / "outside-marker"
            outside.write_bytes(b"user-owned\n")
            marker.unlink()
            marker.symlink_to(outside)
            process, result = self.invoke(
                "usage",
                "enforce",
                "--target",
                str(self.consumer),
                "--session-id",
                session_id,
                "--process-id",
                "907",
                sensor_case="allow",
            )
            self.assertEqual(process.returncode, 3, process.stderr)
            self.assertEqual(result["code"], "hive.usage-control-blocked")
            self.assertEqual(outside.read_bytes(), b"user-owned\n")

    def test_host_scope_changes_session_digest_and_wrong_fallback_provider_fails_closed(
        self,
    ) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            HARNESS_CONFIG.replace('primary_host = "codex"', 'primary_host = "claude"'),
            encoding="utf-8",
        )
        sensor_log = self.work_root / "unused-sensor.log"
        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "same-session",
            "--process-id",
            "908",
            sensor_case="allow",
            extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log)},
        )
        # OV160-013 U1: no qualified Claude measurement warns; it never authorizes a fake value.
        self.assertEqual(process.returncode, 0, result)
        self.assertEqual(result["code"], "hive.usage-observation-warning")
        self.assertEqual(result["data"]["observation_available"], False)
        self.assertEqual(result["data"]["host_scope"], "claude")
        expected = "sha256:" + hashlib.sha256(
            b"claude\0same-session"
        ).hexdigest()
        self.assertEqual(result["data"]["session_id_digest"], expected)
        self.assertEqual(
            len(sensor_log.read_text(encoding="utf-8").splitlines()),
            2,
            "missing Claude capture must try the qualified fallback once",
        )

    def test_missing_claude_capture_and_fallback_offer_exact_install_preview(
        self,
    ) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            HARNESS_CONFIG.replace(
                'primary_host = "codex"',
                'primary_host = "claude"',
            ),
            encoding="utf-8",
        )
        empty_path = self.work_root / "empty-fallback-path"
        empty_path.mkdir()

        process, result = self.invoke(
            "usage",
            "enforce",
            "--target",
            str(self.consumer),
            "--session-id",
            "missing-fallback",
            "--process-id",
            "909",
            extra_environment={"PATH": str(empty_path)},
        )

        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result["code"], "hive.usage-observation-warning")
        self.assertIn(
            "hive usage fallback-install --host claude --dry-run --output json",
            result["next_action"],
        )
        self.assertNotIn("<host>", result["next_action"])

    @unittest.skipIf(os.name == "nt", "symlink fixture is POSIX-specific")
    def test_threshold_rejects_a_symlinked_owned_config(self) -> None:
        real = self.work_root / "outside.toml"
        real.write_text(HARNESS_CONFIG, encoding="utf-8")
        config = self.consumer / ".hive/config/harness.toml"
        config.unlink()
        config.symlink_to(real)
        before = real.read_bytes()

        process, result = self.invoke(
            "usage",
            "threshold",
            "--target",
            str(self.consumer),
            "--remaining-percent",
            "25",
        )

        self.assert_result(
            process,
            result,
            action="SetUsageThreshold",
            exit_code=3,
            status="blocked",
            code="hive.usage-control-blocked",
        )
        self.assertEqual(real.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
