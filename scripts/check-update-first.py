#!/usr/bin/env python3
"""Fail when `hive update` reads or validates local state before the handoff (contract U1).

The installed (old) program only downloads the newest program, swaps it in and hands off.
Before that point local state must never stop the update, because the program that can
repair the state is the one not yet downloaded. This check reads the part of
`update_activation::run` before the first `update_flow_with_projection_channel(` call, the
part of that flow before `installer.install(` (OV170-103 A1, without the "already current"
branch that installs nothing), plus every function of `update_activation.rs` and its
submodules that those parts reach through plain, `super::` or `<submodule>::` calls
(OV170-224 item 5; method calls and other crates' functions are not followed), and fails when:

1. it, or a reached helper outside a non-blocking helper, references a `crate::` path that the
   allow-list below does not name (the pre-install flow itself may reference none), or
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

ALLOWED_CRATE_PATHS = {
    "crate::user_install::resolve_user_root_path": "finds the user root folder; reads no state",
    "crate::emit_action_result": "prints the result; reads no state",
    "crate::console::stderr": "writes output; reads no state",
    "crate::human_output::guidance": "prints guidance lines; reads no state",
    "crate::display_options::quiet": "reads the in-process quiet flag",
    "crate::migration::pointer_sentence": "formats a sentence from a given value",
    "crate::update_help::fallback": "a fixed help address",
    "crate::user_install::pending_host::lines": "formats skipped-host lines from a given value; reads no state",
    "crate::update_help::help_url_here": "builds a help address from the code and platform",
    "crate::update_help::trusted_help_url": "checks the shape of a help address",
}
# Local helpers called before the handoff that must exist; every reached helper is checked.
HELPERS = ("resume_direct_replacement", "selected_language", "pre_handoff_notice")
# Helpers whose failure must never stop the update: they return no Result. Their own reads
# (the direct replacement record, the saved interface language) cannot block, so the
# `crate::` allow-list does not apply below them; the forbidden readers still do.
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


def module_functions(root: Path) -> dict[tuple[str | None, str], list[str]]:
    """Bodies of the non-test functions in `update_activation.rs` (module None) and each of its
    submodule files (module = file stem), keyed by (module, name)."""
    found: dict[tuple[str | None, str], list[str]] = {}
    folder = root / SOURCE.with_suffix("")
    for path in [root / SOURCE, *sorted(folder.glob("*.rs"))]:
        text = re.split(r"#\[cfg\(test\)\]\s*mod tests\s*\{", path.read_text(encoding="utf-8"))[0]
        module = None if path == root / SOURCE else path.stem
        for match in re.finditer(r"\bfn\s+([a-z_][a-z0-9_]*)\b", text):
            try:
                body = function(text[match.start():], match.group(1))[1]
            except ValueError:
                continue
            found.setdefault((module, match.group(1)), []).append(body)
    return found


CALL = re.compile(r"(?<![.\w])(?:([a-z_][a-z0-9_]*)::)?([a-z_][a-z0-9_]*)\s*\(")


def reached(functions: dict[tuple[str | None, str], list[str]], roots: list[str],
            stop: set[str]) -> dict[tuple[str | None, str], list[str]]:
    """Every local function the root bodies reach, not entering names in `stop`."""
    submodules = {module for module, _ in functions if module}
    seen: dict[tuple[str | None, str], list[str]] = {}
    queue: list[tuple[str | None, str]] = [(None, body) for body in roots]
    while queue:
        here, body = queue.pop()
        for prefix, name in CALL.findall(body):
            if not prefix:
                key = (here, name)
            elif prefix == "super":
                key = (None, name)
            elif prefix in submodules:
                key = (prefix, name)
            else:
                continue
            if key not in functions or key in seen or key == (None, "run") or name in stop:
                continue
            seen[key] = functions[key]
            queue.extend((key[0], found) for found in functions[key])
    return seen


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
    functions = module_functions(root)
    blocking = reached(functions, [region, flow], set(NON_BLOCKING))
    for (module, name), found in sorted(blocking.items(), key=str):
        for path in sorted({path for body in found for path in re.findall(r"crate::[A-Za-z0-9_:]+", body)}):
            if path not in ALLOWED_CRATE_PATHS:
                problems.append(f"{module or 'update_activation'}::{name}, reached before the handoff, "
                                f"references {path}, which is not on the allow-list")
    for (module, name), found in reached(functions, [region, flow], set()).items():
        bodies[f"{module or 'update_activation'}::{name}"] = "\n".join(found)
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
