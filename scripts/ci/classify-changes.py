#!/usr/bin/env python3
"""Choose the CI jobs of a change set for .github/workflows/ci.yml, and its related tests.

A pull request runs only the fast checks. Every push, every pull request into `main` and a
pull request with the label `full-ci` run everything (OV170-301). The workflow uses these
outputs and decides nothing itself:

- scope: "documentation" when every changed path is human documentation that no build
  reads; otherwise "product".
- platform: "full" when a product path can change what the Windows jobs build or run;
  "skip" only when every product path is on the Linux-only list.
- selection: "all" or "quick".
- quick: "true" when the fast checks replace the complete run. compile: "true" when they
  also compile the Rust workspace.
- documentation: the modules of the documentation lane that the fast checks run, "" for none.
- monitor: "true" when a pull request changes the usage monitor, whose Linux check then runs too.
- conformance, windows, macos, rust, unit: the job matrix of each test job, [] when it is left out.
- rust_packages, unit_packages: the Cargo package arguments of the two Rust jobs.
- copier, smoke, transfer: "true" or "false".

An error in this decision runs everything.

The worker of a task runs the related tests itself: `scripts/test-lanes.py --related` uses
select(). tests/conformance/test-links.json links each test module, Rust package and special
job to the paths it reads. The table of the base commit counts too, so a change cannot drop a
link and skip the test in one step. A test module without a link entry always runs.
"""
from __future__ import annotations

import argparse
import fnmatch
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LINKS = "tests/conformance/test-links.json"
TIMES = "tests/conformance/lane-times.json"

# The Rust workspace compiles these paths, besides compiled_markdown().
COMPILE_INPUTS = ("crates/*", "harness/*", "schemas/*", "tests/fixtures/*", "vendor/*", "Cargo.toml", "Cargo.lock",
                  "rust-toolchain.toml", ".cargo/*",
                  "docs/research/overhaul/OVX-002-inputs.json")

# A pull request that changes one of these runs the real Linux check of the usage monitor.
MONITOR_PATHS = ("crates/hive-cli/src/usage_monitor*", "tests/fixtures/interactive-cli/unix-monitor-ci.py")
DOCUMENTATION_MODULES = "tests.conformance.documentation."

# Markdown under these roots is compiled into the binary or read by builds and tests.
PRODUCT_MARKDOWN_ROOTS = ("harness/", "crates/", "vendor/", "tests/fixtures/", "schemas/", "packaging/")

# Python conformance modules and helpers that the Windows and macOS jobs run.
PLATFORM_TEST_MODULES = frozenset({
    "tests/conformance/release/test_update_migration.py",
    "tests/conformance/integration/test_project_sync.py",
    "tests/conformance/integration/test_project_lifecycle.py",
    "tests/conformance/release/test_historical_project_bases.py",
    "tests/conformance/contracts/test_setup.py",
    "tests/conformance/contracts/test_sync_upstream.py",
    "tests/conformance/contracts/test_setup_console_interrupt.py",
    "tests/conformance/contracts/test_setup_connection_loss.py",
    "tests/conformance/contracts/test_windows_update_console.py",
    "tests/conformance/contracts/test_legacy_bridge_transport.py",
    "tests/conformance/contracts/test_update_interaction.py",
    "tests/conformance/contracts/test_upgrade_contract.py",
    "tests/conformance/contracts/test_static_contracts.py",
    # Only the macOS job runs it.
    "tests/conformance/release/test_skill_delivery_acceptance.py",
    # Imported by test_upgrade_contract for its fake Codex host.
    "tests/conformance/integration/test_real_old_install.py",
})

# Scripts that the Windows or macOS jobs run or import.
PLATFORM_SCRIPTS = frozenset({
    "scripts/mac-local-checks.py",
    "scripts/qualify-interactive-cli.py",
    "scripts/qualify-knowledge-transfer.py",
    "scripts/qualify-project-predecessors.py",
    "scripts/qualify-skill-delivery-public-test.py",
    "scripts/sync-upstream.py",
    "scripts/test-artifacts.py",
    "scripts/test-lanes.py",
    "scripts/test_artifacts.py",
    "scripts/test_artifacts_checks.py",
    # Run by test_upgrade_contract in the Windows and macOS jobs (OV170-224 item 7).
    "scripts/check-schema-corpus.py",
    "scripts/check-state-registry.py",
    "scripts/check-update-first.py",
    "scripts/check-volatile-identity.py",
    "scripts/update-matrix/stale_state.py",
    "scripts/update-matrix/structure.py",
})

# Scripts that only Linux jobs, release workflows or local tools use.
LINUX_ONLY_SCRIPT_PATTERNS = (
    "scripts/accept-*.py",
    "scripts/benchmark-*.py",
    "scripts/branch-name.py",
    "scripts/branch-policy.py",
    "scripts/build-*.py",
    "scripts/check-*.py",
    "scripts/compare-*.py",
    "scripts/compile-legacy-update-images.py",
    "scripts/computed_state.py",
    "scripts/dev-check.py",
    "scripts/evaluate-*.py",
    "scripts/extract-release-bundle.py",
    "scripts/generate-*.py",
    "scripts/human-documentation-style-allowlist.json",
    "scripts/make-*.py",
    "scripts/measure-*.py",
    "scripts/model_table*.py",
    "scripts/package-npm.mjs",
    "scripts/plan-ready.py",
    "scripts/plan_state.py",
    "scripts/prepare-release-integrity.py",
    "scripts/publish-*.py",
    "scripts/qualify-*.py",
    "scripts/sync-notice.py",
    "scripts/sync-role-models.py",
    "scripts/update-matrix/*",
)

LINUX_ONLY_PREFIXES = (".agents/", "docs/", "website/", "LICENSES/")
LINUX_ONLY_FILES = frozenset({"REUSE.toml", "LICENSE", ".gitignore", "tests/validate_scaffold.py",
                              "tests/conformance/lanes.toml", TIMES, LINKS})

# These paths decide how every test runs, so related tests alone do not prove a change to one of them.
RUN_EVERYTHING = (
    ".github/*", "scripts/ci/*", "scripts/mac-local-checks.py", "scripts/test-lanes.py", "scripts/test-artifacts.py",
    "scripts/test_artifacts.py", "scripts/test_artifacts_checks.py", "scripts/__init__.py",
    "tests/__init__.py", "tests/conformance/__init__.py", "tests/conformance/*/__init__.py",
    "tests/conformance/support/*", "requirements-conformance.txt",
    "Cargo.toml", "Cargo.lock", "crates/*/Cargo.toml", "crates/*/build.rs", "rust-toolchain.toml",
    ".cargo/*", ".config/*", "vendor/*", ".gitattributes",
)

# The complete job matrices. test_ci_pipeline.py proves that they hold every test exactly once.
# A free GitHub account runs 20 jobs at once, 5 of them on macOS.
FULL_CONFORMANCE = [
    {"name": f"{lane} · {shard}/{total}", "select": f"--lane {lane}", "shard": f"{shard}/{total}",
     "jobs": jobs, "build": True, "terminals": lane == "integration" and shard == 1}
    for lane, total, jobs in (("documentation", 1, 1), ("security", 1, 4), ("contract", 4, 4),
                              ("integration", 2, 4), ("release", 1, 1))
    for shard in range(1, total + 1)
]
# The modules of the "Conformance (Windows)" job. They also stand in PLATFORM_TEST_MODULES.
WINDOWS_MODULES = (
    "tests.conformance.integration.test_project_sync",
    "tests.conformance.integration.test_project_lifecycle",
    "tests.conformance.release.test_historical_project_bases",
    "tests.conformance.contracts.test_setup",
    "tests.conformance.contracts.test_sync_upstream",
    "tests.conformance.contracts.test_upgrade_contract",
    "tests.conformance.contracts.test_static_contracts",
    # These need a Windows console: Linux skips the first four (OV170-291).
    "tests.conformance.contracts.test_setup_console_interrupt",
    "tests.conformance.contracts.test_setup_connection_loss",
    "tests.conformance.contracts.test_windows_update_console",
    "tests.conformance.contracts.test_legacy_bridge_transport",
    "tests.conformance.contracts.test_update_interaction",
    # Linux skips the checks of the PowerShell installer (OV170-362).
    "tests.conformance.release.test_update_migration",
)
# The steps of scripts/mac-local-checks.py that each macOS job runs. `shard` divides only the Rust
# unit tests. The steps `update-bridge` and `workspace-folders` repeat a part of `unit-tests`.
# Three jobs: with the two macOS builds of a candidate they fill the five places (OV170-443).
MACOS_CHECKS = [
    {"checks": "clippy build-cli contracts", "shard": "1/1"},
    {"checks": "unit-tests", "shard": "1/2"},
    {"checks": "unit-tests", "shard": "2/2"},
]
# The packages of the Windows unit test job.
UNIT_PACKAGES = ("hive-core", "hive-render", "hive-update", "hive-cli")
# A link to every file or to one of these whole folders selects its test, but it does not prove
# that the table knows which other tests use a new file there.
WHOLE = re.compile(r"\*(?:\.md)?|(?:crates|crates/[\w-]+(?:/src)?|harness|schemas|scripts|tests|tests/conformance"
                   r"|tests/conformance/\w+|tests/fixtures)/\*")
SPECIAL_JOBS = ("terminals", "copier", "smoke", "transfer")
WINDOWS_SHARDS = 2

INCLUDE = re.compile(r'include_(?:str|bytes)!\(\s*"([^"]+\.md)"\s*\)')


def compiled_markdown(root: Path = ROOT) -> frozenset[str]:
    """Markdown paths that a crate embeds with a literal include_str!/include_bytes!."""
    found = set()
    for source in (root / "crates").rglob("*.rs"):
        text = source.read_text(encoding="utf-8", errors="replace")
        for literal in INCLUDE.findall(text):
            target = (source.parent / literal).resolve()
            try:
                found.add(target.relative_to(root.resolve()).as_posix())
            except ValueError:
                continue
    return frozenset(found)


def is_documentation(path: str, compiled: frozenset[str]) -> bool:
    if path.startswith("docs/") and path.endswith(".html"):
        return True
    if not path.endswith(".md"):
        return False
    return not path.startswith(PRODUCT_MARKDOWN_ROOTS) and path not in compiled


def is_linux_only(path: str, compiled: frozenset[str]) -> bool:
    if path in compiled:
        return False
    if path in LINUX_ONLY_FILES or path.startswith(LINUX_ONLY_PREFIXES):
        return True
    if path.startswith(".github/") and path != ".github/workflows/ci.yml":
        return True
    if path.startswith("scripts/"):
        if path in PLATFORM_SCRIPTS:
            return False
        return any(fnmatch.fnmatchcase(path, pattern) for pattern in LINUX_ONLY_SCRIPT_PATTERNS)
    if path.startswith("tests/conformance/"):
        name = path.rsplit("/", 1)[-1]
        return (path not in PLATFORM_TEST_MODULES
                and not path.startswith("tests/conformance/support/")
                and name != "__init__.py")
    return False


def classify(event: str, paths: list[str], compiled: frozenset[str]) -> dict:
    """Return scope, platform and the reason for each decision."""
    if event != "pull_request":
        return {"scope": "product", "platform": "full", "reason": f"{event} event runs every lane"}
    if not paths:
        return {"scope": "product", "platform": "full", "reason": "no changed paths found"}
    product = [path for path in paths if not is_documentation(path, compiled)]
    if not product:
        return {"scope": "documentation", "platform": "skip",
                "reason": f"{len(paths)} documentation-only paths"}
    platform = [path for path in product if not is_linux_only(path, compiled)]
    if platform:
        return {"scope": "product", "platform": "full",
                "reason": f"platform-relevant path: {platform[0]} ({len(platform)} of {len(product)} product paths)"}
    return {"scope": "product", "platform": "skip",
            "reason": f"all {len(product)} product paths are Linux-only, first: {product[0]}"}


def shards(total: int) -> list[str]:
    return [f"{index}/{total}" for index in range(1, total + 1)]


def full_plan() -> dict:
    """Every job with every test. These jobs contain the fast checks."""
    return {
        "selection": "all", "quick": False, "compile": False, "documentation": "", "monitor": False,
        "conformance": FULL_CONFORMANCE,
        "windows": [{"shard": shard, "modules": " ".join(WINDOWS_MODULES)} for shard in shards(WINDOWS_SHARDS)],
        "macos": MACOS_CHECKS,
        "rust": shards(2), "rust_packages": "--workspace",
        "unit": shards(3), "unit_packages": cargo_packages(UNIT_PACKAGES),
        "copier": True, "smoke": True, "transfer": True,
    }


def quick_plan(paths: list[str], compiled: frozenset[str], base: str = "") -> dict:
    """Only the fast checks; the full run after the merge runs the tests."""
    chosen = select(paths, read_tables(base), read_inventory())["modules"]
    return {
        "selection": "quick", "quick": True,
        "compile": any(matches(path, COMPILE_INPUTS) or path in compiled for path in paths),
        "documentation": " ".join(name for name in chosen if name.startswith(DOCUMENTATION_MODULES)),
        "monitor": any(matches(path, MONITOR_PATHS) for path in paths),
        "conformance": [], "windows": [], "macos": [], "rust": [], "rust_packages": "", "unit": [], "unit_packages": "",
        "copier": False, "smoke": False, "transfer": False,
    }


def cargo_packages(names) -> str:
    return " ".join(f"-p {name}" for name in names)


def matches(path: str, patterns) -> bool:
    return any(fnmatch.fnmatchcase(path, pattern) for pattern in patterns)


def module_name(path: str) -> str | None:
    """The test module that a file under tests/conformance/ defines."""
    if re.fullmatch(r"tests/conformance/(?:\w+/)+test_\w+\.py", path):
        return path.removesuffix(".py").replace("/", ".")
    return None


def related(paths: list[str], table: dict) -> tuple[dict[str, set], str | None]:
    """Return the modules, packages and jobs related to the paths, and the first path that can
    change more tests than the table knows."""
    found: dict[str, set] = {"modules": set(), "packages": set(), "jobs": set()}
    unproven = None
    for path in paths:
        known = matches(path, table["no_linked_module"])
        own = module_name(path)
        if own:
            found["modules"].add(own)
            known = True
        for kind in found:
            for name, patterns in table[kind].items():
                if matches(path, patterns):
                    found[kind].add(name)
                    # A link to every path, or to a whole package, does not prove that the table
                    # knows which other tests use a new file.
                    known = known or matches(path, [each for each in patterns if not WHOLE.fullmatch(each)])
        if not known or matches(path, RUN_EVERYTHING):
            unproven = unproven or path
    return found, unproven


def select(paths: list[str], tables: list[dict], inventory: list[str]) -> dict:
    """Return the tests related to the paths. `everything` names a path that needs a full run."""
    chosen: dict[str, set] = {"modules": set(), "packages": set(), "jobs": set()}
    everything = None
    for table in tables:
        found, unproven = related(paths, table)
        everything = everything or unproven
        for kind in chosen:
            chosen[kind] |= found[kind]
    current = tables[0]
    chosen["modules"] |= set(inventory) - set(current["modules"])
    modules = [name for name in inventory if name in chosen["modules"]]
    return {
        "modules": modules,
        # A module that no table knows yet may start the CLI: build it.
        "cli": [name for name in modules if name in current["cli_modules"] or name not in current["modules"]],
        "packages": [name for name in current["packages"] if name in chosen["packages"]],
        "jobs": [name for name in SPECIAL_JOBS if name in chosen["jobs"]],
        "everything": everything,
    }


def read_inventory() -> list[str]:
    folder = ROOT / "tests" / "conformance"
    return sorted(filter(None, (module_name(path.relative_to(ROOT).as_posix())
                                for path in folder.rglob("test_*.py"))))


def read_tables(base: str) -> list[dict]:
    """The link table of this commit, then the one of the base commit when it has one."""
    tables = [json.loads((ROOT / LINKS).read_text(encoding="utf-8"))]
    if base:
        old = subprocess.run(["git", "show", f"{base}:{LINKS}"], cwd=ROOT, check=False, capture_output=True)
        if old.returncode == 0:
            tables.append(json.loads(old.stdout.decode("utf-8")))
    return tables


def decide(event: str, base_ref: str, paths: list[str], full: bool = False, base: str = "") -> dict:
    """Return every output of the classification."""
    compiled = compiled_markdown()
    decision = classify(event, paths, compiled)
    if event != "pull_request" or not paths:
        return {**decision, **full_plan(), "why": decision["reason"]}
    if base_ref == "main" or full:
        why = "a pull request into `main` runs everything" if base_ref == "main" else "the label `full-ci` asks for it"
        return {**decision, "scope": "product", "platform": "full", **full_plan(), "why": why}
    return {**decision, **quick_plan(paths, compiled, base), "why": "fast checks only; the worker runs the related tests"}


def changed_paths(base: str, head: str) -> list[str]:
    output = subprocess.run(["git", "-c", "core.quotePath=off", "diff", "--name-only", "--no-renames", base, head],
                            cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout
    return [line for line in output.splitlines() if line]


OUTPUTS = ("scope", "platform", "selection", "quick", "compile", "documentation", "monitor", "conformance", "windows", "macos", "rust",
           "rust_packages",
           "unit", "unit_packages", "copier", "smoke", "transfer")


def render(value) -> str:
    return value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--event", required=True)
    parser.add_argument("--base", default="")
    parser.add_argument("--base-ref", default="", help="branch that the pull request merges into")
    parser.add_argument("--full", choices=("true", "false"), default="false",
                        help="true when the pull request has the label that asks for a full run")
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--paths-from", type=Path, help="read changed paths from a file instead of git")
    parser.add_argument("--github-output", type=Path)
    parser.add_argument("--summary", type=Path)
    args = parser.parse_args(argv)

    try:
        if args.paths_from:
            paths = [line.strip() for line in args.paths_from.read_text(encoding="utf-8").splitlines() if line.strip()]
        elif args.event == "pull_request" and args.base:
            paths = changed_paths(args.base, args.head)
        else:
            paths = []
        result = decide(args.event, args.base_ref, paths, args.full == "true", args.base)
    except Exception as error:  # noqa: BLE001 - any error in the decision runs everything
        reason = f"the classification failed, so everything runs: {type(error).__name__}: {error}"
        print(f"::warning::{reason}".replace("\n", " "))
        result = {"scope": "product", "platform": "full", **full_plan(), "reason": reason, "why": reason}
    lines = [f"{name}={render(result[name])}" for name in OUTPUTS]
    print("\n".join(lines + [f"reason: {result['reason']}", f"tests: {result['why']}"]))
    if args.github_output:
        with args.github_output.open("a", encoding="utf-8") as stream:
            stream.write("\n".join(lines) + "\n")
    if args.summary:
        with args.summary.open("a", encoding="utf-8") as stream:
            stream.write(f"### Change classification\n\n- scope: `{result['scope']}`\n"
                         f"- Windows lanes: `{result['platform']}`\n- reason: {result['reason']}\n"
                         f"- tests: `{result['selection']}`, {result['why']}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
