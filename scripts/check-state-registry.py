#!/usr/bin/env python3
"""Fail when a `.hive/` path constant in product code is missing from the state registry,
when an entry declares no cleanup rule or a removal rule that no cleanup target runs, or
when an installer staging name has no cleanup target.

Upgrade contract U4 (OV170-088): every Hive state file is classified once, as user data or
derived state, in crates/hive-core/src/state_registry.rs. This check reads the registry
entries and every `const NAME: &str = ".hive/..."` declaration under crates/, and reports
each constant that no entry covers. The longest entry decides, as in the Rust `classify`.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REGISTRY = Path("crates/hive-core/src/state_registry.rs")
ENTRY = re.compile(r'\b(user|derived)\(\s*"([^"]+)"')
USER_ENTRY = re.compile(r'\buser\(\s*"([^"]+)"\s*,\s*([A-Za-z_][A-Za-z0-9_:]*)?')
SCHEMAS = {"Field", "PerRecord", "Unversioned"}
CONSTANT = re.compile(r'const\s+([A-Z][A-Z0-9_]*)\s*:\s*&(?:\'static\s+)?str\s*=\s*"(\.hive/[^"]*)"')
# Self-cleanup: every entry declares when Hive removes it, and every staging name the installers
# create outside `.hive/` has a cleanup target. `Orphaned` is removed by the Hades sweep once the
# record it was built from is gone (a project card whose collection left the catalog).
CLEANUP_ARG = re.compile(r'\b(?:user|derived)\(\s*"([^"]+)"\s*,\s*\w+\s*,\s*([A-Za-z]+(?:\(\d+\))?)\s*,')
CLEANUP_RULE = re.compile(r"Keep|OnSuccess|StaleUnlocked|RetainDays\(\d+\)|Orphaned")
HIVE_TARGET = re.compile(
    r'\btarget\(\s*Base::HiveRoot\s*,\s*"([^"]*)"\s*,\s*"[^"]*"\s*,\s*([A-Za-z]+(?:\(\d+\))?)\s*,'
)
TARGET = re.compile(r'\btarget\(\s*Base::\w+\s*,\s*(?:"[^"]*"|[A-Z_]+)\s*,\s*"([^"]*)"')
INSTALLERS = (Path("scripts/install.ps1"), Path("scripts/install.cmd"), Path("scripts/install.sh"))
STAGED = re.compile(
    r"""['"](\.?[A-Za-z][A-Za-z0-9.-]*-)['"]\s*\+\s*\[Guid\]|%TEMP%\\([A-Za-z][A-Za-z0-9-]*-)%RANDOM%"""
    r"""|mktemp (?:-d )?"[^"]*/(\.?[A-Za-z][A-Za-z0-9-]*\.)XXXXXX"""
)


def registry_entries(root: Path) -> list[tuple[str, str]]:
    text = (root / REGISTRY).read_text(encoding="utf-8")
    body = text.split("pub const STATE_REGISTRY", 1)[1].split("];", 1)[0]
    return [(path, kind) for kind, path in ENTRY.findall(body)]


def missing_schema(root: Path) -> list[str]:
    """User-data entries that declare no schema (upgrade contract U3)."""
    text = (root / REGISTRY).read_text(encoding="utf-8")
    body = text.split("pub const STATE_REGISTRY", 1)[1].split("];", 1)[0]
    return [
        path for path, schema in USER_ENTRY.findall(body)
        if schema.rsplit("::", 1)[-1] not in SCHEMAS
    ]


def missing_cleanup(root: Path) -> list[str]:
    """Entries whose cleanup rule is missing or unknown (self-cleanup)."""
    text = (root / REGISTRY).read_text(encoding="utf-8")
    body = text.split("pub const STATE_REGISTRY", 1)[1].split("];", 1)[0]
    declared = dict(CLEANUP_ARG.findall(body))
    return [
        path for path, _ in registry_entries(root)
        if not CLEANUP_RULE.fullmatch(declared.get(path, ""))
    ]


def missing_target(root: Path) -> list[str]:
    """Folder entries with an automatic removal rule but no cleanup target the Hades sweep runs."""
    text = (root / REGISTRY).read_text(encoding="utf-8")
    body = text.split("pub const STATE_REGISTRY", 1)[1].split("];", 1)[0]
    targets = text.split("pub const CLEANUP_TARGETS", 1)[-1].split("];", 1)[0]
    swept = {(folder, rule) for folder, rule in HIVE_TARGET.findall(targets)}
    return [
        path for path, rule in CLEANUP_ARG.findall(body)
        if path.endswith("/") and rule != "Keep" and (path.rstrip("/"), rule) not in swept
    ]


def uncovered_staging(root: Path) -> list[dict[str, str]]:
    """Installer staging names that no cleanup target's name prefix covers."""
    text = (root / REGISTRY).read_text(encoding="utf-8")
    body = text.split("pub const CLEANUP_TARGETS", 1)[1].split("];", 1)[0]
    prefixes = [prefix for prefix in TARGET.findall(body) if prefix]
    found = []
    for installer in INSTALLERS:
        source = root / installer
        if not source.is_file():
            continue
        for match in STAGED.finditer(source.read_text(encoding="utf-8")):
            name = match.group(1) or match.group(2) or match.group(3)
            if not any(name.startswith(prefix) for prefix in prefixes):
                found.append({"file": installer.as_posix(), "name": name})
    return found


def covered(path: str, entries: list[tuple[str, str]]) -> bool:
    for entry, _ in entries:
        if path == entry or path == entry.rstrip("/"):
            return True
        if entry.endswith("/") and path.startswith(entry):
            return True
    return False


def constants(root: Path) -> list[dict[str, str]]:
    found = []
    for source in sorted((root / "crates").rglob("*.rs")):
        relative = source.relative_to(root).as_posix()
        if relative == REGISTRY.as_posix():
            continue
        text = source.read_text(encoding="utf-8")
        for match in CONSTANT.finditer(text):
            line = text.count("\n", 0, match.start()) + 1
            found.append({"file": relative, "line": line, "name": match.group(1), "path": match.group(2)})
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    entries = registry_entries(args.root)
    found = constants(args.root)
    missing = [item for item in found if not covered(item["path"], entries)]
    unversioned = missing_schema(args.root)
    no_cleanup = missing_cleanup(args.root)
    no_target = missing_target(args.root)
    staging = uncovered_staging(args.root)
    invalid = bool(missing or unversioned or no_cleanup or no_target or staging)
    print(json.dumps({
        "status": "invalid" if invalid else "valid",
        "missing_schema": unversioned,
        "missing_cleanup": no_cleanup,
        "missing_target": no_target,
        "uncovered_staging": staging,
        "entries": len(entries),
        "constants": len(found),
        "unregistered": missing,
    }, ensure_ascii=False))
    return 1 if invalid else 0


if __name__ == "__main__":
    sys.exit(main())
