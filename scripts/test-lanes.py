#!/usr/bin/env python3
"""Run the complete, named Python conformance inventory."""

from __future__ import annotations

import argparse
import importlib.util
import json
import math
import os
import platform
import re
import subprocess
import sys
import tempfile
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
from typing import Any, Sequence


ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "tests" / "conformance" / "lanes.toml"
TEST_ROOT = ROOT / "tests" / "conformance"
# Seconds per module, measured in CI. They only balance the work; a stale or missing value
# never changes which tests run.
TIMES = TEST_ROOT / "lane-times.json"
UNLISTED_SECONDS = 5.0
# A module above this time runs as several parallel pieces of about this length.
PIECE_SECONDS = 20.0
UNITTEST_SHARD = ROOT / "scripts" / "ci" / "unittest-shard.py"
# The run report keeps this many of the slowest tests of each lane (OV170-288).
SLOWEST_TESTS = 30
CLASSIFIER = ROOT / "scripts" / "ci" / "classify-changes.py"
RELATED_JOBS = 4
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from scripts import isolated_home
from scripts.test_artifacts import ArtifactError, Run


class LaneError(RuntimeError):
    """Raised when the executable conformance inventory is inconsistent."""


def load_manifest() -> dict[str, dict[str, Any]]:
    try:
        parsed = tomllib.loads(MANIFEST.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as error:
        raise LaneError(f"cannot read conformance lane manifest: {error}") from error
    lanes = parsed.get("lanes")
    if not isinstance(lanes, dict) or not lanes:
        raise LaneError("conformance lane manifest must define at least one lane")
    return lanes


def expected_modules() -> set[str]:
    return {
        "tests.conformance."
        + ".".join(path.relative_to(TEST_ROOT).with_suffix("").parts)
        for path in TEST_ROOT.rglob("test_*.py")
        if path.is_file()
    }


def validate_manifest(lanes: dict[str, dict[str, Any]]) -> None:
    claimed: list[str] = []
    for name, lane in lanes.items():
        if not isinstance(lane, dict):
            raise LaneError(f"lane '{name}' must be a table")
        for field in ("owner", "contract", "release_gate", "modules"):
            if field not in lane:
                raise LaneError(f"lane '{name}' is missing '{field}'")
        modules = lane["modules"]
        if not isinstance(modules, list) or not modules or not all(
            isinstance(module, str) for module in modules
        ):
            raise LaneError(f"lane '{name}' must contain one or more module names")
        serial = lane.get("serial", [])
        if not isinstance(serial, list) or not set(serial) <= set(modules):
            raise LaneError(f"lane '{name}' may only list its own modules in 'serial'")
        claimed.extend(modules)
    duplicate = sorted({module for module in claimed if claimed.count(module) > 1})
    if duplicate:
        raise LaneError("modules assigned to multiple lanes: " + ", ".join(duplicate))
    expected = expected_modules()
    actual = set(claimed)
    missing = sorted(expected - actual)
    unknown = sorted(actual - expected)
    if missing or unknown:
        details: list[str] = []
        if missing:
            details.append("unassigned: " + ", ".join(missing))
        if unknown:
            details.append("missing files: " + ", ".join(unknown))
        raise LaneError("; ".join(details))


def load_times(platform: str = os.name) -> dict[str, float]:
    try:
        tables = json.loads(TIMES.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise LaneError(f"cannot read module times: {error}") from error
    return {**tables["linux"], **(tables["windows"] if platform == "nt" else {})}


def parse_shard(value: str) -> tuple[int, int]:
    match = re.fullmatch(r"(\d+)/(\d+)", value)
    if not match or not 1 <= int(match[1]) <= int(match[2]):
        raise argparse.ArgumentTypeError("shard must look like K/N with 1 <= K <= N")
    return int(match[1]), int(match[2])


def split_modules(modules: Sequence[str], total: int, times: dict[str, float]) -> list[list[str]]:
    """Give each module, longest first, to the shard with the least work so far."""
    loads = [0.0] * total
    owner: dict[str, int] = {}
    for module in sorted(modules, key=lambda name: (-times.get(name, UNLISTED_SECONDS), name)):
        shard = loads.index(min(loads))
        loads[shard] += times.get(module, UNLISTED_SECONDS)
        owner[module] = shard
    return [[module for module in modules if owner[module] == shard] for shard in range(total)]


def check_shards(lanes: dict[str, dict[str, Any]], total: int) -> None:
    """Prove that the shards of every lane hold each module of that lane exactly once."""
    for platform in ("posix", "nt"):
        times = load_times(platform)
        for name, lane in lanes.items():
            for count in range(1, total + 1):
                held = [module for shard in split_modules(lane["modules"], count, times) for module in shard]
                if sorted(held) != sorted(lane["modules"]):
                    raise LaneError(f"lane '{name}' split in {count} does not hold every module once")


def module_pieces(module: str, times: dict[str, float]) -> list[tuple[str, list[str], float]]:
    """Return (label, command, expected seconds) for each process that runs this module."""
    seconds = times.get(module, UNLISTED_SECONDS)
    count = max(1, math.ceil(seconds / PIECE_SECONDS))
    if count == 1:
        return [(module, [sys.executable, "-m", "unittest", "--durations", "0", module, "-v"], seconds)]
    return [
        (
            f"{module} {index}/{count}",
            [sys.executable, str(UNITTEST_SHARD), "--allow-empty", "--shard", f"{index}/{count}", module],
            seconds / count,
        )
        for index in range(1, count + 1)
    ]


def check_piece_counts(module: str, outputs: Sequence[str]) -> None:
    """The pieces of a split module must add up to all of its tests."""
    found = [re.search(r"^shard \d+/\d+: (\d+) of (\d+) tests", text, re.MULTILINE) for text in outputs]
    counts = [(int(match[1]), int(match[2])) for match in found if match]
    totals = {total for _, total in counts}
    if len(counts) != len(outputs) or len(totals) != 1 or sum(count for count, _ in counts) != totals.pop():
        raise LaneError(f"the parallel pieces of {module} did not run every test exactly once: {counts}")


def test_seconds(text: str) -> list[tuple[float, str]]:
    """Return (seconds, test id) for each line of the unittest report of test durations."""
    return [(float(seconds), name)
            for seconds, name in re.findall(r"^(\d+\.\d+)s +\S+ \(([\w.]+)\)\s*$", text, re.MULTILINE)]


def run_lane_parallel(
    name: str, lane: dict[str, Any], *, shard: tuple[int, int], jobs: int
) -> dict[str, Any]:
    """Run one shard of a lane in worker processes; every failure is reported at the end."""
    started = time.monotonic()
    times = load_times()
    modules = split_modules(lane["modules"], shard[1], times)[shard[0] - 1]
    print(f"+ lane={name} owner={lane['owner']} release_gate={lane['release_gate']}"
          f" shard={shard[0]}/{shard[1]} modules={len(modules)} of {len(lane['modules'])} jobs={jobs}", flush=True)
    seconds = dict.fromkeys(modules, 0.0)
    outputs: dict[str, list[str]] = {module: [] for module in modules}
    failed: list[str] = []
    problems: list[str] = []
    tests: list[tuple[float, str]] = []

    def run(piece: tuple[str, list[str], float]) -> tuple[str, int, bytes, float]:
        begun = time.monotonic()
        done = subprocess.run(piece[1], cwd=ROOT, check=False, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        return piece[0], done.returncode, done.stdout, time.monotonic() - begun

    serial = set(lane.get("serial", []))
    for group, workers in (([m for m in modules if m not in serial], jobs), ([m for m in modules if m in serial], 1)):
        pieces = sorted((piece for module in group for piece in module_pieces(module, times)),
                        key=lambda piece: -piece[2])
        with ThreadPoolExecutor(max_workers=workers) as pool:
            for future in as_completed([pool.submit(run, piece) for piece in pieces]):
                label, code, output, elapsed = future.result()
                module = label.split(" ")[0]
                seconds[module] += elapsed
                text = output.decode("utf-8", errors="replace")
                outputs[module].append(text)
                tests += test_seconds(text)
                sys.stdout.flush()
                sys.stdout.buffer.write(output)
                sys.stdout.buffer.flush()
                print(f"+ {'passed' if code == 0 else 'FAILED'} {label} elapsed_seconds={elapsed:.2f}", flush=True)
                if code:
                    failed.append(label)
                    problems += re.findall(r"^(?:FAIL|ERROR): .*$", text, re.MULTILINE) or [f"exit code {code}"]
    for module in modules:
        if len(module_pieces(module, times)) > 1:
            try:
                check_piece_counts(module, outputs[module])
            except LaneError as error:
                failed.append(module)
                problems.append(str(error))
    elapsed = time.monotonic() - started
    report = {
        "name": name,
        "owner": lane["owner"],
        "release_gate": lane["release_gate"],
        "status": "failed" if failed else "passed",
        "elapsed_seconds": round(elapsed, 3),
        "shard": f"{shard[0]}/{shard[1]}",
        "jobs": jobs,
        "modules": [{"module": module, "elapsed_seconds": round(value, 3)} for module, value in seconds.items()],
        "slowest_tests": [{"test": test, "elapsed_seconds": value}
                          for value, test in sorted(tests, reverse=True)[:SLOWEST_TESTS]],
    }
    print(f"+ lane={name} shard={shard[0]}/{shard[1]} status={report['status']} elapsed_seconds={elapsed:.2f}")
    print("\n".join(["+ slowest tests:", *(f"  {row['elapsed_seconds']:8.3f}s {row['test']}"
                                           for row in report["slowest_tests"])]), flush=True)
    if failed:
        print("\n".join(["+ failures:", *(f"  {line.strip()}" for line in problems)]), flush=True)
        failure = LaneError(f"lane '{name}' failed in: " + ", ".join(failed))
        failure.report = report
        raise failure
    return report


def run_lane(name: str, lane: dict[str, Any], *, module_timings: bool) -> dict[str, Any]:
    started = time.monotonic()
    print(f"+ lane={name} owner={lane['owner']} release_gate={lane['release_gate']}")
    timings: list[dict[str, object]] = []
    groups = [[module] for module in lane["modules"]] if module_timings else [lane["modules"]]
    for modules in groups:
        module_started = time.monotonic()
        command = [sys.executable, "-m", "unittest", *modules, "-v"]
        try:
            subprocess.run(command, cwd=ROOT, check=True)
        except subprocess.CalledProcessError as error:
            failure = LaneError(f"lane '{name}' failed with exit code {error.returncode}")
            # Keep the failed lane in the run report, so a later pass can be marked flaky.
            failure.report = {
                "name": name,
                "owner": lane["owner"],
                "release_gate": lane["release_gate"],
                "status": "failed",
                "elapsed_seconds": round(time.monotonic() - started, 3),
                "modules": timings,
            }
            raise failure from error
        if module_timings:
            timings.append(
                {
                    "module": modules[0],
                    "elapsed_seconds": round(time.monotonic() - module_started, 3),
                }
            )
    elapsed = time.monotonic() - started
    print(f"+ lane={name} elapsed_seconds={elapsed:.2f}")
    return {
        "name": name,
        "owner": lane["owner"],
        "release_gate": lane["release_gate"],
        "status": "passed",
        "elapsed_seconds": round(elapsed, 3),
        "modules": timings,
    }


def changed_paths(reference: str) -> list[str]:
    completed = subprocess.run(
        ["git", "diff", "--name-only", reference, "--"],
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )
    if completed.returncode:
        raise LaneError(completed.stderr.strip() or f"cannot compare changed paths with {reference}")
    return [line.strip().replace("\\", "/") for line in completed.stdout.splitlines() if line.strip()]


def lanes_for_paths(paths: Sequence[str], available: Sequence[str]) -> list[str]:
    selected: set[str] = set()
    all_lanes = list(available)
    for path in paths:
        if path.startswith("tests/conformance/"):
            part = path.split("/", 3)[2]
            mapped = "contract" if part == "contracts" else part
            if mapped in all_lanes:
                selected.add(mapped)
                continue
        if path.endswith((".md", ".md.jinja")) or path.startswith("docs/"):
            selected.add("documentation")
        elif path.startswith(("crates/hive-update/", "harness/release/", "npm/")) or path.startswith(
            ("scripts/package-", "scripts/check-release", ".github/workflows/release")
        ):
            selected.update({"release", "security"})
        elif path.startswith(("crates/hive-wiki/", "schemas/knowledge-")):
            selected.update({"contract", "integration", "security"})
        elif path.startswith(("crates/", "harness/", "schemas/", "tests/fixtures/")):
            selected.update({"contract", "integration", "security"})
        elif path.startswith(("scripts/", ".github/", "Cargo.", "requirements-")):
            return all_lanes
        else:
            return all_lanes
    return [name for name in all_lanes if name in selected] or all_lanes


def git(*arguments: str) -> str:
    done = subprocess.run(["git", "-c", "core.quotePath=off", *arguments], cwd=ROOT, check=False,
                          capture_output=True, encoding="utf-8")
    if done.returncode:
        raise LaneError(done.stderr.strip() or f"git {arguments[0]} failed")
    return done.stdout


def related_tests(base: str) -> dict[str, Any]:
    """Select the tests of the change since `base`, uncommitted and new files included."""
    spec = importlib.util.spec_from_file_location("classify_changes", CLASSIFIER)
    classifier = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(classifier)
    start = git("merge-base", base, "HEAD").strip()
    changed = git("diff", "--name-only", "--no-renames", start, "--") + git("ls-files", "--others", "--exclude-standard")
    paths = sorted(set(changed.splitlines()))
    if not paths:
        raise LaneError(f"no changed paths since {base}")
    chosen = classifier.select(paths, classifier.read_tables(start), classifier.read_inventory())
    touched = {path.split("/")[1] for path in paths if path.startswith("crates/")}
    decision = classifier.classify("pull_request", paths, classifier.compiled_markdown())
    return {**chosen, "paths": paths, "crates": [name for name in chosen["packages"] if name in touched],
            "windows": decision["platform"] == "full"}


def prepare_related(chosen: dict[str, Any]) -> list[str]:
    """Build the CLI for the modules that start it, then test the changed crates. Return the failures."""
    if chosen["cli"]:
        build = ["cargo", "build", "--bin", "hive", "--all-features", "--locked"]
        print("+ " + " ".join(build), flush=True)
        if subprocess.run(build, cwd=ROOT, check=False).returncode:
            raise LaneError("the build of hive failed, so no related test ran")
        target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
        os.environ["HIVE_BIN"] = str((ROOT / target / "debug" / ("hive.exe" if os.name == "nt" else "hive")).resolve())
    if not chosen["crates"]:
        return []
    packages = [part for name in chosen["crates"] for part in ("-p", name)]
    command = ["cargo", "test", *packages, "--all-targets", "--all-features", "--locked", "--no-fail-fast"]
    print("+ " + " ".join(command), flush=True)
    code = subprocess.run(command, cwd=ROOT, check=False, stdin=subprocess.DEVNULL).returncode
    return ["Rust tests of " + ", ".join(chosen["crates"])] if code else []


def related_summary(chosen: dict[str, Any], failures: Sequence[str]) -> str:
    """The lines that a worker copies into its report."""
    left = [f"Rust package {name}: uses a changed file or crate" for name in chosen["packages"]
            if name not in chosen["crates"]]
    left += [f"CI job {name}: runs only on GitHub" for name in chosen["jobs"]]
    if chosen["windows"] and os.name != "nt":
        left.append("Windows: the change can behave differently there")
    if chosen["everything"]:
        left.append(f"every other test: `{chosen['everything']}` can change them; add the label full-ci to the pull request")
    return "\n".join([
        f"related: {'FAIL' if failures else 'PASS'} on {platform.system()} {platform.release()}",
        f"  ran: {len(chosen['modules'])} Python modules; Rust tests of {', '.join(chosen['crates']) or 'no crate'}",
        *(f"  failed: {failure}" for failure in failures),
        *(f"  not run: {line}" for line in left),
        "  Every test that did not run here is unverified until the full run of develop."])


def parser() -> argparse.ArgumentParser:
    command = argparse.ArgumentParser(description=__doc__)
    group = command.add_mutually_exclusive_group(required=True)
    group.add_argument("--all", action="store_true", help="run every conformance lane")
    group.add_argument("--lane", choices=(), help="run one named conformance lane")
    group.add_argument("--modules", nargs="+", metavar="MODULE", help="run only these modules of the inventory")
    group.add_argument("--related", action="store_true",
                       help="run the tests related to the change since --base, and the Rust tests of changed crates")
    group.add_argument("--check-shards", type=int, metavar="N",
                       help="prove that 1 to N shards of each lane hold every module exactly once")
    group.add_argument("--list", action="store_true", help="list the validated lane inventory")
    command.add_argument("--base", default="origin/develop", help="with --related, the Git ref to compare with")
    command.add_argument("--changed-from", help="with --all, run only lanes affected since this Git ref")
    command.add_argument("--shard", type=parse_shard, metavar="K/N",
                         help="run shard K of N; each module is in exactly one shard")
    command.add_argument("--jobs", type=int, nargs="?", const=0, metavar="N",
                         help="run modules in N parallel processes (without N, or with only --shard: one per CPU)")
    command.add_argument("--timing-json", type=Path, help="write lane and module timing evidence")
    command.add_argument(
        "--keep-evidence",
        action="store_true",
        help="write run report under tests/results/runs/ instead of tests/work/runs/",
    )
    return command


def main(arguments: Sequence[str] | None = None) -> int:
    lanes = load_manifest()
    command = parser()
    command._option_string_actions["--lane"].choices = tuple(lanes)
    parsed = command.parse_args(arguments)
    report_run: Run | None = None
    reports: list[dict[str, Any]] = []
    exit_code = 2
    related: dict[str, Any] | None = None
    failures: list[str] = []
    watch: isolated_home.Watch | None = None
    disposable: tempfile.TemporaryDirectory[str] | None = None
    original = dict(os.environ)
    try:
        validate_manifest(lanes)
        if parsed.list:
            for name, lane in lanes.items():
                print(f"{name}: {len(lane['modules'])} modules; owner={lane['owner']}")
            return 0
        if parsed.check_shards is not None:
            if parsed.check_shards < 1:
                raise LaneError("--check-shards needs a positive number")
            check_shards(lanes, parsed.check_shards)
            print(f"shards: PASS {len(lanes)} lanes, 1 to {parsed.check_shards} shards, every module exactly once")
            return 0
        if parsed.jobs is not None and parsed.jobs < 0:
            raise LaneError("--jobs needs a positive number")
        # No test inherits the real user folder, and a change there fails the run (OV170-323).
        watch = isolated_home.Watch()
        disposable = tempfile.TemporaryDirectory(prefix="hive-test-home-", ignore_cleanup_errors=True)
        isolated_home.enter(Path(disposable.name))
        if parsed.related:
            if parsed.shard:
                raise LaneError("--related runs all related tests; drop --shard")
            related = related_tests(parsed.base)
            print(f"+ related: {len(related['paths'])} changed paths, {len(related['modules'])} modules, "
                  f"crates: {', '.join(related['crates']) or 'none'}", flush=True)
            failures = ["the preparation did not finish"]
            failures = prepare_related(related)
            if not related["modules"]:
                exit_code = 2 if failures else 0
                return exit_code
            parsed.modules = related["modules"]
            parsed.jobs = RELATED_JOBS if parsed.jobs is None else parsed.jobs
        if parsed.modules:
            unknown = sorted(set(parsed.modules) - expected_modules())
            if unknown or len(set(parsed.modules)) != len(parsed.modules):
                raise LaneError("--modules needs different modules of the inventory: " + ", ".join(unknown))
            lanes = {"selected": {
                "owner": "selected", "release_gate": False, "modules": parsed.modules,
                "serial": [m for lane in lanes.values() for m in lane.get("serial", []) if m in parsed.modules],
            }}
        if parsed.changed_from and not parsed.all:
            raise LaneError("--changed-from requires --all")
        names = list(lanes)
        if parsed.changed_from:
            names = lanes_for_paths(changed_paths(parsed.changed_from), names)
            print("+ changed_lanes=" + ",".join(names))
        elif parsed.lane:
            names = [parsed.lane]
        report_run = Run(
            "Python conformance: " + ", ".join(names),
            [sys.executable, str(Path(__file__).resolve()), *(arguments or sys.argv[1:])],
            paths=("target/debug",),
            keep_evidence=parsed.keep_evidence,
        )
        for name in names:
            try:
                if parsed.shard or parsed.jobs is not None:
                    reports.append(run_lane_parallel(name, lanes[name], shard=parsed.shard or (1, 1),
                                                     jobs=parsed.jobs or os.cpu_count() or 1))
                else:
                    reports.append(run_lane(name, lanes[name], module_timings=parsed.timing_json is not None))
            except LaneError as error:
                if getattr(error, "report", None):
                    reports.append(error.report)
                raise
        if parsed.timing_json:
            rendered = json.dumps(
                {"schema_version": 1, "lanes": reports}, ensure_ascii=False, indent=2
            ) + "\n"
            parsed.timing_json.parent.mkdir(parents=True, exist_ok=True)
            parsed.timing_json.write_text(rendered, encoding="utf-8")
            if parsed.timing_json.resolve().is_relative_to(ROOT):
                report_run.archive_json(parsed.timing_json, name="lane-timings.json")
            else:
                report_run.data["timing_record_limit"] = "external timing file remains outside source evidence"
        exit_code = 2 if failures else 0
    except (ArtifactError, LaneError, isolated_home.IsolationError) as error:
        failures.append(str(error))
        print(f"test-lanes: {error}", file=sys.stderr)
    except KeyboardInterrupt:
        exit_code = 130
    finally:
        os.environ.clear()
        os.environ.update(original)
        if disposable is not None:
            disposable.cleanup()
        try:
            if watch is not None:
                watch.verify()
        except isolated_home.IsolationError as error:
            failures.append(str(error))
            exit_code = exit_code or 2
            print(f"test-lanes: {error}", file=sys.stderr)
        if report_run is not None:
            report_run.data["lanes"] = reports
            report_run.finish(
                exit_code,
                status="cancelled" if exit_code == 130 else None,
            )
        if related is not None:
            print(related_summary(related, failures or (["cancelled"] if exit_code else [])), flush=True)
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
