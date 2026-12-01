#!/usr/bin/env python3
"""Check a Hive candidate against the real host CLIs on this computer (OV170-068).

Every Hive write happens in a new throwaway user root. Host CLIs run with HOME/USERPROFILE
and CODEX_HOME pointed at that root, so the real user installation is never changed. The
script never signs in, reads no credential file and calls no model provider.

Modes:
- CI: `--work <dir>` only. Prints a JSON report; exits 1 only when Hive itself fails.
- Release receipt: add `--receipt docs/releases/local-client/<package-version>.json`,
  `--previous-hive` or `--previous-package`, and the Claude session confirmation.
"""

from __future__ import annotations

import argparse
import datetime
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


class Sanitizer:
    """Remove local paths and the user name from text that goes into a report."""

    def __init__(self, *paths: Path) -> None:
        home = Path.home()
        spellings = {str(home), home.as_posix()}
        for path in paths:
            spellings.update({str(path), path.as_posix()})
        self.spellings = sorted((item for item in spellings if item), key=len, reverse=True)
        self.user = home.name

    def __call__(self, text: str) -> str:
        line = next((item.strip() for item in text.splitlines() if item.strip()), "")
        for spelling in self.spellings:
            line = line.replace(spelling, "<root>")
        if self.user and len(self.user) > 2:
            line = re.sub(re.escape(self.user), "<user>", line, flags=re.IGNORECASE)
        return line[:REASON_LIMIT]


def scoped_environment(root: Path) -> dict[str, str]:
    environment = os.environ.copy()
    codex_home = root / ".codex"
    codex_home.mkdir(parents=True, exist_ok=True)
    environment["CODEX_HOME"] = str(codex_home)
    environment["USERPROFILE" if os.name == "nt" else "HOME"] = str(root)
    environment.pop("CLAUDE_CONFIG_DIR", None)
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


def answers(path: Path, hosts: list[str]) -> Path:
    selected = "\n".join(f"  - {host}" for host in hosts)
    path.write_text(
        "schema_version: 1\ninterface_language: en\nwiki:\n  enabled: true\n  language: en\n"
        "  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n  id: balanced\n"
        f"selected_hosts:\n{selected}\nskills:\n  mode: all\nupdate_check:\n  enabled: false\n"
        "usage_guard:\n  enabled: true\n  stop_remaining_percent: 20\n"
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
    return step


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


def previous_binary(args: argparse.Namespace, work: Path) -> Path | None:
    if args.previous_hive:
        return Path(args.previous_hive).resolve()
    if not args.previous_package:
        return None
    prefix = work / "previous-package"
    npm = shutil.which("npm")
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
    environment = scoped_environment(root)
    outcome = run([str(hive), "usage", "monitor", "status", "--user-root", str(root), "--output", "json"],
                  environment, root, HOST_TIMEOUT)
    data = (parse_json(outcome["stdout"]) or {}).get("data") or {}
    if data.get("controller_alive") is True:
        return {"result": "pass", "scope": "throwaway-root", "state": "running",
                "version": data.get("running_monitor_version")}
    # A throwaway root has no approved monitor. Read the real installation's status only.
    real = run([str(hive), "usage", "monitor", "status", "--user-root", str(Path.home()), "--output", "json"],
               os.environ.copy(), ROOT, HOST_TIMEOUT)
    status = (parse_json(real["stdout"]) or {}).get("data") or {}
    if status.get("controller_alive") is True:
        return {"result": "pass", "scope": "real-installation-read-only", "state": "running",
                "version": status.get("running_monitor_version")}
    return {"result": "unverified", "scope": "real-installation-read-only",
            "state": "not-running", "reason": clean(str(status.get("error") or real["stderr"]
                                                         or "no running usage monitor was found"))}


def product_digest() -> str:
    gate = runpy.run_path(str(ROOT / "scripts/check-test-release-gate.py"))
    return gate["product_digest"]("HEAD")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidate", required=True, help="candidate hive binary")
    parser.add_argument("--work", required=True, help="new empty throwaway directory")
    parser.add_argument("--hosts", default=",".join(HOSTS))
    parser.add_argument("--package-version")
    parser.add_argument("--previous-hive", help="binary of the previous published test release")
    parser.add_argument("--previous-package", help="previous published npm version, e.g. 0.17.0-test.8")
    parser.add_argument("--claude-session", choices=("pass", "unverified"))
    parser.add_argument("--claude-session-note", default="")
    parser.add_argument("--receipt", help="write the release receipt here")
    args = parser.parse_args()

    candidate = Path(args.candidate).resolve()
    work = Path(args.work).resolve()
    if work.exists() and any(work.iterdir()):
        parser.error("--work must be a new or empty throwaway directory")
    if work == Path.home().resolve() or Path.home().resolve().is_relative_to(work):
        parser.error("--work must not be the user folder")
    requested = [item.strip() for item in args.hosts.split(",") if item.strip()]
    if not requested or any(item not in HOSTS for item in requested):
        parser.error("--hosts accepts claude, codex and antigravity")
    if args.receipt and (not args.package_version or not args.claude_session):
        print(CLAUDE_SESSION_STEPS, file=sys.stderr)
        parser.error("a receipt needs --package-version and --claude-session")
    work.mkdir(parents=True, exist_ok=True)
    clean = Sanitizer(work, candidate)
    executables = {host: shutil.which(EXECUTABLES[host]) for host in requested}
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
        update_root = work / "update"
        update_root.mkdir()
        seeded = hive_step(previous, ["setup", "--scope", "user", "--quick-answers",
                                      str(answers(work / "update-answers.yml", available)), "--apply"],
                           update_root, clean)
        if seeded["result"] != "pass" and not seeded["unverified_hosts"]:
            report["update_from_previous"] = {"result": "fail", "reason": "the previous release did not install: "
                                              + seeded.get("reason", "unknown")}
        else:
            step = hive_step(candidate, ["update", "--scope", "user", "--hosts", ",".join(available), "--apply"],
                             update_root, clean)
            step["from_package_version"] = args.previous_package or "binary"
            report["update_from_previous"] = step
    elif "update_from_previous" not in report:
        report["update_from_previous"] = {"result": "unverified",
                                          "reason": "no previous release was given (--previous-hive or --previous-package)"}
    report["usage_monitor"] = monitor_step(candidate, fresh_root, clean)
    if args.claude_session:
        report["claude_session"] = {"result": args.claude_session, "note": clean(args.claude_session_note)}
    else:
        report["claude_session"] = {"result": "unverified", "reason": "not recorded yet"}
        print(CLAUDE_SESSION_STEPS, file=sys.stderr)
    # Leave no scheduled task behind for a throwaway root.
    run([str(candidate), "usage", "monitor", "disable", "--user-root", str(fresh_root), "--output", "json"],
        scoped_environment(fresh_root), fresh_root, HOST_TIMEOUT)

    if args.receipt:
        report = {"schema_version": 1, "package_version": args.package_version,
                  "product_digest": product_digest(), **{k: v for k, v in report.items() if k != "schema_version"}}
        receipt = Path(args.receipt)
        receipt.parent.mkdir(parents=True, exist_ok=True)
        receipt.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2, ensure_ascii=False))
    # Hive itself must never crash on a host problem; host trouble is reported, not fatal.
    return 0 if report["fresh_install"]["result"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
