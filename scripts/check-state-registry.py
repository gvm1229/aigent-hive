#!/usr/bin/env python3
"""Fail when a `.hive/` path constant in product code is missing from the state registry.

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
    print(json.dumps({
        "status": "invalid" if missing or unversioned else "valid",
        "missing_schema": unversioned,
        "entries": len(entries),
        "constants": len(found),
        "unregistered": missing,
    }, ensure_ascii=False))
    return 1 if missing or unversioned else 0


if __name__ == "__main__":
    sys.exit(main())
