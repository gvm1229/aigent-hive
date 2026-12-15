#!/usr/bin/env python3
"""Upgrade contract U3 and U7: old-format samples and handoff forms are complete and never deleted.

- `tests/fixtures/schema-corpus/inventory.json` lists every user data kind and every
  `schema_version` it ever had. Each version needs a sample folder with at least one file.
- `REQUIRED_SAMPLES` and `REQUIRED_HANDOFF_FORMS` only grow: removing a sample folder, a version
  or a form file fails even when the inventory is edited to match.
- The handoff forms cover every public stable release before 0.17.0 exactly once.

The Rust test `upgrade::schema_corpus` reads every sample with the program's own readers, and
`upgrade::handoff_forms` parses every form.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CORPUS = ROOT / "tests/fixtures/schema-corpus"
FORMS = ROOT / "tests/fixtures/handoff-forms"

# Append only. A new schema_version adds a pair; a pair is never removed (U3).
REQUIRED_SAMPLES = {
    ("user-setup", 1),
    ("user-setup", 2),
    ("user-feature-answers", 1),
    ("project-registry", 1),
    ("folder-workspaces", 1),
    ("roster", 0),
    ("roster", 1),
    ("project-settings", 1),
    ("project-lock", 1),
    ("collections", 1),
    ("knowledge-page", 1),
    ("knowledge-claim", 1),
    ("knowledge-claim", 2),
    ("knowledge-claim", 3),
}
# Append only (U7).
REQUIRED_HANDOFF_FORMS = {
    "a-0.8.0-0.9.4.json",
    "b-0.9.5-0.10.1.json",
    "c-0.10.2-0.13.1.json",
    "d-0.14.0-0.16.1.json",
    "e-0.17.0.json",
}
PUBLIC_STABLE_BEFORE_0170 = [
    "0.8.0",
    *[f"0.9.{n}" for n in range(6)],
    *[f"0.10.{n}" for n in range(4)],
    "0.11.0", "0.11.1", "0.12.0", "0.13.0", "0.13.1",
    "0.14.0", "0.14.1", "0.14.2",
    *[f"0.15.{n}" for n in range(4)],
    "0.16.0", "0.16.1",
]
# Forms of 0.17.0 and later parents (OV170-103 handoff protocol number). Append only (U7).
PROTOCOL_PARENTS = ["0.17.0"]


def check() -> tuple[list[str], int]:
    failures: list[str] = []
    checked = 0
    try:
        inventory = json.loads((CORPUS / "inventory.json").read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        return [f"inventory.json is unreadable: {error}"], 0
    if inventory.get("schema_version") != 1:
        failures.append("inventory.json schema_version must be 1")
    listed: set[tuple[str, int]] = set()
    for kind in inventory.get("kinds", []):
        name = kind.get("name")
        versions = kind.get("versions") or []
        if not name or not kind.get("path"):
            failures.append(f"kind without name or path: {kind}")
            continue
        if kind.get("current") not in versions:
            failures.append(f"{name}: current schema_version {kind.get('current')} is not in versions")
        for version in versions:
            listed.add((name, version))
            folder = CORPUS / name / f"v{version}"
            samples = [path for path in folder.glob("*") if path.is_file()] if folder.is_dir() else []
            if not samples:
                failures.append(f"{name} v{version}: no sample in {folder.relative_to(ROOT).as_posix()}")
            checked += len(samples)
    for name, version in sorted(REQUIRED_SAMPLES - listed):
        failures.append(f"{name} v{version}: a sample version was removed (U3 forbids deleting a link)")
    for folder in sorted(path for path in CORPUS.glob("*/v*") if path.is_dir()):
        pair = (folder.parent.name, int(folder.name[1:]) if folder.name[1:].isdigit() else -1)
        if pair not in listed:
            failures.append(f"{folder.relative_to(ROOT).as_posix()}: sample folder missing from inventory.json")
    for pending in inventory.get("pending", []):
        if not pending.get("name") or not pending.get("reason"):
            failures.append(f"pending kind needs a name and a reason: {pending}")

    parents: list[str] = []
    present = {path.name for path in FORMS.glob("*.json")}
    for name in sorted(REQUIRED_HANDOFF_FORMS - present):
        failures.append(f"handoff form {name} was removed (U7)")
    for name in sorted(present):
        try:
            value = json.loads((FORMS / name).read_text(encoding="utf-8"))
        except ValueError as error:
            failures.append(f"handoff form {name} is not JSON: {error}")
            continue
        if value.get("schema_version") != 1 or not value.get("parents"):
            failures.append(f"handoff form {name} needs schema_version 1 and parents")
        parents.extend(value.get("parents", []))
        for form in value.get("forms", []):
            checked += 1
            if not form.get("arguments") or form.get("entry") not in {"user-install", "complete-user-update"}:
                failures.append(f"handoff form {name}: unknown entry or empty arguments: {form}")
    expected = PUBLIC_STABLE_BEFORE_0170 + PROTOCOL_PARENTS
    if sorted(parents) != sorted(expected):
        missing = sorted(set(expected) - set(parents))
        extra = sorted(set(parents) - set(expected))
        failures.append(f"handoff forms must cover every stable before 0.17.0 and each protocol parent once; missing {missing}, extra {extra}")
    return failures, checked


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--output", choices=["text", "json"], default="text")
    arguments = parser.parse_args()
    failures, checked = check()
    if arguments.output == "json":
        print(json.dumps({"schema_version": 1, "checked": checked, "failures": failures}, ensure_ascii=False))
    else:
        for failure in failures:
            print(f"FAIL {failure}")
        print(f"schema corpus: {checked} samples and forms checked, {len(failures)} failures")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
