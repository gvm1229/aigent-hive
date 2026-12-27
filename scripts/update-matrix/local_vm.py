#!/usr/bin/env python3
"""Run macOS update-matrix cells in disposable Tart virtual machines on the maintainer's Mac.

    python3 scripts/update-matrix/local_vm.py --commit <40 hex> --package-version 0.17.0-test.N \\
        --cells 0.11.0,0.10.1 --base-image <local Tart image> --output <new folder>

Each cell gets a fresh clone of the base image. The files of the commit go in through `tart exec`,
only the receipt and the log come out, and the clone is deleted also after a failure or Ctrl-C.
No GitHub runner is registered, no token is passed and no folder is shared. At most two virtual
machines run at once (Apple's licence); the default is one (16 GB of memory).

Known, accepted risk: the clone uses Tart's default network, so a program inside can reach the
host and the local network. How to prepare the image: docs/architecture/update-matrix.md.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor, wait
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import matrix  # noqa: E402
import place  # noqa: E402

ROOT = HERE.parents[1]
MAX_RUNNING = 2
MIN_HOST_FREE_GIB = 20
PACKAGE = re.compile(r"\d+\.\d+\.\d+(-test\.[1-9]\d*)?")
IMAGE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:/@-]*")
GUEST_FOLDER = f"{place.VM_HOME}/{place.RUN_FOLDER}"
# Nothing from the host's environment reaches the guest: `env -i` starts from an empty one.
GUEST_ENV = ("/usr/bin/env", "-i", f"HOME={place.VM_HOME}", f"USER={place.VM_USER}", f"LOGNAME={place.VM_USER}",
             "LANG=en_US.UTF-8", f"PATH={place.TOOLS}:{place.SYSTEM_PATH}")
# Tart 2.43.0 ends one `exec` with "Transport became inactive" when its input is too long: 32 MiB
# arrived, 64 MiB and the 86 MB commit did not (measured 2026-12-28). So the archive goes in parts.
PART_BYTES = 16 * 1024 ** 2
ADD_PART = 'umask 077; mkdir -p "$1/source" && exec /bin/cat >> "$1/commit.tar"'
# A lost or cut part must never be tested: only the archive of the host is unpacked.
UNPACK = '''set -eu
given=$(/usr/bin/shasum -a 256 "$1/commit.tar")
[ "${given%% *}" = "$2" ] || { echo "the archive in the clone differs from the one of the host"; exit 1; }
/usr/bin/tar -xf "$1/commit.tar" -C "$1/source"
exec /bin/rm "$1/commit.tar"
'''
WRITE_MARKER = 'umask 077; exec /bin/cat > "$1/clone.json"'
RUN_CELL = '''set -eu
folder=$1; shift
cd "$folder/source"
python3 -m venv "$folder/venv"
"$folder/venv/bin/python" -m pip install --disable-pip-version-check --quiet -r requirements-conformance.txt
exec "$folder/venv/bin/python" scripts/update-matrix/run_cell.py "$@"
'''


class Failed(Exception):
    pass


class Tart:
    """The `tart` program. `stop` ends running commands; clean-up commands do not listen to it."""

    def __init__(self, command: list[str], stop: threading.Event):
        self.command, self.stop = command, stop
        # Only what Tart needs. A token in the host's environment is not passed on.
        self.env = {key: os.environ[key] for key in ("HOME", "PATH", "TMPDIR", "TART_HOME", "USER", "LANG", "SYSTEMROOT")
                    if key in os.environ}

    def start(self, *args: str, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL):
        # A session of its own keeps Ctrl-C in the terminal away from the clean-up commands.
        return subprocess.Popen([*self.command, *args], stdin=stdin, stdout=stdout, stderr=stderr, env=self.env,
                                start_new_session=os.name != "nt")

    def call(self, *args: str, data: bytes | None = None, log=None, timeout: float = 120,
             cleanup: bool = False) -> tuple[int | None, bytes]:
        """(exit code, output). The exit code is None after a timeout or a stop."""
        with tempfile.TemporaryFile() as given, tempfile.TemporaryFile() as captured:
            if data is not None:
                given.write(data)
                given.seek(0)
            process = self.start(*args, stdin=subprocess.DEVNULL if data is None else given, stdout=log or captured,
                                 stderr=log or subprocess.STDOUT)
            deadline = time.monotonic() + timeout
            while process.poll() is None:
                if time.monotonic() > deadline or (self.stop.is_set() and not cleanup):
                    process.kill()
                    process.wait()
                    return None, b""
                time.sleep(0.05)
            captured.seek(0)
            return process.returncode, captured.read()

    def must(self, what: str, *args: str, **options) -> bytes:
        code, text = self.call(*args, **options)
        if code != 0:
            reason = "stopped" if self.stop.is_set() else "timed out" if code is None else f"exit {code}"
            raise Failed(f"{what}: {reason} {text.decode(errors='replace').strip()[-400:]}".rstrip())
        return text

    def machines(self) -> list[dict]:
        text = self.must("list virtual machines", "list", "--source", "local", "--format", "json", cleanup=True)
        return json.loads(text)


def delete_clone(tart: Tart, name: str, runner) -> str | None:
    """Stop and delete one clone. Returns the problem when it is still there."""
    tart.call("stop", name, cleanup=True, timeout=60)
    if runner is not None:
        try:
            runner.wait(30)
        except subprocess.TimeoutExpired:
            runner.kill()
            runner.wait()
    tart.call("delete", name, cleanup=True, timeout=120)
    try:
        left = any(machine["Name"] == name for machine in tart.machines())
    except (Failed, ValueError, KeyError) as error:
        return f"cannot tell whether {name} was deleted ({error}); check with `tart list`"
    return f"{name} was not deleted; run `tart delete {name}`" if left else None


def cell_arguments(request: dict, version: str, nonce: str) -> list[str]:
    package = request["package_version"]
    return ["--place", place.LOCAL_VM, "--clone-nonce", nonce, "--scope", request["scope"], "--registry", "public-test",
            "--os", "macos", "--version", version, "--package-version", package,
            "--product-version", package.split("-test.")[0], "--work", f"{GUEST_FOLDER}/matrix-work",
            "--npm-cache", f"{GUEST_FOLDER}/npm-cache", "--receipt", f"{GUEST_FOLDER}/receipt.json"]


def run_cell(tart: Tart, request: dict, version: str, archive: Path, output: Path) -> dict:
    """One cell in one fresh clone. The result names every problem; the clone is always deleted."""
    nonce = secrets.token_hex(32)
    name = f"{place.CLONE_PREFIX}{version}-{nonce[:8]}"
    folder = output / f"receipt-macos-{version}"
    folder.mkdir()
    result = {"version": version, "clone": name, "passed": False, "problems": []}
    runner = None
    with (folder / "run.log").open("wb") as log:
        try:
            tart.must("clone the base image", "clone", request["base_image"], name, timeout=900)
            # Default network, no --dir, no clipboard: the clone shares no folder with the host.
            runner = tart.start("run", "--no-graphics", "--no-audio", "--no-clipboard", name, stdout=log, stderr=log)
            deadline = time.monotonic() + request["boot_timeout"]
            while tart.call("exec", name, "/usr/bin/true", timeout=20)[0] != 0:
                if tart.stop.is_set() or runner.poll() is not None or time.monotonic() > deadline:
                    raise Failed("the clone did not start or its guest agent does not answer")
                time.sleep(request["boot_poll"])
            guest = ("exec", "-i", name, *GUEST_ENV, "/bin/sh", "-c")
            digest = hashlib.sha256()
            with archive.open("rb") as commit:
                while part := commit.read(PART_BYTES):
                    digest.update(part)
                    tart.must("copy the commit into the clone", *guest, ADD_PART, "sh", GUEST_FOLDER, data=part, timeout=300)
            tart.must("unpack the commit in the clone", *guest, UNPACK, "sh", GUEST_FOLDER, digest.hexdigest(), timeout=900)
            marker = {"schema_version": 1, "nonce": nonce, "clone": name, "commit": request["commit"], "os": "macos",
                      "version": version, "package_version": request["package_version"]}
            tart.must("write the clone marker", *guest, WRITE_MARKER, "sh", GUEST_FOLDER,
                      data=json.dumps(marker).encode())
            code, _ = tart.call("exec", name, *GUEST_ENV, "/bin/sh", "-c", RUN_CELL, "sh", GUEST_FOLDER,
                                *cell_arguments(request, version, nonce), log=log, timeout=request["cell_timeout"])
            if tart.stop.is_set():
                raise Failed("stopped")
            # A failed cell also leaves a receipt, and that one must be kept.
            data = tart.must("copy the receipt out", "exec", name, "/bin/cat", f"{GUEST_FOLDER}/receipt.json")
            (folder / f"receipt-macos-{version}.json").write_bytes(data)
            verdict = json.loads(data).get("verdict")
            if code != 0 or verdict != "pass":
                raise Failed(f"the cell ended with {code}, verdict {verdict}")
            result["passed"] = True
        except (Failed, OSError, ValueError, AttributeError) as error:
            result["problems"].append(str(error))
        finally:
            problem = delete_clone(tart, name, runner)
            if problem:
                result["passed"] = False
                result["problems"].append(problem)
    return result


def check_host(tart: Tart, request: dict, parallel: int) -> None:
    machines = tart.machines()
    names = [machine["Name"] for machine in machines]
    if request["base_image"] not in names:
        raise Failed(f"no local Tart image {request['base_image']}; this script downloads none")
    left = [name for name in names if name.startswith(place.CLONE_PREFIX)]
    if left:
        raise Failed("clones of another or an interrupted run exist: " + ", ".join(left)
                     + "; delete them with `tart delete <name>` when no run is active")
    if any(machine["Name"] == request["base_image"] and machine.get("Running") for machine in machines):
        raise Failed("the base image is running; stop it first")
    running = sum(bool(machine.get("Running")) for machine in machines)
    if running + parallel > MAX_RUNNING:
        raise Failed(f"{running} virtual machines already run; at most {MAX_RUNNING} may run at once")


def run_cells(tart: Tart, request: dict, archive: Path, output: Path, parallel: int = 1) -> list[dict]:
    check_host(tart, request, parallel)

    def one(version: str) -> dict:
        if tart.stop.is_set():
            return {"version": version, "clone": None, "passed": False, "problems": ["not started: stopped"]}
        return run_cell(tart, request, version, archive, output)

    with ThreadPoolExecutor(max_workers=parallel) as pool:
        futures = [pool.submit(one, version) for version in request["cells"]]
        while wait(futures, timeout=0.5).not_done:
            pass  # the short wait lets the main thread handle Ctrl-C
        return [future.result() for future in futures]


def cells(value: str, scope: str) -> list[str]:
    versions = [part.strip() for part in value.split(",") if part.strip()]
    if not versions or len(set(versions)) != len(versions):
        raise argparse.ArgumentTypeError("--cells needs different old versions")
    for version in versions:
        matrix.runs_for(scope, "macos", version, "public-test")
    return versions


def parse(argv=None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--commit", required=True, help="full commit of the GitHub run (its head commit)")
    parser.add_argument("--package-version", required=True, help="published candidate; must hold the npm test tag")
    parser.add_argument("--cells", required=True, help="comma list of old versions")
    parser.add_argument("--scope", choices=[scope for scope in matrix.SCOPES if scope != "pr"], default="test-release")
    parser.add_argument("--base-image", required=True)
    parser.add_argument("--output", type=Path, required=True, help="folder that does not exist yet")
    parser.add_argument("--parallel", type=int, choices=range(1, MAX_RUNNING + 1), default=1)
    args = parser.parse_args(argv)
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        parser.error("--commit needs the full 40-digit commit")
    if not PACKAGE.fullmatch(args.package_version):
        parser.error("--package-version needs X.Y.Z or X.Y.Z-test.N")
    if not IMAGE.fullmatch(args.base_image) or args.base_image.startswith(place.CLONE_PREFIX):
        parser.error("--base-image is not a base image name")
    if args.output.exists():
        parser.error("--output must not exist yet")
    try:
        args.cells = cells(args.cells, args.scope)
    except (ValueError, argparse.ArgumentTypeError) as error:
        parser.error(str(error))
    return args


def main(argv=None) -> int:
    args = parse(argv)
    if (sys.platform, platform.machine()) != ("darwin", "arm64"):
        raise SystemExit("local_vm.py runs only on a Mac with Apple silicon")
    if os.environ.get("GITHUB_ACTIONS"):
        raise SystemExit("local_vm.py never runs in GitHub Actions")
    problem = place.settings_problem(place.load_settings())
    if problem:
        raise SystemExit(problem)
    program = shutil.which("tart")
    if not program:
        raise SystemExit("tart is not installed")
    if shutil.disk_usage(Path.home()).free < MIN_HOST_FREE_GIB * 1024 ** 3:
        raise SystemExit(f"less than {MIN_HOST_FREE_GIB} GiB free on this Mac")
    stop = threading.Event()
    for name in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(name, lambda *_: stop.set())
    request = {"commit": args.commit, "package_version": args.package_version, "cells": args.cells, "scope": args.scope,
               "base_image": args.base_image, "boot_timeout": 300, "boot_poll": 2, "cell_timeout": 240 * 60}
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as temporary:
        archive = Path(temporary) / "commit.tar"
        made = subprocess.run(["git", "-C", str(ROOT), "archive", "--format=tar", "-o", str(archive), args.commit],
                              check=False)
        if made.returncode != 0:
            raise SystemExit(f"commit {args.commit} is not here; run `git fetch origin {args.commit}`")
        try:
            results = run_cells(Tart([program], stop), request, archive, args.output, args.parallel)
        except Failed as error:
            raise SystemExit(str(error)) from error
    summary = {"schema_version": 1, **{key: request[key] for key in ("commit", "package_version", "scope", "base_image")},
               "cells": results}
    (args.output / "local-run.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    for result in results:
        print(f"macos {result['version']}: {'pass' if result['passed'] else 'FAIL'} {'; '.join(result['problems'])}".rstrip())
    return 0 if all(result["passed"] for result in results) else 1


if __name__ == "__main__":
    sys.exit(main())
