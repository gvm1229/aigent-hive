#!/usr/bin/env python3
"""Check a Hive candidate against the real host CLIs on this computer (OV170-068).

Every Hive write happens in a new throwaway user root. Host CLIs run with HOME/USERPROFILE
and CODEX_HOME pointed at that root, so the real user installation is never changed. The
script never signs in, reads no credential file and calls no model provider.

Modes:
- CI: `--work <dir>` only. Prints a JSON report; exits 1 only when Hive itself fails.
- Release receipt: add `--receipt <file>`, `--package-version`, `--previous-hive`,
  `--previous-package` or `--previous-from-npm`, and the Claude session confirmation.
  The `Release candidate` workflow runs this on a Windows runner for every numbered test and
  binds the receipt to its run with `--candidate-run-id` and `--bind-artifact`; a real-PC
  receipt committed at `docs/releases/local-client/<package-version>.json` is the older path.
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import os
import platform
import re
import runpy
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import isolated_home

ROOT = Path(__file__).resolve().parents[1]
HOSTS = ("claude", "codex", "antigravity")
EXECUTABLES = {"claude": "claude", "codex": "codex", "antigravity": "agy"}
HIVE_TIMEOUT = 300
HOST_TIMEOUT = 60
REASON_LIMIT = 240
CLAUDE_SESSION_STEPS = """\
Claude session check (one new session, done by a person or an agent):
  1. Open a new terminal and start a new Claude Code session on the installation under test.
  2. Type /skills and confirm the aigent-hive Skills are listed.
  3. Type /hooks and confirm the aigent-hive hooks are listed.
  4. Re-run this script with --claude-session pass --claude-session-note "<what you saw>",
     or --claude-session unverified --claude-session-note "<why it could not be checked>".
Do not sign in only for this check; if the session needs a login, record it as unverified."""


USER_FOLDER = re.compile(r"(?i)([a-z]:[\\/]+users|/home|/users)[\\/]+[^\\/\s\"'<>]+")


class Sanitizer:
    """Remove local paths and the user name from text that goes into a report."""

    def __init__(self, *paths: Path) -> None:
        home = isolated_home.account_home()
        spellings = {str(home), home.as_posix()}
        for path in paths:
            spellings.update({str(path), path.as_posix()})
        self.spellings = sorted((item for item in spellings if item), key=len, reverse=True)
        self.user = home.name

    def __call__(self, text: str) -> str:
        line = next((item.strip() for item in text.splitlines() if item.strip()), "")
        for spelling in self.spellings:
            line = line.replace(spelling, "<root>")
        # Any other user folder, such as a Windows short name (C:\Users\RUNNER~1), a runner's
        # temporary directory or another account, never reaches a receipt. This runs before the
        # user-name replacement, which would otherwise leave `C:\Users\<user>~1` unmatched.
        line = USER_FOLDER.sub("<home>", line)
        if self.user and len(self.user) > 2:
            line = re.sub(re.escape(self.user), "<user>", line, flags=re.IGNORECASE)
        return line[:REASON_LIMIT]


def resolve_executable(name: str) -> str | None:
    """Find a command the way a Windows shell would.

    npm installs an extensionless POSIX shim next to `name.cmd`; Python's `shutil.which`
    returns that shim first on Windows, and running it fails with WinError 193.
    """
    if os.name == "nt":
        for suffix in (".exe", ".cmd", ".bat"):
            found = shutil.which(name + suffix)
            if found:
                return found
    return shutil.which(name)


def scoped_environment(root: Path) -> dict[str, str]:
    environment = os.environ.copy()
    isolated_home.enter(root, fence=root, variables=environment)
    codex_home = root / ".codex"
    codex_home.mkdir(parents=True, exist_ok=True)
    environment["CODEX_HOME"] = str(codex_home)
    return environment


def run(command: list[str], environment: dict[str, str], cwd: Path, timeout: int) -> dict[str, Any]:
    try:
        completed = subprocess.run(
            command, cwd=cwd, env=environment, stdin=subprocess.DEVNULL, capture_output=True,
            text=True, encoding="utf-8", errors="replace", timeout=timeout, check=False,
        )
    except subprocess.TimeoutExpired:
        return {"code": None, "stdout": "", "stderr": f"timed out after {timeout} seconds"}
    except OSError as error:
        return {"code": None, "stdout": "", "stderr": str(error)}
    return {"code": completed.returncode, "stdout": completed.stdout, "stderr": completed.stderr}


def parse_json(text: str) -> dict[str, Any] | None:
    try:
        value = json.loads(text)
    except json.JSONDecodeError:
        return None
    return value if isinstance(value, dict) else None


# Answer-file names of the usage settings group and its percentage, newest first. Releases before
# 0.17.0-test.29 know only the old names (OV170-255, OV170-302) and refuse the new ones as
# `hive.invalid-input`.
USAGE_NAMES = (("usage_monitor", "threshold_remaining_percent"), ("usage_guard", "stop_remaining_percent"))


def answers(path: Path, hosts: list[str], names: tuple[str, str] = USAGE_NAMES[0]) -> Path:
    group, threshold = names
    selected = "\n".join(f"  - {host}" for host in hosts)
    path.write_text(
        "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: en\n"
        "  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\n"
        f"selected_hosts:\n{selected}\nskills:\n  mode: all\nupdate_check:\n  enabled: false\n"
        f"{group}:\n  enabled: true\n  {threshold}: 20\n"
        "  codexbar_fallback_enabled: false\n  discord:\n    enabled: false\n"
        "    request_privacy: summary\n    message_fields:\n      - remaining-usage\n"
        "      - project\n      - request\n      - progress\n      - host\n      - resume\n"
        "  project_overrides: {}\n",
        encoding="utf-8",
    )
    return path


def hive_step(hive: Path, arguments: list[str], root: Path, clean: Sanitizer) -> dict[str, Any]:
    outcome = run([str(hive), *arguments, "--user-root", str(root), "--output", "json"],
                  scoped_environment(root), root, HIVE_TIMEOUT)
    result = parse_json(outcome["stdout"]) or {}
    data = result.get("data") if isinstance(result.get("data"), dict) else {}
    step: dict[str, Any] = {
        "result": "pass" if outcome["code"] == 0 else "fail",
        "exit_code": outcome["code"],
        "code": result.get("code"),
        "unverified_hosts": data.get("unverified_hosts", []),
        "unverified_reasons": {key: clean(str(value)) for key, value in
                               (data.get("unverified_reasons") or {}).items()},
    }
    if outcome["code"] != 0:
        step["reason"] = clean(str(result.get("message") or outcome["stderr"] or "no output"))
        diagnostic = (data.get("diagnostic") or {}).get("original_message")
        if diagnostic:
            step["diagnostic"] = clean(str(diagnostic))
    return step


def seed_previous(previous: Path, work: Path, hosts: list[str], label: str,
                  clean: Sanitizer) -> tuple[Path, dict[str, Any]]:
    """Set up a new throwaway root with the previous release, in answer names it knows."""
    for names in USAGE_NAMES:
        root = work / f"update-{label}-{names[0]}"
        root.mkdir()
        step = hive_step(previous, ["setup", "--scope", "user", "--quick-answers",
                                    str(answers(work / f"{root.name}.yml", hosts, names)), "--apply"],
                         root, clean)
        if step["code"] != "hive.invalid-input":
            break
    return root, step


def host_version(host: str, executable: str | None, clean: Sanitizer) -> str | None:
    if executable is None:
        return None
    outcome = run([executable, "--version"], os.environ.copy(), ROOT, HOST_TIMEOUT)
    return clean(outcome["stdout"] or outcome["stderr"]) or None


def host_check(hive: Path, host: str, executable: str | None, root: Path,
               setup: dict[str, Any], clean: Sanitizer) -> dict[str, Any]:
    version = host_version(host, executable, clean)
    if executable is None:
        return {"version": None, "result": "unverified", "reason": "the host CLI is not installed on this computer"}
    if host in setup.get("unverified_hosts", []):
        reason = setup.get("unverified_reasons", {}).get(host, "Hive left this host unverified")
        return {"version": version, "result": "unverified", "reason": clean(reason)}
    validation = run([str(hive), "install", "--scope", "user", "--host", host, "--user-root", str(root),
                      "--validate", "--output", "json"], scoped_environment(root), root, HIVE_TIMEOUT)
    if validation["code"] != 0:
        detail = parse_json(validation["stdout"]) or {}
        return {"version": version, "result": "unverified",
                "reason": "Hive validation: " + clean(str(detail.get("message") or validation["stderr"]))}
    listing = run([executable, "plugin", "list", "--json"], scoped_environment(root), root, HOST_TIMEOUT)
    if listing["code"] != 0:
        return {"version": version, "result": "unverified",
                "reason": "read-only plugin list failed (sign-in may be required; no sign-in is attempted): "
                + clean(listing["stderr"] or listing["stdout"] or "no output")}
    if "aigent-hive" not in listing["stdout"]:
        return {"version": version, "result": "unverified",
                "reason": "the host plugin list does not name aigent-hive"}
    return {"version": version, "result": "pass"}


VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-([0-9A-Za-z.-]+))?")


def version_order(value: str) -> tuple | None:
    """Semver precedence for the versions this package publishes; None for anything else."""
    match = VERSION.fullmatch(value)
    if match is None:
        return None
    core = tuple(int(part) for part in match.groups()[:3])
    if match.group(4) is None:
        return (*core, 1, ())
    identifiers = tuple((0, int(item), "") if item.isdigit() else (1, 0, item)
                        for item in match.group(4).split("."))
    return (*core, 0, identifiers)


def previous_published(package_version: str, versions: list[str]) -> str | None:
    """The newest published version older than the candidate, as a user would update from."""
    candidate = version_order(package_version)
    if candidate is None:
        raise RuntimeError("--package-version is not a version")
    older = [item for item in versions if isinstance(item, str)
             and (order := version_order(item)) is not None and order < candidate]
    return max(older, key=version_order) if older else None


def previous_from_npm(package_version: str) -> str:
    npm = resolve_executable("npm")
    if npm is None:
        raise RuntimeError("npm is required for --previous-from-npm")
    outcome = run([npm, "view", "aigent-hive", "versions", "--json"], os.environ.copy(), ROOT, HIVE_TIMEOUT)
    versions = json.loads(outcome["stdout"]) if outcome["code"] == 0 and outcome["stdout"].strip() else None
    if not isinstance(versions, list):
        raise RuntimeError("the published aigent-hive versions could not be read from npm")
    previous = previous_published(package_version, versions)
    if previous is None:
        raise RuntimeError("npm has no published aigent-hive version older than the candidate")
    return previous


def previous_binary(args: argparse.Namespace, work: Path) -> Path | None:
    if args.previous_hive:
        return Path(args.previous_hive).resolve()
    if not args.previous_package:
        return None
    prefix = work / "previous-package"
    npm = resolve_executable("npm")
    if npm is None:
        raise RuntimeError("npm is required for --previous-package")
    outcome = run([npm, "install", "--no-save", "--ignore-scripts", "--prefix", str(prefix),
                   f"aigent-hive@{args.previous_package}"], os.environ.copy(), work, HIVE_TIMEOUT)
    if outcome["code"] != 0:
        raise RuntimeError("the previous package could not be installed from npm")
    name = "hive.exe" if os.name == "nt" else "hive"
    found = sorted((prefix / "node_modules/@aigent-hive").glob(f"*/bin/{name}"))
    if not found:
        raise RuntimeError("the previous package has no native binary for this computer")
    return found[0]


def monitor_step(hive: Path, root: Path, clean: Sanitizer) -> dict[str, Any]:
    """Read the monitor of the throwaway root only.

    Never point the candidate at the real user folder, not even for `status`: its first command
    there moves the saved settings to its own format, which the installed release cannot read.
    """
    outcome = run([str(hive), "usage", "monitor", "status", "--user-root", str(root), "--output", "json"],
                  scoped_environment(root), root, HOST_TIMEOUT)
    data = (parse_json(outcome["stdout"]) or {}).get("data") or {}
    if data.get("controller_alive") is True:
        return {"result": "pass", "scope": "throwaway-root", "state": "running",
                "version": data.get("running_monitor_version")}
    return {"result": "unverified", "scope": "throwaway-root", "state": "not-running",
            "reason": clean(str(data.get("error") or "a throwaway user folder has no approved usage monitor"))}


def product_digest() -> str:
    gate = runpy.run_path(str(ROOT / "scripts/check-test-release-gate.py"))
    return gate["product_digest"]("HEAD")


PLATFORM_PACKAGES = {
    ("Windows", "AMD64"): "win32-x64", ("Linux", "x86_64"): "linux-x64", ("Linux", "aarch64"): "linux-arm64",
    ("Darwin", "arm64"): "darwin-arm64", ("Darwin", "x86_64"): "darwin-x64",
}


def installed_package_matches(candidate: Path, platform_name: str, package_version: str) -> bool:
    package = candidate.parent.parent
    if (candidate.parent.name != "bin" or package.name != platform_name
            or package.parent.name != "@aigent-hive" or package.parent.parent.name != "node_modules"):
        return False
    try:
        manifest = json.loads((package / "package.json").read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return False
    return (isinstance(manifest, dict) and manifest.get("name") == f"@aigent-hive/{platform_name}"
            and manifest.get("version") == package_version)


def file_digest(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return "sha256:" + digest.hexdigest()


def source_commit() -> str:
    outcome = run(["git", "rev-parse", "HEAD"], os.environ.copy(), ROOT, HOST_TIMEOUT)
    if outcome["code"] != 0:
        raise RuntimeError("the source commit could not be read")
    return outcome["stdout"].strip()


def stage_candidate(candidate: Path, package_version: str, work: Path) -> Path:
    """Place the candidate in the npm platform-package layout that `hive update` authenticates.

    `hive update` refuses a bare binary ("outside a supported install layout"); users always run
    it from the npm platform package, so the check runs the candidate from that same layout.
    """
    platform_name = PLATFORM_PACKAGES.get((platform.system(), platform.machine()))
    if platform_name is None:
        raise RuntimeError("no npm platform package exists for this computer")
    if installed_package_matches(candidate, platform_name, package_version):
        # The exact npm platform package is already installed: check it where npm put it.
        return candidate
    package = work / "candidate-package" / "node_modules" / "@aigent-hive" / platform_name
    (package / "bin").mkdir(parents=True)
    staged = package / "bin" / candidate.name
    shutil.copy2(candidate, staged)
    product = package_version.split("-test", 1)[0]
    (package / "package.json").write_text(json.dumps({
        "name": f"@aigent-hive/{platform_name}", "version": package_version,
        "aigentHive": {"productVersion": product},
    }, indent=2) + "\n", encoding="utf-8")
    return staged


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidate", required=True, help="candidate hive binary")
    parser.add_argument("--work", required=True, help="new empty throwaway directory")
    parser.add_argument("--hosts", default=",".join(HOSTS))
    parser.add_argument("--package-version")
    parser.add_argument("--previous-hive", help="binary of the previous published test release")
    parser.add_argument("--previous-package", help="previous published npm version, e.g. 0.17.0-test.8")
    parser.add_argument("--previous-from-npm", action="store_true",
                        help="use the newest published aigent-hive version older than --package-version")
    parser.add_argument("--claude-session", choices=("pass", "unverified"))
    parser.add_argument("--claude-session-note", default="")
    parser.add_argument("--receipt", help="write the release receipt here")
    parser.add_argument("--candidate-run-id", help="Release candidate workflow run that built the candidate")
    parser.add_argument("--bind-artifact", action="append", default=[],
                        help="candidate artifact whose SHA-256 the receipt records (repeatable)")
    args = parser.parse_args()

    candidate = Path(args.candidate).resolve()
    work = Path(args.work).resolve()
    if work.exists() and any(work.iterdir()):
        parser.error("--work must be a new or empty throwaway directory")
    home = isolated_home.account_home().resolve()
    if work == home or home.is_relative_to(work):
        parser.error("--work must not be the user folder")
    requested = [item.strip() for item in args.hosts.split(",") if item.strip()]
    if not requested or any(item not in HOSTS for item in requested):
        parser.error("--hosts accepts claude, codex and antigravity")
    if args.receipt and (not args.package_version or not args.claude_session):
        print(CLAUDE_SESSION_STEPS, file=sys.stderr)
        parser.error("a receipt needs --package-version and --claude-session")
    if sum(bool(item) for item in (args.previous_hive, args.previous_package, args.previous_from_npm)) > 1:
        parser.error("give only one of --previous-hive, --previous-package and --previous-from-npm")
    if args.previous_from_npm and not args.package_version:
        parser.error("--previous-from-npm needs --package-version")
    if bool(args.candidate_run_id) != bool(args.bind_artifact):
        parser.error("--candidate-run-id and --bind-artifact go together")
    if args.candidate_run_id and (not args.receipt or not re.fullmatch(r"[1-9][0-9]*", args.candidate_run_id)):
        parser.error("--candidate-run-id needs a numeric run id and --receipt")
    bound = [Path(item).resolve() for item in args.bind_artifact]
    if any(not item.is_file() for item in bound) or len({item.name for item in bound}) != len(bound):
        parser.error("--bind-artifact needs existing files with distinct names")
    work.mkdir(parents=True, exist_ok=True)
    installed_root = None
    if args.package_version:
        staged = stage_candidate(candidate, args.package_version, work)
        if staged == candidate:
            installed_root = candidate.parents[4]
        candidate = staged
    clean = Sanitizer(work, candidate, *([installed_root] if installed_root else []))
    if args.previous_from_npm:
        try:
            args.previous_package = previous_from_npm(args.package_version)
        except RuntimeError as error:
            parser.error(str(error))
    executables = {host: resolve_executable(EXECUTABLES[host]) for host in requested}
    available = [host for host in requested if executables[host]]

    fresh_root = work / "fresh"
    fresh_root.mkdir()
    report: dict[str, Any] = {"schema_version": 1, "os": f"{platform.system()} {platform.release()}".strip(),
                              "date": datetime.date.today().isoformat()}
    if available:
        report["fresh_install"] = hive_step(candidate, ["setup", "--scope", "user", "--quick-answers",
                                            str(answers(work / "fresh-answers.yml", available)), "--apply"],
                                            fresh_root, clean)
    else:
        report["fresh_install"] = {"result": "fail", "reason": "no real host CLI is installed"}
    report["hosts"] = {host: host_check(candidate, host, executables[host], fresh_root,
                                        report["fresh_install"], clean) for host in requested}

    try:
        previous = previous_binary(args, work)
    except RuntimeError as error:
        previous, report["update_from_previous"] = None, {"result": "fail", "reason": str(error)}
    if previous is not None and available:
        # Seed the way a real user got there: the previous release working with the hosts it
        # supports. When it cannot activate a host (for example a host CLI that changed after it
        # shipped), seed again without that host so the update starts from saved settings.
        seed_hosts = list(available)
        update_root, seeded = seed_previous(previous, work, seed_hosts, "all", clean)
        if seeded["result"] != "pass" and len(available) > 1:
            # Find the hosts the previous release can still activate, one at a time.
            seed_hosts = [host for host in available
                          if seed_previous(previous, work, [host], f"only-{host}", clean)[1]["result"] == "pass"]
            if seed_hosts and seed_hosts != available:
                update_root, seeded = seed_previous(previous, work, seed_hosts, "supported", clean)
        seeded["hosts"] = seed_hosts
        # A previous release that failed part-way leaves the same half-applied state a real user
        # has, so the candidate must still update from it instead of the check stopping here.
        step = hive_step(candidate, ["update", "--non-interactive", "--confirm"], update_root, clean)
        step["from_package_version"] = args.previous_package or "binary"
        step["previous_install"] = {key: seeded[key] for key in ("result", "code", "reason", "hosts") if key in seeded}
        report["update_from_previous"] = step
    elif "update_from_previous" not in report:
        report["update_from_previous"] = {"result": "unverified",
                                          "reason": "no previous release was given (--previous-hive or --previous-package)"}
    report["usage_monitor"] = monitor_step(candidate, fresh_root, clean)
    if args.claude_session:
        report["claude_session"] = {"result": args.claude_session, "reason": clean(args.claude_session_note)}
    else:
        report["claude_session"] = {"result": "unverified", "reason": "not recorded yet"}
        print(CLAUDE_SESSION_STEPS, file=sys.stderr)
    # Leave no scheduled task behind for a throwaway root.
    run([str(candidate), "usage", "monitor", "disable", "--user-root", str(fresh_root), "--output", "json"],
        scoped_environment(fresh_root), fresh_root, HOST_TIMEOUT)

    if args.receipt:
        report = {"schema_version": 1, "package_version": args.package_version,
                  "product_digest": product_digest(), **{k: v for k, v in report.items() if k != "schema_version"}}
        if args.candidate_run_id:
            # Bind the receipt to the exact candidate run, commit and artifact bytes it checked.
            report["candidate"] = {"run_id": args.candidate_run_id, "source_commit": source_commit(),
                                   "artifacts": {item.name: file_digest(item) for item in bound}}
        receipt = Path(args.receipt)
        receipt.parent.mkdir(parents=True, exist_ok=True)
        receipt.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2, ensure_ascii=False))
    # Hive itself must never crash on a host problem; host trouble is reported, not fatal.
    return 0 if report["fresh_install"]["result"] == "pass" else 1


if __name__ == "__main__":
    from isolated_home import run_script

    raise SystemExit(run_script(main))
