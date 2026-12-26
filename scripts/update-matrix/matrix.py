#!/usr/bin/env python3
"""Plan the OV170-089 update matrix: old stable versions, bundles, tiers, and runs per job.

Pure planning only. A job is one (operating system, old version) pair; inside a job the cell
driver (`run_cell.py`) runs every planned (path, install kind, state) in its own temporary
user root. The design is docs/research/overhaul/OV170-089.md section 5 and the how-to is
docs/architecture/update-matrix.md.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from dataclasses import asdict, dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
FALLBACK = HERE / "stable-versions.json"
TARGET_PRODUCT = "0.17.0"
STABLE = re.compile(r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")
NUMBERED_TEST = re.compile(r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-test\.[1-9][0-9]*$")

SCOPES = ("pr", "nightly", "test-release", "stable-full")
REGISTRIES = ("public-test", "verdaccio")
RUNNERS = {"linux": "ubuntu-24.04", "windows": "windows-latest", "macos": "macos-15"}
PATHS = ("old-update", "agent-replay", "rescue-npx", "npm-first-run")
INSTALLS = ("npm", "direct")
# Host axis (OV170-224). Antigravity is the host of every run; Codex and Claude run only the
# representative cells below, so a full job grows by four runs instead of tripling.
DEFAULT_HOST = "antigravity"
HOSTS = (DEFAULT_HOST, "codex", "claude")
CLEAN = "clean"
STALE_STATES = (
    "tampered-progress",
    "completed-progress",
    "crash-leftovers",
    "host-lock",
    "crlf-checkout",
    "host-removed",
    # OV170-099: a done marker over a development-build ledger left in the old structure.
    "dev-ledger-done",
)
# States the extra hosts run: a clean update and a missing host program. `host-lock` stays
# Antigravity only: Hive detects a held plugin folder only for the Antigravity stage on Windows
# (user_install/pending_host.rs `stage_locked`); Codex and Claude keep their own plugin copies.
HOST_PROBE_STATES = (CLEAN, "host-removed")
# The state an update from the previous numbered test also runs: 0.17.0-test.30 stopped at an
# open host app and no test-to-test cell noticed (OV170-340).
NUMBERED_TEST_STATES = ("host-lock",)
# States after which Hive must leave a pending host refresh record and a later command must
# refresh the host once it is usable again (upgrade-contract U6, pending_host.rs).
PENDING_STATES = ("host-lock", "host-removed")
# Release-gate cells (maintainer decision 2026-12-15, OV170-089): four representative old stables
# on every OS instead of all 25. 0.11.0 is a C parent the Windows bridge cannot prove (silent
# self-finish), 0.13.1 is the proven C parent, 0.10.1 covers B and 0.16.1 covers D. Bundle A is
# left to the rescue guidance. An explicit `--versions` list still runs any old stable.
REPRESENTATIVES = ("0.10.1", "0.11.0", "0.13.1", "0.16.1")
# The PR tier applies the stale-state set and the Codex/Claude cells to the newest stable only
# (OV170-089 5.4).
STALE_PROBE = "0.16.1"
# The language axis (OV170-362). Every run uses English except the cells below: 0.16.1 is the
# first release whose `hive --version` follows the user's language, and a Korean user could not
# update a direct install because the installer accepted only the English sentence.
DEFAULT_LANGUAGE = "en"
OTHER_LANGUAGE = "ko"
# Old updaters accept `--channel` and `--confirm` from 0.9.5 (checked in git tags).
FIRST_CHANNEL_VERSION = (0, 9, 5)


def parse(version: str) -> tuple[int, int, int]:
    match = STABLE.match(version) or NUMBERED_TEST.match(version)
    if not match:
        raise ValueError(f"not a stable or numbered test version: {version}")
    return tuple(int(part) for part in match.groups())  # type: ignore[return-value]


def stable_below(versions: list[str], target: str = TARGET_PRODUCT) -> list[str]:
    """Stable X.Y.Z versions strictly older than the target, oldest first."""
    ceiling = parse(target)
    return sorted({v for v in versions if STABLE.match(v) and parse(v) < ceiling}, key=parse)


def load_fallback() -> list[str]:
    data = json.loads(FALLBACK.read_text(encoding="utf-8"))
    return stable_below(data["versions"])


def load_versions(source: str = "npm", runner=subprocess.run) -> tuple[list[str], str]:
    """The old stable list from npm, or the checked-in fallback when npm is unavailable.

    Returns (versions, origin). An npm list missing a fallback version is an error: npm never
    loses a published version, so that means the wrong registry or package was queried."""
    fallback = load_fallback()
    if source == "fallback":
        return fallback, "fallback"
    npm = "npm.cmd" if os.name == "nt" else "npm"
    try:
        result = runner([npm, "view", "aigent-hive", "versions", "--json",
                         "--registry", "https://registry.npmjs.org"],
                        capture_output=True, text=True, timeout=60, check=False)
    except (OSError, subprocess.TimeoutExpired) as error:
        return fallback, f"fallback (npm unavailable: {error})"
    if result.returncode != 0:
        return fallback, f"fallback (npm exit {result.returncode})"
    versions = stable_below(json.loads(result.stdout))
    missing = sorted(set(fallback) - set(versions), key=parse)
    if missing:
        raise SystemExit(f"npm stable list lacks checked-in versions {missing}; wrong registry?")
    return versions, "npm"


def bundle(version: str) -> str:
    """Updater bundle from OV170-089 section 1; T is a numbered test of the new line."""
    if NUMBERED_TEST.match(version):
        return "T"
    v = parse(version)
    if v <= (0, 9, 4):
        return "A"
    if v <= (0, 10, 1):
        return "B"
    if v <= (0, 13, 1):
        return "C"
    if v < parse(TARGET_PRODUCT):
        return "D"
    raise ValueError(f"{version} is not older than {TARGET_PRODUCT}")


def supports_channel(version: str) -> bool:
    return bundle(version) == "T" or parse(version) >= FIRST_CHANNEL_VERSION


def expected_old_update_block(version: str, state: str) -> str | None:
    """Why the old updater is designed to stop before download, if it is (OV170-089 4)."""
    group = bundle(version)
    if group == "A":
        return "bundle A old updater refuses non-terminal use and has no handoff; rescue required"
    if group == "D" and state == "tampered-progress":
        return "bundle D reads the setup progress record before download; rescue required"
    return None


def old_updater_refused_own_leftovers(state: str, exit_code: int, old_program_kept: bool) -> str | None:
    """Why a frozen old updater stopped on its own interrupted setup, if it did (OV170-089).

    Killing an old release's `setup --apply` can leave state that the old updater itself checks
    before it downloads anything (0.10.1 "installed Hive projection is missing", the 0.13.1 and
    0.16.1 host transition recovery). Released code cannot change, so this is treated like a
    design block: the old bytes must stay and the rescue must pass every check. It applies only
    while the old program is still the installed one; once the candidate was installed, any
    failure belongs to the new release and still fails the cell. The exit number does not
    decide: the 0.13.1 Windows direct updater prints its refusal and exits 0 (run 51522050474,
    maintainer decision 2026-12-24)."""
    del exit_code
    if state == "crash-leftovers" and old_program_kept:
        return ("old updater refused its own interrupted setup before installing the candidate "
                "(released code cannot change); rescue required")
    return None


def old_updater_saw_no_host(state: str, exit_code: int | None, output: str) -> bool:
    """A frozen old updater replaced only the program, since its own killed setup had left no
    install record (OV170-374, run 51975013194 macOS 0.10.1). The new program has not run yet, so
    its first ordinary command must finish the upgrade; every check then applies unchanged."""
    return (state == "crash-leftovers" and exit_code == 0
            and "No authenticated user projection was present" in output)


def provable(path: str, registry: str) -> bool:
    """Old release binaries read https://registry.npmjs.org directly over bundled TLS roots
    (update_discovery.rs REGISTRY_METADATA_URL, ureq + webpki-roots), so a local registry can
    never reach them. Only paths whose package resolution goes through npm can use Verdaccio."""
    return registry == "public-test" or path in {"rescue-npx", "npm-first-run"}


def stale_path(registry: str) -> str:
    return "old-update" if registry == "public-test" else "rescue-npx"


def primary_path(registry: str) -> str:
    return stale_path(registry)


@dataclass(frozen=True)
class Run:
    path: str
    install: str
    state: str
    host: str = DEFAULT_HOST
    language: str = DEFAULT_LANGUAGE

    @property
    def id(self) -> str:
        base = f"{self.path}.{self.install}.{self.state}"
        base = base if self.host == DEFAULT_HOST else f"{base}.{self.host}"
        return base if self.language == DEFAULT_LANGUAGE else f"{base}.{self.language}"


def host_runs(registry: str) -> list[Run]:
    """Representative Codex and Claude cells: one install kind, the stale-state update path."""
    return [Run(stale_path(registry), "npm", state, host) for host in HOSTS[1:] for state in HOST_PROBE_STATES]


def language_runs(version: str) -> list[Run]:
    """Direct installs of a user whose Hive language is not English. The candidate installer is
    downloaded from the public package, so these runs prove the `public-test` registry only."""
    if version == STALE_PROBE:
        paths = ("old-update", "rescue-npx")
    elif bundle(version) == "T":
        paths = ("old-update",)
    else:
        return []
    return [Run(path, "direct", CLEAN, language=OTHER_LANGUAGE) for path in paths]


def full_runs(registry: str, version: str) -> list[Run]:
    paths = ["old-update", "rescue-npx"] if bundle(version) == "T" else ["old-update", "agent-replay", "rescue-npx"]
    runs = [Run(path, install, CLEAN) for path in paths for install in INSTALLS]
    runs.append(Run("npm-first-run", "npm", CLEAN))
    states = NUMBERED_TEST_STATES if bundle(version) == "T" else STALE_STATES
    runs += [Run(stale_path(registry), install, state) for install in INSTALLS for state in states]
    if bundle(version) != "T":
        runs += host_runs(registry)
    if registry == "public-test":
        runs += language_runs(version)
    return runs


def runs_for(scope: str, os_name: str, version: str, registry: str) -> list[Run]:
    if scope not in SCOPES or registry not in REGISTRIES or os_name not in RUNNERS:
        raise ValueError((scope, os_name, registry))
    if scope == "pr":
        if os_name != "linux":
            return []
        runs = []
        if version in REPRESENTATIVES:
            runs.append(Run(primary_path(registry), "npm", CLEAN))
        if version == STALE_PROBE:
            runs += [Run(stale_path(registry), "npm", state) for state in STALE_STATES]
            runs += host_runs(registry)
        return runs
    return full_runs(registry, version)


def jobs(scope: str, registry: str, versions: list[str], previous_test: str | None = None,
         explicit: bool = False) -> list[dict]:
    # Without an explicit `--versions` list only the representatives become jobs.
    selected = list(versions) if explicit else [v for v in versions if v in REPRESENTATIVES]
    if scope == "test-release":
        if not previous_test or not NUMBERED_TEST.match(previous_test):
            raise SystemExit("test-release scope needs --previous-test X.Y.Z-test.N")
        selected.append(previous_test)
    elif previous_test:
        raise SystemExit("--previous-test applies only to the test-release scope")
    result = []
    for os_name, runner in RUNNERS.items():
        for version in selected:
            runs = runs_for(scope, os_name, version, registry)
            if runs:
                result.append({"os": os_name, "runner": runner, "version": version,
                               "bundle": bundle(version), "runs": len(runs)})
    return result


def select(versions: list[str], override: str | None) -> list[str]:
    if not override:
        return versions
    wanted = [part.strip() for part in override.split(",") if part.strip()]
    unknown = [v for v in wanted if v not in versions]
    if unknown:
        raise SystemExit(f"unknown old stable versions: {unknown}")
    return [v for v in versions if v in wanted]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    plan = sub.add_parser("plan", help="GitHub matrix of jobs")
    runs = sub.add_parser("runs", help="runs inside one job")
    for each in (plan, runs):
        each.add_argument("--scope", choices=SCOPES, required=True)
        each.add_argument("--registry", choices=REGISTRIES, required=True)
    plan.add_argument("--versions", help="comma list limiting the old stable versions")
    plan.add_argument("--previous-test")
    plan.add_argument("--version-source", choices=("npm", "fallback"), default="npm")
    plan.add_argument("--github-output", type=Path)
    runs.add_argument("--os", choices=tuple(RUNNERS), required=True)
    runs.add_argument("--version", required=True)
    args = parser.parse_args(argv)
    if args.command == "runs":
        print(json.dumps([{**asdict(run), "id": run.id} for run in
                          runs_for(args.scope, args.os, args.version, args.registry)], indent=2))
        return 0
    versions, origin = load_versions(args.version_source)
    planned = jobs(args.scope, args.registry, select(versions, args.versions), args.previous_test,
                   explicit=bool(args.versions))
    document = {"origin": origin, "old_versions": versions, "include": planned,
                "total_runs": sum(job["runs"] for job in planned)}
    print(json.dumps(document, indent=2))
    if args.github_output:
        with args.github_output.open("a", encoding="utf-8") as output:
            output.write("matrix=" + json.dumps({"include": planned}, separators=(",", ":")) + "\n")
            output.write(f"total_runs={document['total_runs']}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
