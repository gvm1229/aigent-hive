#!/usr/bin/env python3
"""Upgrade contract U3 and U7: old-format samples and handoff forms are complete and never deleted.

- `tests/fixtures/schema-corpus/inventory.json` lists every user data kind and every
  `schema_version` it ever had. Each version needs a sample folder with at least one file.
- `REQUIRED_SAMPLES` and `REQUIRED_HANDOFF_FORMS` only grow: removing a sample folder, a version
  or a form file fails even when the inventory is edited to match.
- The handoff forms cover every public stable release before 0.17.0 exactly once.
- Every versioned user-data entry of `STATE_REGISTRY` (schema `Field` or `PerRecord`) is the
  `registry` path of exactly one kind or one `pending` item, and every such path is registered.

The Rust test `upgrade::schema_corpus` reads every sample with the program's own readers, and
`upgrade::handoff_forms` parses every form.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CORPUS = ROOT / "tests/fixtures/schema-corpus"
FORMS = ROOT / "tests/fixtures/handoff-forms"
REGISTRY = ROOT / "crates/hive-core/src/state_registry.rs"
VERSIONED_USER_ENTRY = re.compile(r'\buser\(\s*"([^"]+)",\s*(?:Field|PerRecord)\s*,')

# Append only. A new schema_version adds a pair; a pair is never removed (U3).
REQUIRED_SAMPLES = {
    ("user-setup", 1),
    ("user-setup", 2),
    ("user-setup", 3),
    ("user-feature-answers", 1),
    ("user-feature-answers", 3),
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
    ("project-harness", 1),
    ("project-setup-answers", 1),
    ("project-setup-answers", 2),
    ("capability-resolution", 1),
    ("project-active-skills", 1),
    ("approved-skills", 0),
    ("role-seeds", 0),
    ("knowledge-scope", 1),
    ("approved-hooks", 1),
    ("skill-providers", 1),
    ("project-overrides", 1),
    ("rag-trust", 1),
    ("custom-subagent-profile", 1),
    ("custom-subagent-ownership", 1),
    ("graphify-code-consent", 1),
    ("rule-coexistence", 1),
    ("knowledge-graph-export", 1),
    ("knowledge-optimize-draft", 1),
    ("knowledge-optimize-schedule", 1),
    ("knowledge-optimize-deprecated", 1),
    ("hades-registry", 1),
    ("host-settings", 1),
    ("host-memory", 1),
    ("claude-statusline-record", 1),
    ("claude-browser-deny-record", 1),
    ("team-role", 1),
    ("run-handoff", 1),
    ("user-install-backup", 2),
    ("user-install-backup", 3),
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


def versioned_user_entries() -> list[str]:
    """Paths of the `STATE_REGISTRY` user-data entries that declare a schema version."""
    text = REGISTRY.read_text(encoding="utf-8")
    start = text.index("pub const STATE_REGISTRY")
    return VERSIONED_USER_ENTRY.findall(text[start:text.index("\n];", start)])


def check_registry(inventory: dict) -> list[str]:
    """Each versioned user-data entry is a kind or a pending item, once, and nothing stale."""
    failures: list[str] = []
    try:
        registered = versioned_user_entries()
    except (OSError, ValueError) as error:
        return [f"state_registry.rs is unreadable: {error}"]
    if not registered:
        return ["no versioned user-data entry found in STATE_REGISTRY"]
    claimed: list[str] = [kind["registry"] for kind in inventory.get("kinds", []) if kind.get("registry")]
    claimed += [item.get("registry", "") for item in inventory.get("pending", [])]
    for path in sorted({path for path in claimed if claimed.count(path) > 1}):
        failures.append(f"{path}: listed more than once in inventory.json")
    for path in registered:
        if path not in claimed:
            failures.append(f"{path}: versioned user data in STATE_REGISTRY needs a corpus kind or a pending item")
    for path in claimed:
        if path and path not in registered:
            failures.append(f"{path}: not a versioned user-data entry of STATE_REGISTRY")
    return failures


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
        if not pending.get("registry") or not pending.get("reason"):
            failures.append(f"pending item needs a registry path and a reason: {pending}")
    failures.extend(check_registry(inventory))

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
