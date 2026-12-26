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
    session_uuid,
    snapshot_tree,
    read_yaml,
    write_yaml,
)

RAW_ACCOUNT = "usage-monitor@example.invalid"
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
usage_monitor_enabled = true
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
usage_monitor:
  enabled: true
  threshold_remaining_percent: 20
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
        config["schema_version"] = 3
        config["interface_language"] = "ko"
        config["usage_monitor"].pop("enabled", None)
        config["usage_monitor"].pop("quota_reset_enabled", None)
        config["usage_monitor"].update({
            "monitor_enabled": False, "warnings_enabled": True, "codexbar_fallback_enabled": fallback,
            "preflight": {"threshold_enabled": True, "reset_enabled": True,
                          "zero_quota_enabled": True, "observation_failure": "block"},
            "midway": {"enabled": True, "threshold_enabled": True, "reset_enabled": True,
                       "zero_quota_enabled": True, "observation_failure": "stop"},
        })
        write_yaml(path, config)

    def test_manual_usage_zero_is_observation_only_with_protection_off(self) -> None:
        self.manual_policy(True)
        marker = self.setup_user_root / ".hive/runtime/usage-readings/foreign-history.txt"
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
        config["schema_version"] = 3
        config["selected_hosts"] = ["claude"]
        config["usage_monitor"].pop("enabled", None)
        config["usage_monitor"].pop("quota_reset_enabled", None)
        config["usage_monitor"].update({
            "monitor_enabled": True, "warnings_enabled": True, "codexbar_fallback_enabled": False,
            "preflight": {"threshold_enabled": True, "reset_enabled": False,
                          "zero_quota_enabled": False, "observation_failure": "warn"},
            "midway": {"enabled": False, "threshold_enabled": False, "reset_enabled": False,
                       "zero_quota_enabled": False, "observation_failure": "warn"},
        })
        write_yaml(path, config)
        (self.consumer / ".hive/config/harness.toml").write_text(
            HARNESS_CONFIG.replace('primary_host = "codex"', 'primary_host = "claude"'), encoding="utf-8")
        args = ("usage", "check", "--target", str(self.consumer), "--host", "claude",
                "--process-id", "101", "--user-root", str(self.setup_user_root))
        process, quiet = self.invoke(*args, "--session-id", session_uuid("quiet"), "--quiet")
        self.assertEqual(process.returncode, 0, quiet)
        self.assertEqual(quiet["code"], "hive.usage-observation-warning")
        self.assertIsNone(quiet["data"]["notice"])
        self.assertFalse((self.setup_user_root / ".hive/runtime/usage-notices").exists())
        process, first = self.invoke(*args, "--session-id", session_uuid("visible"))
        self.assertEqual(process.returncode, 0, first)
        self.assertEqual(first["data"]["notice"]["kind"], "observation-unavailable")
        process, repeated = self.invoke(*args, "--session-id", session_uuid("different-session"))
        self.assertEqual(process.returncode, 0, repeated)
        self.assertIsNone(repeated["data"]["notice"])
        config["usage_monitor"]["preflight"]["observation_failure"] = "block"
        write_yaml(path, config)
        # OV160-013 U1: the strict choice applies to invalid data, not to a missing measurement.
        process, strict = self.invoke(*args, "--session-id", session_uuid("strict"), "--quiet")
        self.assertEqual(process.returncode, 0, strict)
        self.assertEqual(strict["code"], "hive.usage-observation-warning")

    def test_v2_master_off_skips_sensors_and_preserves_legacy_runtime(self) -> None:
        config_path = self.setup_user_root / ".hive/config/user-setup.yml"
        config = read_yaml(config_path)
        config["schema_version"] = 3
        config["usage_monitor"].pop("enabled", None)
        config["usage_monitor"].pop("quota_reset_enabled", None)
        config["usage_monitor"].update({
            "monitor_enabled": False, "warnings_enabled": True,
            "preflight": {"threshold_enabled": True, "reset_enabled": True,
                          "zero_quota_enabled": True, "observation_failure": "block"},
            "midway": {"enabled": True, "threshold_enabled": True, "reset_enabled": True,
                       "zero_quota_enabled": True, "observation_failure": "stop"},
        })
        write_yaml(config_path, config)
        harness = self.consumer / ".hive/config/harness.toml"
        harness.write_text(HARNESS_CONFIG.replace("0.7.0", "0.13.1"), encoding="utf-8")
        digest = hashlib.sha256(b"codex\0master-off").hexdigest()
        control = self.consumer / ".hive/runtime/usage-readings/sessions" / digest / "control.json"
        control.parent.mkdir(parents=True, exist_ok=True)
        control.write_bytes(b"damaged predecessor control")
        log = self.work_root / "unexpected-sensor.txt"
        program = "import os\nfrom pathlib import Path\nPath(os.environ['HIVE_SENSOR_CALL_LOG']).write_text('called')\nraise SystemExit(89)\n"
        for name in ("codex", "codexbar"):
            script = self.fake_bin / (name + ".py" if os.name == "nt" else name)
            script.write_text(("" if os.name == "nt" else f"#!{os.sys.executable}\n") + program, encoding="utf-8")
        before_project = snapshot_tree(self.consumer)
        before_user = snapshot_tree(self.setup_user_root)
        for command, action in (("check", "CheckUsage"), ("status", "ShowUsageStatus")):
            process, result = self.invoke(
                "usage", command, "--target", str(self.consumer), "--host", "codex",
                "--session-id", session_uuid("master-off"), "--process-id", "101", "--user-root", str(self.setup_user_root),
                extra_environment={"HIVE_SENSOR_CALL_LOG": str(log)},
            )
            self.assert_result(process, result, action=action, exit_code=0, status="success", code="hive.usage-disabled")
            self.assertTrue(result["data"]["policy_evaluated"])
            self.assertFalse(result["data"]["monitor_enabled"])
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
            "usage", "check", "--target", str(source), "--host", "codex",
            "--session-id", session_uuid("master-off"), "--process-id", "101", "--user-root", str(self.setup_user_root),
            extra_environment={"HIVE_SENSOR_CALL_LOG": str(log)},
        )
        self.assert_result(process, result, action="CheckUsage", exit_code=0, status="success", code="hive.usage-disabled")
        self.assertEqual(snapshot_tree(source), source_before)
        self.assertEqual(snapshot_tree(self.setup_user_root), before_user)
        self.assertFalse(log.exists())

        config["usage_monitor"]["monitor_enabled"] = "false"
        write_yaml(config_path, config)
        process, result = self.invoke(
            "usage", "check", "--target", str(self.consumer), "--host", "codex",
            "--session-id", session_uuid("master-off"), "--process-id", "101", "--user-root", str(self.setup_user_root),
            extra_environment={"HIVE_SENSOR_CALL_LOG": str(log)},
        )
        self.assertNotEqual(process.returncode, 0, result)
        self.assertNotEqual(result["code"], "hive.usage-disabled")
        self.assertFalse(log.exists())

    def test_a_zero_threshold_holds_automatic_work_only_at_zero(self) -> None:
        process, result = self.invoke("usage", "threshold", "--target", str(self.consumer),
                                      "--remaining-percent", "0")
        self.assertEqual(process.returncode, 0, result)
        arguments = ("usage", "check", "--target", str(self.consumer), "--session-id", session_uuid("zero-floor"),
                     "--process-id", "101", "--account-digest", ACCOUNT_DIGEST)
        allowed, allowed_result = self.invoke(*arguments, sensor_case="threshold")
        self.assertEqual(allowed.returncode, 0, allowed_result)
        self.assertTrue(allowed_result["data"]["threshold_enabled"])
        self.assertIsNone(allowed_result["data"]["auto"]["block"])
        for case in ("zero", "zero-with-credits", "weekly-zero-session-high"):
            empty, empty_result = self.invoke(*arguments, sensor_case=case)
            self.assertEqual(empty.returncode, 0, empty_result)
            self.assertEqual(empty_result["data"]["auto"]["reason_code"], "hive.usage-auto-exhausted")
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
        self.assertIn("threshold_remaining_percent: 0", config.read_text(encoding="utf-8"))
        status, result = self.invoke("usage", "status", "--target", str(self.consumer),
                                    "--user-root", str(user_root), "--session-id", session_uuid("zero-project"),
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
            "      guard: both\n      five_hour_threshold_remaining_percent: 30\n"
            "      weekly_threshold_remaining_percent: 10\n"), encoding="utf-8")
        process, result = self.invoke("usage", "threshold", "--user-root", str(user_root),
                                      "--remaining-percent", "15")
        self.assertEqual(process.returncode, 0, result)
        self.assertEqual(result["code"], "hive.usage-global-threshold-updated")
        self.assertEqual(result["data"]["host_windows_updated"], ["codex"])
        text = config.read_text(encoding="utf-8")
        self.assertIn("five_hour_threshold_remaining_percent: 15", text)
        self.assertIn("weekly_threshold_remaining_percent: 15", text)
        status, result = self.invoke("usage", "status", "--target", str(self.consumer),
                                    "--user-root", str(user_root), "--session-id", session_uuid("windows-project"),
                                    "--process-id", "101")
        self.assertEqual(status.returncode, 0, result)
        self.assertEqual(result["data"]["threshold_remaining_percent"], 15)
        self.assertEqual(result["data"]["checked_windows"], [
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
            session_uuid("session-a"),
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
        self.assertTrue(result["data"]["threshold_enabled"])
        self.assertEqual(result["data"]["session_override"], "absent")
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

    def test_non_hive_targets_follow_the_user_setup_and_stay_untouched(self) -> None:
        # OV170-318: the user-wide setup judges a folder that is not a Hive project; its
        # runtime state stays in the user root.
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
                "check",
                "--target",
                str(target),
                "--host",
                "codex",
                "--session-id",
                session_uuid(f"non-hive-{index}"),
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
                code="hive.usage-observation-warning",
            )
            self.assertIs(result["data"]["threshold_enabled"], True)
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
            session_uuid("source-session"),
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
            session_uuid("private-session-id"),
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
            session_uuid("private-session-id"),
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
        runtime = self.consumer / ".hive/runtime/usage-readings"
        persisted = b"".join(
            path.read_bytes() for path in runtime.rglob("*") if path.is_file()
        )
        self.assertNotIn(session_uuid("private-session-id").encode(), persisted)

        status, status_result = self.invoke(
            "usage",
            "status",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("private-session-id"),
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
        self.assertFalse(status_result["data"]["threshold_enabled"])
        self.assertEqual(status_result["data"]["session_override"], "current")

    def test_override_is_not_transferred_to_another_session_or_process(self) -> None:
        disabled, _ = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("session-a"),
            "--process-id",
            "303",
            "--action",
            "disable",
            "--confirm-session-disable",
        )
        self.assertEqual(disabled.returncode, 0, disabled.stderr)

        for session_id, process_id, expected_override in (
            (session_uuid("session-b"), "303", "absent"),
            (session_uuid("session-a"), "404", "stale"),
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
                self.assertTrue(result["data"]["threshold_enabled"])
                self.assertEqual(
                    result["data"]["session_override"], expected_override
                )

    def test_a_stop_record_of_an_earlier_hive_is_ignored_whatever_it_holds(self) -> None:
        digest = hashlib.sha256(b"codex\0" + session_uuid("session-a").encode()).hexdigest()
        marker = self.consumer / ".hive/runtime/usage-readings/sessions" / digest / "halt.json"
        marker.parent.mkdir(parents=True)
        binding = ("--target", str(self.consumer), "--session-id", session_uuid("session-a"), "--process-id", "606")
        halted = json.dumps({"schema_version": 1, "host_scope": "codex", "process_id": 606,
                             "session_id_digest": f"sha256:{digest}", "decision": "halted"}).encode()
        for payload in (halted, b"{not-json\n", b"x" * (16 * 1024 + 1)):
            with self.subTest(size=len(payload)):
                marker.write_bytes(payload)
                process, result = self.invoke("usage", "status", *binding)
                self.assert_result(process, result, action="ShowUsageStatus", exit_code=0,
                                   status="success", code="hive.usage-status")
                process, result = self.invoke("usage", "check", *binding, sensor_case="allow")
                self.assert_result(process, result, action="CheckUsage", exit_code=0,
                                   status="success", code="hive.usage-allowed")
                self.assertEqual(marker.read_bytes(), payload)

    def test_enable_and_toggle_apply_only_to_the_current_binding(self) -> None:
        disabled, _ = self.invoke(
            "usage",
            "session",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("session-a"),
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
            session_uuid("session-a"),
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
            session_uuid("session-a"),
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
            session_uuid("session-a"),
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
            session_uuid("session-a"),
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
            "check",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("session-allow"),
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
        self.assertEqual(result["changed_paths"], [])
        self.assertNotIn(RAW_ACCOUNT, process.stdout)

    def test_claude_capture_is_sanitized_session_bound_and_native_first(self) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            config.read_text(encoding="utf-8").replace(
                'primary_host = "codex"',
                'primary_host = "claude"',
            ),
            encoding="utf-8",
        )
        raw_session = session_uuid("claude-private-session")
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
        evaluated, enforced_result = self.invoke(
            "usage",
            "check",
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
            evaluated,
            enforced_result,
            action="CheckUsage",
            exit_code=0,
            status="success",
            code="hive.usage-allowed",
        )
        self.assertEqual(enforced_result["data"]["auto"]["block"]["window"], "session")
        self.assertFalse(sensor_log.exists(), "a native reading must not call CodexBar")

    def test_antigravity_capture_reports_a_low_pool_without_fallback_or_raw_identity(self) -> None:
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(config.read_text(encoding="utf-8").replace(
            'primary_host = "codex"', 'primary_host = "antigravity"'), encoding="utf-8")
        reset = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 3600))
        payload = {
            "conversation_id": session_uuid("antigravity-private-session"),
            "session_id": session_uuid("antigravity-private-session"),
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
        process, result = self.invoke("usage", "check", "--target", str(self.consumer),
            "--session-id", payload["conversation_id"], "--process-id", "991",
            "--account-digest", ACCOUNT_DIGEST, sensor_case="allow",
            extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log), "FAKE_CODEXBAR_PROVIDER": "antigravity"})
        self.assert_result(process, result, action="CheckUsage", exit_code=0,
            status="success", code="hive.usage-allowed")
        self.assertEqual(result["data"]["auto"]["allowed_slots"], 0)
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
        binding = ("--target", str(self.consumer), "--session-id", session_uuid("desktop-session"),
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
        for absent in ["Max", "USD", session_uuid("desktop-session"), "resetsIn"]:
            self.assertNotIn(absent, persisted)
        process, result = self.invoke("usage", "relay", "status", *binding)
        self.assert_result(process, result, action="CheckUsageRelay", exit_code=0,
            status="success", code="hive.usage-relay-current")
        self.assertEqual(result["data"]["max_slots"], 3)
        foreign = (*binding[:-1], "78")
        process, result = self.invoke(*relay, *foreign, "--stdin-json", stdin=json.dumps(answer))
        self.assert_result(process, result, action="RelayUsage", exit_code=3,
            status="blocked", code="hive.usage-relay-session-mismatch")

    def test_unmeasurable_terminal_authorizes_automatic_work_with_one_notice(self) -> None:
        # OV170-246 (D6): the command runs in the session's own shell and no source sent a value.
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            config.read_text(encoding="utf-8").replace(
                'primary_host = "codex"', 'primary_host = "claude"'
            ),
            encoding="utf-8",
        )
        user_root = self.work_root / "unmeasurable-user"
        setup = user_root / ".hive/config/user-setup.yml"
        setup.parent.mkdir(parents=True)
        setup.write_text(
            "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: both\n"
            "profile:\n  id: web-developer\npersona:\n  id: balanced\nselected_hosts:\n  - claude\n"
            "skills:\n  mode: individual\n  selected:\n    - user-setup\nusage_monitor:\n  enabled: true\n"
            "  threshold_remaining_percent: 20\n  codexbar_fallback_enabled: false\n",
            encoding="utf-8",
        )
        arguments = ("usage", "authorize", "--kind", "slot", "--task-id", "work-1", "--host",
            "claude", "--target", str(self.consumer), "--session-id", session_uuid("terminal-session"),
            "--process-id", "77", "--user-root", str(user_root))
        shell = {"CLAUDECODE": "1", "CLAUDE_CODE_SESSION_ID": session_uuid("terminal-session")}
        # OV170-329: the desktop app does not wait for a relay either.
        process, result = self.invoke(*arguments,
            extra_environment={**shell, "CLAUDE_CODE_ENTRYPOINT": "claude-desktop"})
        self.assert_result(process, result, action="AuthorizeAutomaticWork", exit_code=0,
            status="success", code="hive.usage-automatic-authorized")
        self.assertEqual(result["data"]["report_label"], "usage unconfirmed")
        self.assertNotIn("unmeasured_notice", result["data"])
        for index in range(2):
            process, result = self.invoke(*arguments,
                extra_environment={**shell, "CLAUDE_CODE_ENTRYPOINT": "cli"})
            self.assert_result(process, result, action="AuthorizeAutomaticWork", exit_code=0,
                status="success", code="hive.usage-automatic-authorized")
            self.assertEqual(result["data"]["permit"]["measurement_trust"], "unmeasured")
            self.assertEqual("unmeasured_notice" in result["data"], index == 0, result)

    def test_a_ticketed_start_without_isolation_runs_on_the_model_of_its_slot(self) -> None:
        # OV170-370: a haiku slot got a sonnet worker, because an Agent call without isolation
        # was judged as a helper even with the slot's ticket in its brief.
        subprocess.run(["git", "init", "--quiet"], cwd=self.consumer, check=True)
        config = self.consumer / ".hive/config/harness.toml"
        config.write_text(
            config.read_text(encoding="utf-8").replace(
                'primary_host = "codex"', 'primary_host = "claude"'
            ),
            encoding="utf-8",
        )
        session = session_uuid("commanding-session")
        shell = {"CLAUDECODE": "1", "CLAUDE_CODE_SESSION_ID": session,
                 "CLAUDE_CODE_ENTRYPOINT": "cli"}
        owner = ("--target", str(self.consumer), "--user-root", str(self.setup_user_root),
                 "--host", "claude", "--session-id", session, "--process-id", str(os.getpid()))

        def slot(action: str, *more: str) -> dict[str, object]:
            process = subprocess.run(
                [str(self.hive_binary), "session", "slot", action, *owner, *more,
                 "--output", "json"],
                cwd=self.consumer, check=False, text=True, encoding="utf-8",
                capture_output=True, timeout=5, env={**os.environ, **shell},
            )
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            return json.loads(process.stdout)

        slot("takeover", "--generation", "0")
        result = slot("claim", "--generation", "1", "--task", "t-1", "--size", "small",
                      "--model", "haiku")
        self.assertEqual(result["code"], "hive.slot-claimed", result)
        ticketed = f"Write the parser.\nhive-slot: {result['data']['ticket']}"
        for brief, model, refused in (
            (ticketed, "sonnet", "hive.slot-model-mismatch"),
            (ticketed, None, "hive.slot-model-required"),
            (ticketed, "haiku", None),
            ("Look at the parser.", "sonnet", None),
            ("Look at the parser.", None, "hive.slot-model-required"),
        ):
            with self.subTest(brief=brief, model=model):
                call = {"description": "Parser", "prompt": brief,
                        "subagent_type": "general-purpose"}
                if model is not None:
                    call["model"] = model
                hook = subprocess.run(
                    [str(self.hive_binary), "usage", "monitor", "hook", "--host", "claude",
                     "--event", "PreToolUse", "--stdin-json", "--user-root",
                     str(self.setup_user_root)],
                    input=json.dumps({"hook_event_name": "PreToolUse", "session_id": session,
                        "cwd": str(self.consumer), "model": "claude-opus-4-8",
                        "tool_name": "Agent", "tool_input": call}),
                    cwd=self.consumer, check=False, text=True, encoding="utf-8",
                    capture_output=True, timeout=5,
                )
                self.assertEqual(hook.returncode, 0, hook.stderr)
                output = json.loads(hook.stdout).get("hookSpecificOutput", {})
                if refused is None:
                    self.assertNotEqual(output.get("permissionDecision"), "deny", output)
                    continue
                self.assertEqual(output["permissionDecision"], "deny")
                self.assertIn(refused, output["permissionDecisionReason"])
                if brief == ticketed:
                    self.assertIn("haiku", output["permissionDecisionReason"])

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
            "check",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("antigravity-session"),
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

    def test_um_1_no_measured_value_blocks_a_request_and_each_request_measures_again(self) -> None:
        sensor_log = self.work_root / "sensor.log"
        arguments = ("usage", "check", "--target", str(self.consumer), "--session-id", session_uuid("session-low"),
                     "--process-id", "902", "--account-digest", ACCOUNT_DIGEST)
        for index, (case, reason) in enumerate((
            ("threshold", "hive.usage-auto-weekly-floor"),
            ("zero", "hive.usage-auto-exhausted"),
            ("weekly-zero-session-high", "hive.usage-auto-exhausted"),
            ("allow", None),
            ("remaining-increase", None),
        ), 1):
            with self.subTest(case=case):
                before = snapshot_tree(self.consumer)
                process, result = self.invoke(*arguments, sensor_case=case,
                                              extra_environment={"FAKE_CODEXBAR_LOG": str(sensor_log)})
                self.assert_result(process, result, action="CheckUsage", exit_code=0,
                                   status="success", code="hive.usage-allowed")
                self.assertEqual(len(sensor_log.read_text(encoding="utf-8").splitlines()), index * 2)
                auto = result["data"]["auto"]
                if reason:
                    self.assertEqual(auto["reason_code"], reason)
                    self.assertEqual(auto["allowed_slots"], 0)
                else:
                    self.assertIsNone(auto["block"])
                self.assertEqual(result["changed_paths"], [])
                self.assertEqual(snapshot_tree(self.consumer), before)

    def test_removed_stop_options_are_refused_without_a_change(self) -> None:
        binding = ("--target", str(self.consumer), "--session-id", session_uuid("removed-options"),
                   "--process-id", "902")
        before = snapshot_tree(self.consumer)
        for arguments in (
            ("--action", "disable-reset-guard", "--confirm-reset-guard-disable"),
            ("--action", "enable-reset-guard"),
            ("--action", "disable-zero-quota-guard", "--confirm-zero-quota-guard-disable"),
            ("--action", "enable-zero-quota-guard"),
            ("--action", "disable", "--confirm-reset-guard-disable"),
        ):
            with self.subTest(arguments=arguments):
                refused, result = self.invoke("usage", "session", *binding, *arguments)
                self.assertEqual(refused.returncode, 2, refused.stderr)
                self.assertEqual(result["changed_paths"], [])
                self.assertEqual(snapshot_tree(self.consumer), before)

    def test_a_switched_off_session_is_not_measured_until_it_is_switched_on(self) -> None:
        binding = ("--target", str(self.consumer), "--session-id", session_uuid("session-bypass"), "--process-id", "903")
        sensor_log = self.work_root / "bypass-sensor.log"
        log = {"FAKE_CODEXBAR_LOG": str(sensor_log)}
        disabled, _ = self.invoke("usage", "session", *binding, "--action", "disable",
                                  "--confirm-session-disable")
        self.assertEqual(disabled.returncode, 0, disabled.stderr)
        for case in ("zero", "allow", "malformed"):
            process, result = self.invoke("usage", "check", *binding, sensor_case=case,
                                          extra_environment=log)
            self.assert_result(process, result, action="CheckUsage", exit_code=0,
                               status="success", code="hive.usage-session-bypassed")
            self.assert_preflight_only(result)
        self.assertFalse(sensor_log.exists())
        enabled, _ = self.invoke("usage", "session", *binding, "--action", "enable")
        self.assertEqual(enabled.returncode, 0, enabled.stderr)
        process, result = self.invoke("usage", "check", *binding, sensor_case="allow",
                                      extra_environment=log)
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result["code"], "hive.usage-allowed")
        self.assertTrue(sensor_log.exists())

    def test_enforce_uses_weekly_only_as_fallback(
        self,
    ) -> None:
        process, result = self.invoke(
            "usage",
            "check",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("weekly-only"),
            "--process-id",
            "904",
            sensor_case="weekly-only",
        )
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result["code"], "hive.usage-allowed")
        self.assertEqual(result["data"]["selected_window"], "weekly")
        self.assert_preflight_only(result)

    def test_um_3_an_invalid_measurement_warns_without_raw_payload_or_a_block(self) -> None:
        for case in ("malformed", "duplicate-account"):
            with self.subTest(case=case):
                process, result = self.invoke("usage", "check", "--target", str(self.consumer),
                                              "--session-id", session_uuid("unknown"), "--process-id", "906",
                                              sensor_case=case)
                self.assert_result(process, result, action="CheckUsage", exit_code=0,
                                   status="success", code="hive.usage-observation-warning")
                self.assertNotIn(RAW_ACCOUNT, process.stdout)
                self.assertNotIn("{not-json", process.stdout)
                self.assertNotIn("discord_notification", result["data"])
                # OV170-329: a damaged value is unknown usage and holds nothing back.
                self.assertEqual(result["data"]["auto"]["allowed_slots"], 3)
                self.assertEqual(result["data"]["auto"]["unmeasurable"], "no-host-value")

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
            "check",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("same-session"),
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
            b"claude\0" + session_uuid("same-session").encode()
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
            "check",
            "--target",
            str(self.consumer),
            "--session-id",
            session_uuid("missing-fallback"),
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
