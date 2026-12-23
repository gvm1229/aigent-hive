#!/usr/bin/env python3
"""Stateful Codex and Claude CLI fixture for the update matrix (OV170-224).

The program name picks the host (`codex`, `claude`, or `codex.py`/`claude.py` behind a Windows
`.cmd` launcher). Like the real CLIs, each keeps the plugin version it read from Hive's
marketplace copy when the plugin was last added, installed or updated; a refresh that never
re-adds the plugin keeps reporting the older version. The state sits next to
`HIVE_TEST_HOST_LOG` as `<log>.<host>.state`, the same place as the Antigravity stand-in.

`HIVE_TEST_CODEX_LISTING` picks how Codex lists plugins (OV170-260): `full-hangs` never answers
the listing of every marketplace, `old-arguments` rejects `--marketplace` and `unreadable`
answers the listing of Hive's marketplace with text that is no JSON. `HIVE_TEST_HOST_CALLS`
names a file that gets one line per call.
"""

from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path

MANIFEST = {"codex": ".codex-plugin/plugin.json", "claude": ".claude-plugin/plugin.json"}
FULL_LISTING = "plugin list --json"
NARROW_LISTING = f"{FULL_LISTING} --marketplace aigent-hive"
VERSION = {"codex": "codex-cli 0.145.0", "claude": "2.1.0 (Claude Code)"}


def read_state(path: Path) -> dict:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {"marketplace": False, "plugin": False}


def plugin_version(state: dict, host: str) -> str | None:
    root = state.get("marketplace_root")
    if not root:
        return None
    manifest = Path(root) / "plugins/aigent-hive" / MANIFEST[host]
    try:
        return json.loads(manifest.read_text(encoding="utf-8")).get("version")
    except (OSError, ValueError):
        return None


def main() -> int:
    host = Path(sys.argv[0]).stem
    if host not in MANIFEST:
        print(f"unknown host stand-in name: {host}", file=sys.stderr)
        return 2
    arguments = sys.argv[1:]
    if arguments == ["--version"]:
        print(VERSION[host])
        return 0
    state_path = Path(f"{os.environ['HIVE_TEST_HOST_LOG']}.{host}.state")
    state = read_state(state_path)
    command = " ".join(arguments)
    if calls := os.environ.get("HIVE_TEST_HOST_CALLS"):
        with open(calls, "a", encoding="utf-8") as log:
            log.write(f"{host} {command}\n")
    listing = os.environ.get("HIVE_TEST_CODEX_LISTING") if host == "codex" else None
    if host == "codex" and command == NARROW_LISTING:
        if listing == "old-arguments":
            print("error: unexpected argument '--marketplace' found\n\n"
                  "Usage: codex plugin list --json", file=sys.stderr)
            return 2
        if listing == "unreadable":
            print("loading plugins")
            return 0
        command = FULL_LISTING
    elif command == FULL_LISTING and listing == "full-hangs":
        time.sleep(600)

    if command.startswith("plugin marketplace add "):
        state["marketplace"] = True
        state["marketplace_root"] = str(Path(arguments[3]).resolve())
    elif command.startswith("plugin marketplace remove"):
        state["marketplace"] = False
    elif command in {"plugin add aigent-hive@aigent-hive --json",
                     "plugin install aigent-hive@aigent-hive --scope user",
                     "plugin update aigent-hive@aigent-hive --scope user"}:
        state["plugin"] = True
        state["version"] = plugin_version(state, host)
    elif command.startswith(("plugin remove ", "plugin uninstall ")):
        state["plugin"] = False
    state_path.write_text(json.dumps(state, sort_keys=True), encoding="utf-8")

    marketplace = state.get("marketplace_root", "")
    if command == "plugin marketplace list --json":
        if host == "codex":
            entries = [{"name": "aigent-hive", "root": marketplace}] if state["marketplace"] else []
            print(json.dumps({"marketplaces": entries}))
        else:
            entries = ([{"name": "aigent-hive", "source": "directory", "path": marketplace}]
                       if state["marketplace"] else [])
            print(json.dumps(entries))
    elif command == FULL_LISTING:
        if host == "codex":
            installed = [{
                "pluginId": "aigent-hive@aigent-hive",
                "version": state.get("version"),
                "enabled": True,
                "source": {"path": str(Path(marketplace) / "plugins/aigent-hive")},
                "marketplaceSource": {"source": marketplace},
            }] if state["plugin"] else []
            print(json.dumps({"installed": installed, "available": []}))
        else:
            entries = ([{"id": "aigent-hive@aigent-hive", "version": state.get("version"), "enabled": True,
                         "scope": "user"}] if state["plugin"] else [])
            print(json.dumps(entries))
    else:
        print("{}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
