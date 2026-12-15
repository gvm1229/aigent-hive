from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts/dev-check.py"
SPEC = importlib.util.spec_from_file_location("dev_check", SCRIPT)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MODULE
SPEC.loader.exec_module(MODULE)


class DevCheckTest(unittest.TestCase):
    def test_conformance_requirements_keep_exact_pins(self) -> None:
        self.assertEqual(
            (ROOT / "requirements-conformance.txt")
            .read_text(encoding="utf-8")
            .splitlines(),
            [
                "copier==9.17.0",
                "jsonschema[format]==4.25.1",
                "Pillow==12.3.0",
                "PyYAML==6.0.2",
            ],
        )

    def test_ci_install_steps_consume_the_shared_requirements(self) -> None:
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(
            encoding="utf-8"
        )
        self.assertEqual(
            workflow.count("-r requirements-conformance.txt"),
            5,
        )
        for pin in (
            "copier==9.17.0",
            "jsonschema[format]==4.25.1",
            "Pillow==12.3.0",
            "PyYAML==6.0.2",
        ):
            self.assertNotIn(pin, workflow)

    def test_rust_tools_fall_back_to_stable_rustup_toolchain(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            toolchain = home / ".rustup/toolchains/stable-test/bin"
            toolchain.mkdir(parents=True)
            cargo = toolchain / MODULE.executable_name("cargo")
            rustc = toolchain / MODULE.executable_name("rustc")
            cargo.touch()
            rustc.touch()
            with (
                mock.patch.object(MODULE.shutil, "which", return_value=None),
                mock.patch.object(MODULE.Path, "home", return_value=home),
            ):
                self.assertEqual(
                    MODULE.resolve_tool("cargo", rust_tool=True), cargo
                )
                self.assertEqual(
                    MODULE.resolve_tool("rustc", rust_tool=True), rustc
                )

    def test_tool_environment_does_not_mutate_caller_environment(self) -> None:
        original = os.environ.get("PATH")
        tool = Path("/tools/cargo")
        environment = MODULE.tool_environment(tool)
        self.assertEqual(os.environ.get("PATH"), original)
        self.assertEqual(
            environment["PATH"].split(os.pathsep)[0],
            str(tool.parent),
        )

    def test_python_mode_uses_uv_ephemeral_requirements_and_passthrough(self) -> None:
        commands: list[list[str]] = []
        environments: list[dict[str, str]] = []
        uv = Path("/tools/uv")
        with (
            mock.patch.object(
                MODULE, "resolve_tool", return_value=uv
            ),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **options: (
                    commands.append(list(command)),
                    environments.append(dict(options["environment"])),
                ),
            ),
        ):
            MODULE.run_python(["tests.conformance.documentation.test_dev_check", "-v"])

        self.assertEqual(commands[0][0:7], [
            str(uv),
            "run",
            "--python",
            "3.13",
            "--isolated",
            "--no-project",
            "--with-requirements",
        ])
        self.assertEqual(
            commands[0][7:],
            [
                str(ROOT / "requirements-conformance.txt"),
                "python",
                "-m",
                "unittest",
                "tests.conformance.documentation.test_dev_check",
                "-v",
            ],
        )
        self.assertNotIn(
            "HIVE_WINDOWS_SOURCE_USAGE_GUARD_SUBSET",
            environments[0],
        )

    def test_windows_default_python_mode_uses_complete_named_inventory(self) -> None:
        commands: list[list[str]] = []
        environments: list[dict[str, str]] = []
        with (
            mock.patch.object(MODULE.os, "name", "nt"),
            mock.patch.object(
                MODULE, "resolve_tool", return_value=Path("/tools/uv")
            ),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **options: (
                    commands.append(list(command)),
                    environments.append(dict(options["environment"])),
                ),
            ),
        ):
            MODULE.run_python(())

        self.assertEqual(len(commands), 1)
        self.assertNotIn(
            "HIVE_WINDOWS_SOURCE_USAGE_GUARD_SUBSET",
            environments[0],
        )
        self.assertEqual(
            commands[0][7:],
            [
                str(ROOT / "requirements-conformance.txt"),
                "python",
                str(ROOT / "scripts" / "test-lanes.py"),
                "--all",
            ],
        )

    def test_default_python_mode_uses_the_complete_named_lane_inventory(self) -> None:
        commands: list[list[str]] = []
        with (
            mock.patch.object(MODULE.os, "name", "posix"),
            mock.patch.object(MODULE, "resolve_tool", return_value=Path("/tools/uv")),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **_options: commands.append(list(command)),
            ),
        ):
            MODULE.run_python(())

        self.assertEqual(len(commands), 1)
        self.assertEqual(
            commands[0][7:],
            [
                str(ROOT / "requirements-conformance.txt"),
                "python",
                str(ROOT / "scripts" / "test-lanes.py"),
                "--all",
            ],
        )

    def test_main_supports_targeted_rust_and_pre_push_modes(self) -> None:
        with (
            mock.patch.object(MODULE, "run_rust") as run_rust,
            mock.patch.object(MODULE, "run_python") as run_python,
            mock.patch.object(MODULE.subprocess, "run") as branch_check,
        ):
            self.assertEqual(
                MODULE.main(["rust", "--", "test", "-p", "hive-core"]),
                0,
            )
            run_rust.assert_called_once_with(["test", "-p", "hive-core"])
            run_python.assert_not_called()

            run_rust.reset_mock()
            self.assertEqual(MODULE.main(["pre-push"]), 0)
            self.assertIn("branch-policy.py", branch_check.call_args.args[0][1])
            self.assertEqual(branch_check.call_args.args[0][-1], "current")
            run_rust.assert_called_once_with(())
            run_python.assert_called_once_with(())

    def test_pre_push_rejects_branch_before_expensive_checks(self) -> None:
        with (
            mock.patch.object(MODULE.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "branch-policy")),
            mock.patch.object(MODULE, "run_rust") as rust,
            mock.patch.object(MODULE, "run_python") as python,
        ):
            self.assertEqual(MODULE.main(["pre-push"]), 2)
            rust.assert_not_called()
            python.assert_not_called()

    def test_missing_tool_error_is_actionable(self) -> None:
        with (
            mock.patch.object(MODULE.shutil, "which", return_value=None),
            mock.patch.object(
                MODULE.Path, "home", return_value=Path("/missing-home")
            ),
        ):
            with self.assertRaisesRegex(
                MODULE.DevCheckError,
                r"Required tool 'uv' was not found.*Install uv.*PATH",
            ):
                MODULE.resolve_tool("uv")

    def test_run_records_the_command_result(self) -> None:
        record = mock.Mock()
        record.execute.return_value = 0
        with mock.patch.object(MODULE, "Run", return_value=record) as run:
            MODULE.run(["cargo", "--version"], environment={})
        self.assertEqual(run.call_args.kwargs["paths"], ("target/debug",))
        self.assertFalse(run.call_args.kwargs["keep_evidence"])
        record.finish.assert_called_once_with(0)

    def test_keep_evidence_flag_forwards_to_run_and_test_lanes(self) -> None:
        record = mock.Mock()
        record.execute.return_value = 0
        with mock.patch.object(MODULE, "Run", return_value=record) as run:
            MODULE.run(["cargo", "--version"], environment={}, keep_evidence=True)
        self.assertTrue(run.call_args.kwargs["keep_evidence"])

        commands: list[list[str]] = []
        keep_flags: list[bool] = []
        with (
            mock.patch.object(MODULE, "resolve_tool", return_value=Path("/tools/uv")),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **options: (
                    commands.append(list(command)),
                    keep_flags.append(bool(options.get("keep_evidence"))),
                ),
            ),
        ):
            MODULE.run_python((), keep_evidence=True)
        self.assertEqual(commands[0][-2:], ["--all", "--keep-evidence"])
        self.assertEqual(keep_flags, [True])


if __name__ == "__main__":
    unittest.main()
