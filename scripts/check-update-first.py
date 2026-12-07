#!/usr/bin/env python3
"""Fail when `hive update` reads or validates local state before the handoff (contract U1).

The installed (old) program only downloads the newest program, swaps it in and hands off.
Before that point local state must never stop the update, because the program that can
repair the state is the one not yet downloaded. This check reads the part of
`update_activation::run` before the first `update_flow_with_projection_channel(` call, plus
the local helpers it calls, and fails when:

1. it references a `crate::` path that the allow-list below does not name, or
2. it or one of its helpers uses a state reader that validates (forbidden list), or
3. a helper whose failure must not block returns a `Result` again.

Allowed paths are listed with the reason they are safe.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = Path("crates/hive-cli/src/update_activation.rs")
HANDOFF = "update_flow_with_projection_channel("

ALLOWED_CRATE_PATHS = {
    "crate::user_install::resolve_user_root_path": "finds the user root folder; reads no state",
    "crate::user_setup::resume_pending_update":
        "finishes an approved interrupted setup; damaged progress is quarantined and any failure "
        "is reported without blocking (moving it after the handoff is remaining OV170-088 work)",
}
# Local helpers called before the handoff, checked for forbidden readers.
HELPERS = ("resume_direct_replacement", "selected_language", "pre_handoff_notice")
# Helpers whose failure must never stop the update: they return no Result.
NON_BLOCKING = {
    "resume_direct_replacement": "Option<crate::ActionResult>",
    "selected_language": "Language",
}
FORBIDDEN = (
    "ProgressStore",
    "progress_store",
    "load_operational_config",
    "parse_and_validate_installed_config",
    "host_state",
    "install_transactions",
    "project_upgrade",
)


def function(text: str, name: str) -> tuple[str, str]:
    match = re.search(r"\bfn\s+" + name + r"\b([^{]*)\{", text)
    if not match:
        raise ValueError(f"function {name} is missing from {SOURCE}")
    depth = 0
    for index in range(match.end() - 1, len(text)):
        depth += {"{": 1, "}": -1}.get(text[index], 0)
        if depth == 0:
            return match.group(1), text[match.end():index]
    raise ValueError(f"function {name} has no end")


def check(root: Path) -> list[str]:
    text = (root / SOURCE).read_text(encoding="utf-8")
    _, run = function(text, "run")
    if HANDOFF not in run:
        return [f"update_activation::run no longer calls {HANDOFF}"]
    region = run.split(HANDOFF, 1)[0]
    problems = []
    for path in sorted(set(re.findall(r"crate::[A-Za-z0-9_:]+", region))):
        if path not in ALLOWED_CRATE_PATHS:
            problems.append(f"pre-handoff code references {path}, which is not on the allow-list")
    bodies = {"run (before handoff)": region}
    for helper in HELPERS:
        signature, body = function(text, helper)
        bodies[helper] = body
        expected = NON_BLOCKING.get(helper)
        if expected and not re.search(r"->\s*" + re.escape(expected) + r"\s*$", signature.strip()):
            problems.append(f"{helper} must return {expected} so a failure cannot stop the update")
    for name, body in bodies.items():
        for token in FORBIDDEN:
            if token in body:
                problems.append(f"{name} uses {token} before the handoff")
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    problems = check(args.root)
    print(json.dumps({"status": "invalid" if problems else "valid",
                      "allowed": ALLOWED_CRATE_PATHS, "problems": problems}, ensure_ascii=False))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
