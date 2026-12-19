#!/usr/bin/env python3
"""Fail when `hive update` reads or validates local state before the handoff (contract U1).

The installed (old) program only downloads the newest program, swaps it in and hands off.
Before that point local state must never stop the update, because the program that can
repair the state is the one not yet downloaded. This check reads the part of
`update_activation::run` before the first `update_flow_with_projection_channel(` call, the
part of that flow before `installer.install(` (OV170-103 A1, without the "already current"
branch that installs nothing), plus the local helpers they call, and fails when:

1. it references a `crate::` path that the allow-list below does not name, or
2. it or one of its helpers uses a state reader that validates (forbidden list), or
3. a helper whose failure must not block returns a `Result` again, or
4. the flow reads the saved user hosts or refreshes them before the install.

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
FLOW = "update_flow_with_projection_channel"
INSTALL = "installer.install("
# The branch for a program that is already current installs nothing; its reads run in the
# program that will keep running, so they are outside the pre-install region.
CURRENT_BRANCH = "if target <= *owner.package_version()"
# Saved-state calls the flow may make only after the install (OV170-103 A1).
FLOW_FORBIDDEN = (
    "authenticated_hosts",
    "refresh_and_validate",
    "bootstrap_and_validate",
    "select_bootstrap_hosts",
)
FLOW_HELPERS = ("write_prompt", "projection_scope_message")

ALLOWED_CRATE_PATHS = {
    "crate::user_install::resolve_user_root_path": "finds the user root folder; reads no state",
}
# Local helpers called before the handoff, checked for forbidden readers.
HELPERS = ("resume_direct_replacement", "selected_language", "pre_handoff_notice")
# Helpers whose failure must never stop the update: they return no Result.
NON_BLOCKING = {
    "resume_direct_replacement": "()",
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


def without_block(text: str, start: str) -> str:
    """`text` without the `start { ... }` block, when it has one."""
    index = text.find(start)
    if index < 0:
        return text
    depth = 0
    for position in range(text.index("{", index), len(text)):
        depth += {"{": 1, "}": -1}.get(text[position], 0)
        if depth == 0:
            return text[:index] + text[position + 1:]
    raise ValueError(f"{start} has no end")


def pre_install(text: str) -> tuple[str, list[str]]:
    _, flow = function(text, FLOW)
    if INSTALL not in flow:
        return "", [f"{FLOW} no longer calls {INSTALL}"]
    return without_block(flow.split(INSTALL, 1)[0], CURRENT_BRANCH), []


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
    flow, missing = pre_install(text)
    problems.extend(missing)
    for path in sorted(set(re.findall(r"crate::[A-Za-z0-9_:]+", flow))):
        problems.append(f"pre-install flow references {path}, which is not on the allow-list")
    for token in FLOW_FORBIDDEN:
        if re.search(r"\b" + token + r"\s*\(", flow):
            problems.append(f"{FLOW} calls {token} before the install")
    bodies[f"{FLOW} (before install)"] = flow
    for helper in FLOW_HELPERS:
        bodies[helper] = function(text, helper)[1]
    for helper in HELPERS:
        signature, body = function(text, helper)
        bodies[helper] = body
        expected = NON_BLOCKING.get(helper)
        returns = re.search(r"->\s*(.+?)\s*$", signature.strip())
        actual = returns.group(1) if returns else "()"
        if expected and actual != expected:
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
