#!/usr/bin/env python3
"""Run the macOS checks, on the maintainer's own Mac or in the full run of GitHub CI.

GitHub is short of Apple silicon runners (maintainer, 2026-12-23), so the job `macos` of `ci.yml`
runs the steps `clippy`, `build-cli`, `contracts` and `unit-tests` on Intel runners (OV170-342).
Only this Mac proves Apple silicon.
A Claude session that the maintainer starts on the Mac runs this script once on the latest
`develop`; one passing run covers every change merged up to that commit. With
`--candidate-run <id>` it instead downloads the Apple silicon package of that `Release candidate`
run, which GitHub built on an Intel Mac and could not run, and checks it here. Nothing starts it
automatically. It writes only under `target/` and `tests/`, publishes nothing and signs in nowhere.

Nine install, update and removal checks refuse any computer but a disposable GitHub one, so a
real installation is never at risk. `.github/workflows/macos-hosted-checks.yml` keeps those.

Every step prints PASS, FAIL or NOT RUN; the script exits 0 only when every step passed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import site
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PY = sys.executable
HIVE = "target/debug/hive"
CRATES = ("-p", "hive-core", "-p", "hive-wiki", "-p", "hive-render", "-p", "hive-update",
          "-p", "hive-cli")
TRANSFER_INPUT = "tests/work/transfer-input"


def steps() -> list[tuple[str, list[str]]]:
    """Name and command of each check, in the order the former CI jobs ran them."""
    transfer = "scripts/qualify-knowledge-transfer.py"
    return [
        ("update-bridge", ["cargo", "test", "-p", "hive-cli", "update_bridge", "--locked"]),
        ("clippy", ["cargo", "clippy", "--workspace", "--all-targets", "--all-features",
                    "--locked", "--", "-D", "warnings"]),
        ("workspace-folders", ["cargo", "test", *CRATES, "--locked", "workspace"]),
        ("build-cli", ["cargo", "build", "-p", "hive-cli", "--locked"]),
        ("contracts", [PY, "scripts/test-lanes.py", "--jobs", "4", "--modules",
                       "tests.conformance.contracts.test_upgrade_contract",
                       "tests.conformance.contracts.test_static_contracts",
                       "tests.conformance.release.test_skill_delivery_acceptance",
                       # The shell installer differs on macOS (OV170-362).
                       "tests.conformance.release.test_update_migration"]),
        # Without --no-fail-fast, the first failing test program hides the ones after it.
        ("unit-tests", ["cargo", "test", *CRATES, "--locked", "--no-fail-fast"]),
        ("transfer-produce", [PY, transfer, "produce", "--multi", "--hive", HIVE,
                              "--work", "tests/work/transfer-producer"]),
        ("transfer-from-windows", [PY, transfer, "consume", "--multi", "--hive", HIVE, "--work",
                                   "tests/work/transfer-consumer", "--input", TRANSFER_INPUT,
                                   "--require-cross-os"]),
    ]


CANDIDATE = "candidate/hive"


def candidate_steps(work: Path, product: str, package: str) -> list[tuple[str, list[str]]]:
    """The release checks an Intel runner cannot run on the arm64 binary."""
    hive = str(work / CANDIDATE)
    return [
        ("candidate-signature", ["codesign", "--verify", "--strict", "--verbose=2", hive]),
        ("candidate-version", [PY, "-c", VERSION_CHECK, hive, product, package]),
        ("candidate-source-graph", [PY, "scripts/qualify-source-graph.py", "--hive", hive,
                                    "--target", ".", "--output", str(work / "source-graph.json"),
                                    "--require-graphify-preview"]),
        ("candidate-predecessors", [PY, "scripts/qualify-project-predecessors.py", "--hive", hive,
                                    "--target-version", product, "--work", str(work / "projects"),
                                    "--receipt", str(work / "predecessors.json")]),
    ]


VERSION_CHECK = """
import subprocess, sys
hive, product, package = sys.argv[1:]
shown = subprocess.run([hive, "--version"], capture_output=True, text=True, check=True).stdout
doctor = subprocess.run([hive, "doctor"], capture_output=True, text=True, check=True).stdout
print(shown.strip())
test = package.partition("-test.")[2]
wanted = f"v{product}-test #{test} " if test else f"v{product} "
sys.exit(0 if wanted in shown and f"aigent-hive {product}" in doctor else 1)
"""


def fetch_candidate(run: str, commit: str, work: Path) -> tuple[str, str]:
    """Download, authenticate and unpack the arm64 package. Return product and package version."""
    source = output("gh", "run", "view", run, "--json", "headSha", "--jq", ".headSha")
    if source != commit:
        raise ValueError(f"run {run} was built from {source[:9] or 'an unknown commit'}, "
                         f"but this worktree is at {commit[:9]}")
    subprocess.run(["gh", "run", "download", run, "--name", "release-aarch64-apple-darwin",
                    "--dir", str(work)], cwd=ROOT, check=True)
    archive = next(work.glob("aigent-hive-*-aarch64-apple-darwin.tar.gz"))
    npm = next(work.glob("aigent-hive-darwin-arm64-*.tgz"))
    recorded = Path(f"{archive}.sha256").read_text(encoding="utf-8").split()[0]
    if hashlib.sha256(archive.read_bytes()).hexdigest() != recorded:
        raise ValueError("the downloaded archive does not match its SHA-256")
    for package in (archive, npm):
        subprocess.run(["gh", "attestation", "verify", str(package), "--repo",
                        "gvm1229/aigent-hive"], cwd=ROOT, check=True)
    binary = work / CANDIDATE
    binary.parent.mkdir()
    with tarfile.open(archive) as opened:
        member = next(item for item in opened if item.name.endswith("/hive") and item.isfile())
        with opened.extractfile(member) as stream, binary.open("wb") as target:
            shutil.copyfileobj(stream, target)
    binary.chmod(0o755)
    product = archive.name.removeprefix("aigent-hive-").removesuffix("-aarch64-apple-darwin.tar.gz")
    return product, npm.name.removeprefix("aigent-hive-darwin-arm64-").removesuffix(".tgz")


def isolated_home(work: Path) -> dict[str, str]:
    """A release build may refresh the Hive installed in HOME, so give it an empty one."""
    home = work / "home"
    home.mkdir()
    names = ("HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR", "GEMINI_CLI_HOME", "XDG_CONFIG_HOME",
             "XDG_CACHE_HOME", "XDG_DATA_HOME")
    isolated = {name: str(home / name.lower()) for name in names}
    # Python packages installed for this user stay importable.
    return {**isolated, "HOME": str(home), "PYTHONUSERBASE": site.getuserbase()}


def output(*command: str) -> str:
    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, encoding="utf-8",
                            errors="replace")
    return result.stdout.strip() if result.returncode == 0 else ""


def fetch_windows_transfer(commit: str) -> str | None:
    """Download the archive that this commit's Windows CI job made. Return a reason on failure."""
    if (ROOT / TRANSFER_INPUT / "receipt.json").is_file():
        return None
    listed = output("gh", "run", "list", "--workflow", "CI", "--commit", commit, "--limit", "10",
                    "--json", "databaseId")
    for run in json.loads(listed or "[]"):
        done = subprocess.run(["gh", "run", "download", str(run["databaseId"]), "--name",
                               "transfer-windows-latest", "--dir", TRANSFER_INPUT],
                              cwd=ROOT, capture_output=True, check=False)
        if done.returncode == 0:
            return None
    return f"no Windows transfer archive in GitHub CI for {commit[:9]}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--list", action="store_true", help="print the steps and exit")
    parser.add_argument("--only", nargs="+", metavar="STEP", help="run only these steps")
    parser.add_argument("--candidate-run", metavar="ID",
                        help="check the Apple silicon package of this Release candidate run")
    args = parser.parse_args(argv)
    if args.candidate_run and args.only:
        print("mac-local-checks: FAIL --candidate-run always runs every candidate check")
        return 2
    chosen = steps()
    names = [name for name, _ in chosen]
    if args.list:
        print("\n".join(names))
        return 0
    if args.only:
        unknown = sorted(set(args.only) - set(names))
        if unknown:
            print(f"mac-local-checks: FAIL unknown step: {', '.join(unknown)}")
            return 2
        chosen = [step for step in chosen if step[0] in args.only]
    if platform.system() != "Darwin":
        print(f"mac-local-checks: FAIL this computer runs {platform.system()}, not macOS")
        return 2
    commit = output("git", "rev-parse", "HEAD")
    if output("git", "status", "--porcelain", "--untracked-files=no"):
        print("mac-local-checks: FAIL tracked files have changes; use a clean worktree")
        return 2
    environment = {**os.environ, "HIVE_BROWSER_DETECT": "off", "HIVE_BIN": str(ROOT / HIVE)}
    scope = "partial run, does not clear the Mac gate" if args.only else "full run"
    if args.candidate_run:
        if platform.machine() != "arm64":
            print("mac-local-checks: FAIL the candidate check needs an Apple silicon Mac")
            return 2
        work = Path(tempfile.mkdtemp(prefix="hive-candidate-")).resolve()
        try:
            product, package = fetch_candidate(args.candidate_run, commit, work)
        except (OSError, StopIteration, ValueError, subprocess.CalledProcessError) as error:
            print(f"mac-local-checks: FAIL cannot fetch the candidate: {error}")
            return 1
        environment.update(isolated_home(work))
        chosen = candidate_steps(work, product, package)
        scope = f"release candidate {package}, run {args.candidate_run}"
    results: list[tuple[str, str, str]] = []
    for name, command in chosen:
        reason = fetch_windows_transfer(commit) if name == "transfer-from-windows" else None
        if reason:
            results.append((name, "NOT RUN", reason))
        else:
            print(f"+ {name}: {' '.join(command)}", flush=True)
            began = time.monotonic()
            code = subprocess.run(command, cwd=ROOT, env=environment, check=False).returncode
            took = f"{time.monotonic() - began:.0f}s"
            results.append((name, "PASS", took) if code == 0
                           else (name, "FAIL", f"exit {code}, {took}"))
        print(f"{results[-1][1]} {name} ({results[-1][2]})", flush=True)
    if args.candidate_run:
        shutil.rmtree(work, ignore_errors=True)
    passed = all(result == "PASS" for _, result, _ in results)
    print("\nPaste this into the `local-mac` check issue:\n")
    print(f"**{'PASS' if passed else 'FAIL'}** `{commit}` ({scope}), "
          f"macOS {platform.mac_ver()[0]} {platform.machine()}\n")
    print("| Step | Result | Detail |\n| --- | --- | --- |")
    for row in results:
        print("| " + " | ".join(row) + " |")
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
