#!/usr/bin/env python3
"""Classify a CI change set for the risk-matched jobs in .github/workflows/ci.yml.

Outputs two values:

- scope: "documentation" when every changed path is human documentation that no
  build reads; otherwise "product".
- platform: "full" when a product path can change what the Windows jobs
  build or run; "skip" only when every product path is on the Linux-only list.

Unknown paths are platform-relevant. A path must be listed here to skip the
Windows jobs, so a new file never skips them by accident.
"""
from __future__ import annotations

import argparse
import fnmatch
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# Markdown under these roots is compiled into the binary or read by builds and tests.
PRODUCT_MARKDOWN_ROOTS = ("harness/", "crates/", "vendor/", "tests/fixtures/", "schemas/", "packaging/")

# The existing exemption: a change to this file alone runs only the documentation lane.
DOCUMENTATION_ONLY_FILES = frozenset({".github/workflows/ci.yml"})

# Python conformance modules and helpers that the Windows and macOS jobs run.
PLATFORM_TEST_MODULES = frozenset({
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
    # Imported by test_upgrade_contract for its fake Codex host.
    "tests/conformance/integration/test_real_old_install.py",
})

# Scripts that the Windows or macOS jobs run or import.
PLATFORM_SCRIPTS = frozenset({
    "scripts/qualify-interactive-cli.py",
    "scripts/qualify-knowledge-transfer.py",
    "scripts/qualify-project-predecessors.py",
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
    "scripts/dev-check.py",
    "scripts/evaluate-*.py",
    "scripts/extract-release-bundle.py",
    "scripts/generate-*.py",
    "scripts/mac-local-checks.py",
    "scripts/human-documentation-style-allowlist.json",
    "scripts/make-*.py",
    "scripts/measure-*.py",
    "scripts/model_table*.py",
    "scripts/package-npm.mjs",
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
                              "tests/conformance/lanes.toml", "tests/conformance/lane-times.json"})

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
    if path in DOCUMENTATION_ONLY_FILES:
        return True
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
    # Within a product change, the CI workflow itself also changes what the platform jobs run.
    candidates = product + [path for path in paths if path in DOCUMENTATION_ONLY_FILES]
    platform = [path for path in candidates if not is_linux_only(path, compiled)]
    if platform:
        return {"scope": "product", "platform": "full",
                "reason": f"platform-relevant path: {platform[0]} ({len(platform)} of {len(product)} product paths)"}
    return {"scope": "product", "platform": "skip",
            "reason": f"all {len(product)} product paths are Linux-only, first: {product[0]}"}


def changed_paths(base: str, head: str) -> list[str]:
    output = subprocess.run(["git", "diff", "--name-only", "--no-renames", base, head],
                            cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return [line for line in output.splitlines() if line]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--event", required=True)
    parser.add_argument("--base", default="")
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--paths-from", type=Path, help="read changed paths from a file instead of git")
    parser.add_argument("--github-output", type=Path)
    parser.add_argument("--summary", type=Path)
    args = parser.parse_args(argv)

    if args.paths_from:
        paths = [line.strip() for line in args.paths_from.read_text(encoding="utf-8").splitlines() if line.strip()]
    elif args.event == "pull_request" and args.base:
        paths = changed_paths(args.base, args.head)
    else:
        paths = []
    result = classify(args.event, paths, compiled_markdown())
    lines = [f"scope={result['scope']}", f"platform={result['platform']}"]
    print("\n".join(lines + [f"reason: {result['reason']}"]))
    if args.github_output:
        with args.github_output.open("a", encoding="utf-8") as stream:
            stream.write("\n".join(lines) + "\n")
    if args.summary:
        with args.summary.open("a", encoding="utf-8") as stream:
            stream.write(f"### Change classification\n\n- scope: `{result['scope']}`\n"
                         f"- Windows/macOS lanes: `{result['platform']}`\n- reason: {result['reason']}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
