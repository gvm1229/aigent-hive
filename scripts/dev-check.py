#!/usr/bin/env python3
"""Run local Hive verification without changing the caller's environment."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import Callable, Sequence


ROOT = Path(__file__).resolve().parents[1]
REQUIREMENTS = ROOT / "requirements-conformance.txt"
TEST_LANES = ROOT / "scripts" / "test-lanes.py"
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from scripts.source_section import PIN as FACT_SOURCE, SectionError, pin_digest
from scripts.test_artifacts import ArtifactError, Run

QUICK_BASE = "origin/develop"
QUICK_OUTPUT_LINES = 60
SKILL_LEDGER = "harness/template/.hive/config/active-skills.yml.jinja"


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


def head_blobs(paths: Sequence[str], *, root: Path = ROOT) -> dict[str, bytes | None]:
    """Read committed HEAD bytes; a path missing from HEAD maps to None."""
    request = "".join(f"HEAD:{path}\n" for path in paths).encode("utf-8")
    completed = subprocess.run(
        ["git", "cat-file", "--batch"], cwd=root, input=request, capture_output=True, check=False
    )
    if completed.returncode:
        raise DevCheckError("cannot read HEAD blobs: " + completed.stderr.decode("utf-8", "replace").strip())
    output, offset, result = completed.stdout, 0, {}
    for path in paths:
        end = output.index(b"\n", offset)
        header = output[offset:end].split()
        offset = end + 1
        if header[-1] == b"missing" or len(header) != 3:
            result[path] = None
            continue
        size = int(header[2])
        result[path] = output[offset:offset + size] if header[1] == b"blob" else None
        offset += size + 1
    return result


def head_listing(prefix: str, *, root: Path = ROOT) -> list[str]:
    completed = subprocess.run(
        ["git", "ls-tree", "-r", "--name-only", "-z", "HEAD", "--", prefix],
        cwd=root, capture_output=True, check=False,
    )
    if completed.returncode:
        raise DevCheckError("cannot list HEAD tree: " + completed.stderr.decode("utf-8", "replace").strip())
    return sorted(value.decode("utf-8") for value in completed.stdout.split(b"\0") if value)


def skill_ledger_entries(text: str) -> list[tuple[str, str]]:
    """Return (name, sha256 hex) for each `- name:` entry and its `content_digest:` line."""
    entries: list[tuple[str, str]] = []
    name = None
    for line in text.splitlines():
        named = re.fullmatch(r"- name: (\S+)", line.strip())
        if named:
            name = named[1]
            continue
        digest = re.fullmatch(r"content_digest: sha256:([0-9a-f]{64})", line.strip())
        if digest and name:
            entries.append((name, digest[1]))
            name = None
    return entries


def check_skill_digests(*, root: Path = ROOT) -> list[str]:
    """Compare built-in Skill ledger digests with committed SKILL.md bytes.

    Same rule as tests/validate_scaffold.py: sha256 of harness/skills/<name>/SKILL.md.
    """
    ledger = head_blobs([SKILL_LEDGER], root=root)[SKILL_LEDGER]
    if ledger is None:
        return [f"{SKILL_LEDGER}: missing from HEAD"]
    entries = skill_ledger_entries(ledger.decode("utf-8"))
    if not entries:
        return [f"{SKILL_LEDGER}: no built-in Skill digests found"]
    sources = head_blobs([f"harness/skills/{name}/SKILL.md" for name, _ in entries], root=root)
    failures = []
    for name, expected in entries:
        payload = sources[f"harness/skills/{name}/SKILL.md"]
        if payload is None:
            failures.append(f"harness/skills/{name}/SKILL.md: missing from HEAD")
        elif hashlib.sha256(payload).hexdigest() != expected:
            failures.append(
                f"{name}: ledger sha256:{expected} != SKILL.md sha256:{hashlib.sha256(payload).hexdigest()}"
            )
    return failures


def check_fact_pins(*, root: Path = ROOT) -> list[str]:
    """Compare docs/facts `repo:<path>[#<section>]#sha256:` source pins with committed HEAD blobs."""
    pages = [path for path in head_listing("docs/facts", root=root)
             if re.fullmatch(r"docs/facts/(?:en|ko)/[^/]+\.md", path)]
    texts = head_blobs(pages, root=root)
    pins: list[tuple[str, str, str | None, str]] = []
    for page in pages:
        text = (texts[page] or b"").decode("utf-8")
        if text.startswith("---\n") and "\n---\n" in text[4:]:
            frontmatter = text[4:].split("\n---\n", 1)[0]
            pins.extend((page, match[1], match[2], match[3]) for match in FACT_SOURCE.finditer(frontmatter))
    sources = head_blobs(sorted({path for _, path, _, _ in pins}), root=root)
    failures = []
    for page, path, selector, expected in pins:
        payload = sources[path]
        cited = f"{path}#{selector}" if selector else path
        if payload is None:
            failures.append(f"{page}: pinned source {path} is missing from HEAD")
            continue
        try:
            actual = pin_digest(payload, path, selector)
        except SectionError as error:
            failures.append(f"{page}: {cited}: {error}")
            continue
        if actual != expected:
            failures.append(f"{page}: stale pin for {cited} (pinned {expected[:12]}, HEAD {actual[:12]})")
    return failures


def check_commit_hooks(*, root: Path = ROOT) -> list[str]:
    """Report when the commit policy hooks are missing or stale, so a wrong author is not caught.

    CI clones have no hooks; CI checks every commit itself, so the step is skipped when CI is set.
    """
    if os.environ.get("CI"):
        print("  skipped: CI is set (CI clones have no hooks)", flush=True)
        return []
    completed = subprocess.run(
        [sys.executable, str(ROOT / "scripts/branch-policy.py"), "--repo", str(root), "hooks-status"],
        cwd=root, capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
    )
    if completed.returncode == 0:
        return []
    return [line.removeprefix("branch-policy: ") for line in completed.stderr.strip().splitlines()
            if line.strip()] or [f"hooks-status exit code {completed.returncode}"]


def quick_steps(base: str) -> list[tuple[str, Callable[[], None]]]:
    def command(*arguments: str, tool: Path | None = None) -> Callable[[], None]:
        def step() -> None:
            executable = [str(tool)] if tool else [sys.executable]
            completed = subprocess.run(
                [*executable, *arguments], cwd=ROOT, capture_output=True, text=True,
                encoding="utf-8", errors="replace", check=False,
            )
            if completed.returncode:
                # Output only on failure; a passing check stays one line.
                output = (completed.stdout + completed.stderr).rstrip().splitlines()
                for line in output[-QUICK_OUTPUT_LINES:]:
                    print("  " + line, flush=True)
                raise DevCheckError(f"exit code {completed.returncode}")
        return step

    def in_process(check: Callable[[], list[str]]) -> Callable[[], None]:
        def step() -> None:
            failures = check()
            for failure in failures:
                print("  " + failure, flush=True)
            if failures:
                raise DevCheckError(f"{len(failures)} mismatch(es)")
        return step

    def cargo_fmt() -> None:
        cargo = resolve_tool("cargo", rust_tool=True)
        command("fmt", "--all", "--check", tool=cargo)()

    def style() -> None:
        completed = subprocess.run(
            [sys.executable, str(ROOT / "scripts/check-human-documentation-style.py"),
             "--changed", "--base", base, "--output", "json"],
            cwd=ROOT, capture_output=True, text=True, encoding="utf-8", check=False,
        )
        try:
            report = json.loads(completed.stdout)
        except ValueError:
            report = {}
        for item in report.get("findings", []):
            print(f"  {item['path']}:{item['line']}: {item['reason']}", flush=True)
        for item in report.get("failures", []):
            print(f"  {item['path']}: {item['reason']}", flush=True)
        if report.get("status") == "invalid":
            print("  " + report.get("message", ""), flush=True)
        if completed.returncode:
            raise DevCheckError(f"exit code {completed.returncode}")
        print(f"  {report.get('reviewed_count', 0)} changed file(s) since {base}", flush=True)

    return [
        ("commit policy hooks", in_process(check_commit_hooks)),
        ("cargo fmt --all --check", cargo_fmt),
        ("plan state", command(str(ROOT / "scripts/check-plan-state.py"))),
        ("Agent directives", command(str(ROOT / "scripts/check-agent-directives.py"), "--output", "json")),
        ("Markdown links", command(str(ROOT / "scripts/check-markdown-links.py"), "--output", "json")),
        ("public stable documents", command(str(ROOT / "scripts/check-public-stable-docs.py"), "--output", "json")),
        ("release notes", command("-m", "unittest", "tests.conformance.release.test_release_notes")),
        ("state registry", command(str(ROOT / "scripts/check-state-registry.py"))),
        ("built-in Skill digests", in_process(check_skill_digests)),
        ("docs/facts source pins", in_process(check_fact_pins)),
        ("human documentation style (changed files)", style),
    ]


def run_quick(arguments: Sequence[str]) -> None:
    """Fast pre-push checks; stop at the first failure. Not run evidence and not a CI substitute."""
    base = QUICK_BASE
    if arguments:
        if len(arguments) != 2 or arguments[0] != "--base" or not arguments[1]:
            raise DevCheckError("quick accepts only '--base <git-ref>'")
        base = arguments[1]
    dirty = subprocess.run(
        ["git", "status", "--porcelain"], cwd=ROOT, capture_output=True, text=True, check=False
    ).stdout.strip()
    if dirty:
        print(
            "dev-check quick: uncommitted changes; Skill digests and docs/facts pins read HEAD, "
            "the other checks read the working tree",
            file=sys.stderr,
            flush=True,
        )
    started = time.monotonic()
    for name, step in quick_steps(base):
        step_started = time.monotonic()
        print(f"+ quick: {name}", flush=True)
        try:
            step()
        except DevCheckError as error:
            raise DevCheckError(f"quick check '{name}' failed: {error}") from error
        print(f"  ok ({time.monotonic() - step_started:.1f}s)", flush=True)
    print(f"dev-check quick: all checks passed in {time.monotonic() - started:.1f}s", flush=True)


def parser() -> argparse.ArgumentParser:
    command_parser = argparse.ArgumentParser(
        description="Run reproducible local verification."
    )
    command_parser.add_argument(
        "--keep-evidence",
        action="store_true",
        help="write run reports under tests/results/runs/ instead of tests/work/runs/",
    )
    command_parser.add_argument("mode", choices=("rust", "python", "pre-push", "quick"))
    command_parser.add_argument(
        "arguments",
        nargs=argparse.REMAINDER,
        help="targeted cargo or unittest arguments for rust/python mode; "
        "'--base <git-ref>' for quick mode (default: origin/develop)",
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
        elif parsed.mode == "quick":
            if parsed.keep_evidence:
                raise DevCheckError("quick does not record run evidence; drop --keep-evidence")
            run_quick(passthrough)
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
