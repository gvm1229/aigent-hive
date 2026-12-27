#!/usr/bin/env python3
"""Prove where an update-matrix cell runs (OV170-442).

A cell runs real public binaries, so it may only run on a machine that is thrown away:

- `github-hosted`: a GitHub-hosted runner (the default)
- `local-vm`: a fresh clone of a macOS virtual machine, chosen with `--place local-vm`

`local-vm` needs every condition of `CONDITIONS` at once and names each one that failed. The
expected values are measured, never guessed: `local-vm.json` starts as `not-measured`, and in that
state the option refuses everywhere.

    python3 scripts/update-matrix/place.py probe                 # read-only; prints the facts
    tart exec -i <vm> <python> - probe < scripts/update-matrix/place.py   # the same inside a VM
    python3 scripts/update-matrix/place.py record --vm vm.json --real-mac mac.json

The probe prints no account name, serial number, variable of a sign-in or file name of the user.
How to run and read results: docs/architecture/update-matrix.md.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

# The probe also runs from standard input, where no file and no neighbour module exists.
HERE = Path(globals().get("__file__", "place.py")).resolve().parent
SETTINGS = HERE / "local-vm.json"

GITHUB, LOCAL_VM = "github-hosted", "local-vm"
KINDS = (GITHUB, LOCAL_VM)
# What the base image must provide.
VM_USER = "hivematrix"
VM_HOME = "/Users/" + VM_USER
TOOLS = "/opt/hive-matrix/bin"
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"
RUN_FOLDER = "aigent-hive-matrix"
CLONE_PREFIX = "hive-matrix-"
MARKER, USED_MARKER = "clone.json", "clone.used.json"
MAX_BOOT_SECONDS = 2 * 3600

HARDWARE = ("hv_vmm_present", "hw_model", "cpu_brand", "platform_model", "platform_manufacturer", "virtio_classes")
MEASURED_VM = (*HARDWARE, "os_version", "local_accounts")
# The maintainer's Mac (2026-12-28). No measurement may ever name it as the virtual machine.
KNOWN_REAL_MODELS = frozenset({"Mac14,2"})

CONDITIONS = ("measured", "platform", "virtual-machine", "hardware", "os-version", "tools", "dedicated-user",
              "accounts", "no-github-variables", "no-credential-variables", "no-shared-folders", "clean-home",
              "no-host-apps", "free-disk", "clone-marker")

GITHUB_VARIABLES = ("GITHUB_ACTIONS", "GITHUB_RUN_ID", "GITHUB_TOKEN", "RUNNER_ENVIRONMENT", "RUNNER_TEMP", "CI")
CREDENTIAL_VARIABLE = re.compile(r"(TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|CREDENTIAL|SSH_AUTH_SOCK)", re.IGNORECASE)
LOCAL_MOUNT_TYPES = frozenset({"apfs", "devfs", "autofs"})
SHARED_FOLDER = "/Volumes/My Shared Files"
# Data of Hive or a host, and stored sign-ins. Any of them means the home folder is in use.
HOME_TRACES = (".hive", ".claude", ".claude.json", ".codex", ".gemini", ".antigravity", ".agents", ".ssh", ".npmrc",
               ".netrc", ".aws", ".git-credentials", ".gitconfig", ".config", ".docker", ".gnupg",
               "Library/Application Support/Claude", "Library/Application Support/Codex",
               "Library/Application Support/Antigravity", "Library/Preferences/MobileMeAccounts.plist")
HOME_ENTRIES = frozenset({"Applications", "Desktop", "Documents", "Downloads", "Library", "Movies", "Music", "Pictures",
                          "Public", RUN_FOLDER, ".CFUserTextEncoding", ".DS_Store", ".Trash", ".bash_history",
                          ".lesshst", ".localized", ".npm", ".viminfo", ".zprofile", ".zsh_history", ".zsh_sessions",
                          ".zshrc"})
HOST_APPS = ("Claude", "Codex", "ChatGPT", "Antigravity", "Gemini")


class Refused(Exception):
    """The machine is not proven to be disposable. `failures` maps condition to reason."""

    def __init__(self, failures: dict[str, str]):
        self.failures = failures
        super().__init__("not a proven disposable macOS virtual machine: "
                         + "; ".join(f"{name}: {reason}" for name, reason in failures.items()))


# ---- facts ------------------------------------------------------------------------------------
def output(*command: str) -> str | None:
    """Text of a read-only system command, or None when it cannot answer."""
    try:
        result = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, timeout=60, check=False,
                                env={**os.environ, "PATH": f"{TOOLS}:{SYSTEM_PATH}"} if os.name != "nt" else None)
    except (OSError, subprocess.SubprocessError):
        return None
    return result.stdout.decode(errors="replace").strip() if result.returncode == 0 else None


def account() -> tuple[str | None, str | None]:
    """(name, home) from the account record; variables such as HOME do not decide it."""
    try:
        import pwd

        entry = pwd.getpwuid(os.getuid())
        return entry.pw_name, entry.pw_dir
    except (ImportError, KeyError):
        return None, None


def quoted_property(text: str | None, name: str) -> str | None:
    match = re.search(rf'"{name}" = <"([^"]*)">', text or "")
    return match.group(1) if match else None


def mount_types(text: str | None) -> list[str] | None:
    """File system types that are not a plain local macOS volume."""
    if not text:
        return None
    types = [match.group(1) if (match := re.search(r"\(([^,()]+)[^()]*\)$", line.strip())) else "unreadable"
             for line in text.splitlines()]
    return sorted({kind for kind in types if kind not in LOCAL_MOUNT_TYPES})


def collect(run=output, environ=None, who=account, exists=os.path.lexists) -> dict:
    """Every fact the conditions need. Reads only; a fact that cannot be read is None."""
    environ = os.environ if environ is None else environ
    name, home = who()
    device = run("/usr/sbin/ioreg", "-rd1", "-c", "IOPlatformExpertDevice")
    registry = run("/usr/sbin/ioreg", "-l", "-w0")
    accounts = run("/usr/bin/dscl", ".", "-list", "/Users", "UniqueID")
    boot = re.search(r"\bsec = (\d+)", run("/usr/sbin/sysctl", "-n", "kern.boottime") or "")
    try:
        entries = os.listdir(home) if home else None
        free = shutil.disk_usage(home).free // 1024 ** 3 if home else None
    except OSError:
        entries = free = None
    return {
        "platform": sys.platform, "machine": platform.machine(),
        "hardware": {
            "hv_vmm_present": run("/usr/sbin/sysctl", "-n", "kern.hv_vmm_present"),
            "hw_model": run("/usr/sbin/sysctl", "-n", "hw.model"),
            "cpu_brand": run("/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"),
            "platform_model": quoted_property(device, "model"),
            "platform_manufacturer": quoted_property(device, "manufacturer"),
            "virtio_classes": None if registry is None else sorted(
                set(re.findall(r"<class (\w*virtio\w*)", registry, re.IGNORECASE))),
        },
        "os_version": run("/usr/bin/sw_vers", "-productVersion"),
        "tools": {"node": run(TOOLS + "/node", "--version"), "npm": run(TOOLS + "/npm", "--version"),
                  "python": platform.python_version()},
        "dedicated_user": name == VM_USER and home == VM_HOME and environ.get("HOME") == VM_HOME,
        "local_accounts": None if accounts is None else sum(
            int(line.split()[-1]) >= 500 for line in accounts.splitlines() if re.search(r"\s\d+$", line)),
        "github_variables": [key for key in GITHUB_VARIABLES if key in environ],
        "credential_variables": sorted(key for key in environ if CREDENTIAL_VARIABLE.search(key)),
        "foreign_mount_types": mount_types(run("/sbin/mount")),
        "shared_folder": exists(SHARED_FOLDER),
        "home_traces": None if home is None else [item for item in HOME_TRACES if exists(os.path.join(home, item))],
        "unexpected_home_entries": None if entries is None else sum(
            entry not in HOME_ENTRIES and entry not in HOME_TRACES for entry in entries),
        "host_apps": [app for app in HOST_APPS if exists(f"/Applications/{app}.app")],
        "free_gib": free,
        "boot_time": int(boot.group(1)) if boot else None,
    }


# ---- expected values --------------------------------------------------------------------------
def load_settings(path: Path = SETTINGS) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def settings_problem(settings: dict) -> str | None:
    """Why the expected values cannot be used, or None."""
    if settings.get("state") != "measured":
        return "the expected values in local-vm.json are not measured"
    vm, real = settings.get("vm") or {}, settings.get("real_mac") or {}
    missing = [f"vm.{key}" for key in MEASURED_VM if not vm.get(key)]
    # A real Mac may truly have no virtio class; every other value must be there.
    missing += [f"real_mac.{key}" for key in HARDWARE if real.get(key) in (None, "")]
    if missing:
        return "local-vm.json lacks " + ", ".join(missing)
    if vm["hv_vmm_present"] != "1" or real["hv_vmm_present"] != "0":
        return "local-vm.json does not hold one virtual and one real machine"
    if vm["hw_model"] in KNOWN_REAL_MODELS or vm["hw_model"] == real["hw_model"]:
        return "local-vm.json names the model of a real Mac as the virtual machine"
    if sum(vm[key] != real[key] for key in HARDWARE[1:]) < 2:
        return "local-vm.json tells the virtual machine from a real Mac by fewer than two hardware facts"
    return None


def marker_problem(facts: dict, request: dict, root: Path, now: float) -> str | None:
    """Why the one-time marker of this clone is not valid, or None."""
    path = root / MARKER
    if os.path.lexists(root / USED_MARKER):
        return "this clone already ran a cell"
    if path.is_symlink() or not path.is_file():
        return "no clone marker"
    try:
        marker = json.loads(path.read_text(encoding="utf-8"))
        written = path.stat().st_mtime
    except (OSError, ValueError):
        return "the clone marker is not readable"
    if not isinstance(marker, dict) or not re.fullmatch(r"[0-9a-f]{64}", str(marker.get("nonce"))):
        return "the clone marker holds no one-time value"
    if not re.fullmatch(r"[0-9a-f]{40}", str(marker.get("commit"))):
        return "the clone marker names no commit"
    if not str(marker.get("clone")).startswith(CLONE_PREFIX):
        return "the clone marker names no matrix clone"
    wrong = [key for key in ("nonce", "os", "version", "package_version") if marker.get(key) != request.get(key)]
    if wrong:
        return "the clone marker is for another run: " + ", ".join(wrong)
    boot = facts.get("boot_time")
    # A marker inside the image is older than the first start of the clone.
    if boot is None or written < boot or written > now + 60:
        return "the clone marker was not written after this machine started"
    if now - boot > MAX_BOOT_SECONDS:
        return "this machine started too long ago for a fresh clone"
    return None


def failures(facts: dict, settings: dict, request: dict, root: Path, now: float | None = None) -> dict[str, str]:
    """Every failed condition with its reason. Empty only for a proven disposable machine."""
    now = time.time() if now is None else now
    pins, vm = settings.get("pins") or {}, settings.get("vm") or {}
    hardware, found = facts.get("hardware") or {}, {}

    def need(name: str, holds: bool, reason: str) -> None:
        if not holds:
            found[name] = reason

    problem = settings_problem(settings)
    need("measured", problem is None, problem or "")
    need("platform", facts.get("platform") == "darwin" and facts.get("machine") == "arm64",
         f"{facts.get('platform')} {facts.get('machine')} is not macOS on Apple silicon")
    need("virtual-machine", hardware.get("hv_vmm_present") == "1", "the kernel reports a real computer")
    different = [key for key in HARDWARE if not hardware.get(key) or hardware.get(key) != vm.get(key)]
    if hardware.get("hw_model") in KNOWN_REAL_MODELS:
        different.append("hw_model of a real Mac")
    need("hardware", not different, "differs from the measured virtual machine: " + ", ".join(different))
    version = facts.get("os_version")
    need("os-version", bool(version) and version == vm.get("os_version")
         and version.split(".")[0] == pins.get("os_major"), f"macOS {version} is not the measured version")
    tools = facts.get("tools") or {}
    wrong = [f"{key} {tools.get(key)}" for key in ("node", "npm", "python")
             if not tools.get(key) or tools.get(key) != pins.get(key)]
    need("tools", not wrong, "not the pinned versions: " + ", ".join(wrong))
    need("dedicated-user", facts.get("dedicated_user") is True, f"the account is not {VM_USER} with home {VM_HOME}")
    count = facts.get("local_accounts")
    need("accounts", bool(count) and count == vm.get("local_accounts"), f"{count} local accounts")
    for name, key, text in (("no-github-variables", "github_variables", "variables of GitHub Actions are set: "),
                            ("no-credential-variables", "credential_variables", "variables hold sign-ins: "),
                            ("no-host-apps", "host_apps", "installed host apps: ")):
        value = facts.get(key)
        need(name, value == [], text + (", ".join(value) if value else "unknown"))
    mounts = facts.get("foreign_mount_types")
    need("no-shared-folders", mounts == [] and facts.get("shared_folder") is False,
         "shared or foreign volumes: " + (", ".join(mounts) if mounts else "unknown or a shared folder"))
    traces, unexpected = facts.get("home_traces"), facts.get("unexpected_home_entries")
    need("clean-home", traces == [] and unexpected == 0,
         f"the home folder is in use: {', '.join(traces or []) or 'no known trace'}, {unexpected} unexpected entries")
    free, floor = facts.get("free_gib"), pins.get("min_free_gib")
    need("free-disk", bool(free) and bool(floor) and free >= floor, f"{free} GiB free, {floor} needed")
    problem = marker_problem(facts, request, root, now)
    need("clone-marker", problem is None, problem or "")
    return found


# ---- proof ------------------------------------------------------------------------------------
def scripts_digest(root: Path | None = None) -> str:
    """One value for the matrix scripts and the stand-ins they copy, whatever the line endings."""
    root = root or HERE.parents[1]
    names = [path.relative_to(root).as_posix() for path in (root / "scripts/update-matrix").iterdir()
             if path.suffix in {".py", ".json"}]
    names += ["scripts/isolated_home.py", "requirements-conformance.txt", "tests/fixtures/setup/answers-no-role-no-hook.yml",
              "tests/fixtures/setup/capabilities-antigravity-absent.json",
              "tests/fixtures/setup/capabilities-codex-host-native.json",
              "tests/fixtures/setup/capabilities-claude-host-native.json",
              "tests/fixtures/native-orchestration/agy-stub.py",
              "tests/fixtures/native-orchestration/plugin-host-stub.py"]
    digest = hashlib.sha256()
    for name in sorted(names):
        data = (root / name).read_bytes().replace(b"\r\n", b"\n")
        digest.update(json.dumps([name, hashlib.sha256(data).hexdigest()]).encode())
    return digest.hexdigest()


def require_local_vm(request: dict, *, facts: dict | None = None, settings: dict | None = None,
                     root: Path | None = None) -> dict:
    """The `place` part of the receipt, or Refused. Uses up the marker of the clone."""
    facts = collect() if facts is None else facts
    settings = load_settings() if settings is None else settings
    root = Path(VM_HOME, RUN_FOLDER) if root is None else root
    found = failures(facts, settings, request, root)
    if found:
        raise Refused(found)
    marker = json.loads((root / MARKER).read_text(encoding="utf-8"))
    os.replace(root / MARKER, root / USED_MARKER)
    return {"kind": LOCAL_VM, "commit": marker["commit"], "scripts_sha256": scripts_digest(),
            "os_version": facts["os_version"], "tools": facts["tools"], "clone": marker["clone"],
            "nonce_sha256": hashlib.sha256(marker["nonce"].encode()).hexdigest(),
            "proof": {"conditions": {name: True for name in CONDITIONS}, "hardware": facts["hardware"]}}


def require_github(environ=None, disposable=None) -> dict:
    """The `place` part of the receipt for a GitHub-hosted runner, or Refused. The variables can be
    copied to any computer, so the account record must also be the one of GitHub's machines."""
    environ = os.environ if environ is None else environ
    if not (environ.get("GITHUB_ACTIONS") == "true" and environ.get("RUNNER_ENVIRONMENT") == "github-hosted"):
        raise Refused({"github-variables": "not a job on a GitHub-hosted runner"})
    if disposable is None:
        sys.path.insert(0, str(HERE.parent))
        from isolated_home import disposable_runner as disposable
    if not disposable():
        raise Refused({"runner-account": "the account is not the one of a GitHub-hosted runner"})
    return {"kind": GITHUB, "commit": environ.get("GITHUB_SHA"), "scripts_sha256": scripts_digest(),
            "os_version": platform.mac_ver()[0] or platform.platform(), "run_id": environ.get("GITHUB_RUN_ID"),
            "run_attempt": environ.get("GITHUB_RUN_ATTEMPT"), "runner_name": environ.get("RUNNER_NAME"),
            "proof": {"conditions": {"github-variables": True, "runner-account": True}}}


def receipt_problems(place: dict, settings: dict) -> list[str]:
    """Why the `place` part of a local receipt proves nothing; [] when it holds every condition."""
    problem = settings_problem(settings)
    if problem:
        return [problem]
    proof, vm, pins = place.get("proof") or {}, settings["vm"], settings["pins"]
    problems = []
    if proof.get("conditions") != {name: True for name in CONDITIONS}:
        problems.append("the proof does not hold every condition")
    if proof.get("hardware") != {key: vm[key] for key in HARDWARE}:
        problems.append("the hardware is not the measured virtual machine")
    if place.get("os_version") != vm["os_version"]:
        problems.append("the macOS version is not the measured one")
    if place.get("tools") != {key: pins[key] for key in ("node", "npm", "python")}:
        problems.append("the tools are not the pinned versions")
    if not re.fullmatch(r"[0-9a-f]{64}", str(place.get("nonce_sha256"))):
        problems.append("no one-time value of a clone")
    return problems


def record(vm: dict, real: dict, settings: dict) -> dict:
    """The settings with both probe results. A new measurement needs a new comparison."""
    result = {**settings, "state": "measured", "comparison": None,
              "vm": {**vm["hardware"], "os_version": vm["os_version"], "local_accounts": vm["local_accounts"]},
              "real_mac": dict(real["hardware"])}
    problem = settings_problem(result)
    if problem:
        raise SystemExit(problem)
    return result


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("probe", help="print the facts of this machine; changes nothing")
    save = sub.add_parser("record", help="write two probe results into local-vm.json")
    save.add_argument("--vm", type=Path, required=True)
    save.add_argument("--real-mac", type=Path, required=True)
    args = parser.parse_args(argv)
    if args.command == "probe":
        facts = collect()
        facts["credential_variables"] = len(facts["credential_variables"])
        print(json.dumps(facts, indent=2))
        return 0
    vm, real = (json.loads(path.read_text(encoding="utf-8")) for path in (args.vm, args.real_mac))
    SETTINGS.write_text(json.dumps(record(vm, real, load_settings()), indent=2) + "\n", encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
