#!/usr/bin/env python3
"""Run local Hive verification without changing the caller's environment."""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Sequence


ROOT = Path(__file__).resolve().parents[1]
REQUIREMENTS = ROOT / "requirements-conformance.txt"
TEST_LANES = ROOT / "scripts" / "test-lanes.py"
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from scripts.test_artifacts import ArtifactError, Run


class DevCheckError(RuntimeError):
    """An actionable local verification setup error."""


def executable_name(name: str) -> str:
    return f"{name}.exe" if os.name == "nt" else name


def resolve_tool(name: str, *, rust_tool: bool = False) -> Path:
    resolved = shutil.which(name)
    if resolved:
        return Path(resolved)

    if rust_tool:
        executable = executable_name(name)
        candidates = [Path.home() / ".cargo" / "bin" / executable]
        candidates.extend(
            sorted(
                (Path.home() / ".rustup" / "toolchains").glob(
                    f"stable-*/bin/{executable}"
                )
            )
        )
        for candidate in candidates:
            if candidate.is_file():
                return candidate

    hint = (
        "Install Rust with rustup or expose its stable toolchain on PATH."
        if rust_tool
        else f"Install {name} and add it to PATH."
    )
    raise DevCheckError(f"Required tool '{name}' was not found. {hint}")


def tool_environment(*tools: Path) -> dict[str, str]:
    environment = os.environ.copy()
    directories = list(
        dict.fromkeys(os.path.dirname(os.fspath(tool)) for tool in tools)
    )
    inherited_path = environment.get("PATH")
    if inherited_path:
        directories.append(inherited_path)
    environment["PATH"] = os.pathsep.join(directories)
    return environment


def run(command: Sequence[str], *, environment: dict[str, str], keep_evidence: bool = False) -> None:
    print("+", " ".join(command), flush=True)
    owned_paths = ("target/debug",) if Path(command[0]).name.startswith("cargo") else ()
    record = Run(
        "개발 검증: " + Path(command[0]).name,
        command,
        paths=owned_paths,
        keep_evidence=keep_evidence,
    )
    code = 1
    try:
        code = record.execute(command, env=environment)
    except (OSError, ArtifactError) as error:
        raise DevCheckError(f"cannot record verification result: {error}") from error
    finally:
        record.finish(code)
    if code:
        error = subprocess.CalledProcessError(code, command)
        raise DevCheckError(
            f"Verification command failed with exit code {error.returncode}: "
            f"{' '.join(command)}"
        ) from error


def run_rust(arguments: Sequence[str], *, keep_evidence: bool = False) -> None:
    cargo = resolve_tool("cargo", rust_tool=True)
    rustc = resolve_tool("rustc", rust_tool=True)
    environment = tool_environment(cargo, rustc)
    environment["RUSTC"] = str(rustc)

    if arguments:
        run([str(cargo), *arguments], environment=environment, keep_evidence=keep_evidence)
        return

    for command in (
        [str(cargo), "fmt", "--all", "--check"],
        [
            str(cargo),
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--locked",
            "--",
            "-D",
            "warnings",
        ],
        [
            str(cargo),
            "test",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--locked",
        ],
    ):
        run(command, environment=environment, keep_evidence=keep_evidence)


def run_python(arguments: Sequence[str], *, keep_evidence: bool = False) -> None:
    uv = resolve_tool("uv")
    cargo = resolve_tool("cargo", rust_tool=True)
    rustc = resolve_tool("rustc", rust_tool=True)
    environment = tool_environment(uv, cargo, rustc)
    environment["RUSTC"] = str(rustc)
    unittest_arguments = list(arguments)
    prefix = [
        str(uv),
        "run",
        "--python",
        "3.13",
        "--isolated",
        "--no-project",
        "--with-requirements",
        str(REQUIREMENTS),
        "python",
        "-m",
        "unittest",
    ]
    if unittest_arguments:
        run([*prefix, *unittest_arguments], environment=environment, keep_evidence=keep_evidence)
    else:
        lane_command = [*prefix[:-2], str(TEST_LANES), "--all"]
        if keep_evidence:
            lane_command.append("--keep-evidence")
        run(lane_command, environment=environment, keep_evidence=keep_evidence)


def parser() -> argparse.ArgumentParser:
    command_parser = argparse.ArgumentParser(
        description="Run reproducible local verification."
    )
    command_parser.add_argument(
        "--keep-evidence",
        action="store_true",
        help="write run reports under tests/results/runs/ instead of tests/work/runs/",
    )
    command_parser.add_argument("mode", choices=("rust", "python", "pre-push"))
    command_parser.add_argument(
        "arguments",
        nargs=argparse.REMAINDER,
        help="targeted cargo or unittest arguments for rust/python mode",
    )
    return command_parser


def main(arguments: Sequence[str] | None = None) -> int:
    parsed = parser().parse_args(arguments)
    passthrough = parsed.arguments
    if passthrough[:1] == ["--"]:
        passthrough = passthrough[1:]

    try:
        if parsed.mode == "rust":
            if parsed.keep_evidence:
                run_rust(passthrough, keep_evidence=True)
            else:
                run_rust(passthrough)
        elif parsed.mode == "python":
            if parsed.keep_evidence:
                run_python(passthrough, keep_evidence=True)
            else:
                run_python(passthrough)
        else:
            if passthrough:
                raise DevCheckError(
                    "pre-push does not accept targeted arguments; "
                    "use rust or python mode."
                )
            subprocess.run(
                [sys.executable, str(ROOT / "scripts/branch-policy.py"), "current"],
                cwd=ROOT, check=True,
            )
            if parsed.keep_evidence:
                run_rust((), keep_evidence=True)
                run_python((), keep_evidence=True)
            else:
                run_rust(())
                run_python(())
    except (DevCheckError, subprocess.CalledProcessError) as error:
        print(f"dev-check: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
