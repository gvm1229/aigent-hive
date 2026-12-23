#!/usr/bin/env python3
"""Agent emulation for the update matrix: replay what an old version's update Skill tells an
AI agent to do, in a fixed order, with no model call (OV170-089 5.1 and decision 2).

An agent runs commands in a non-terminal shell with no input. It runs the Skill's global
update command; when that fails it follows a command Hive printed (`next_action` or a rescue
line in the output), and if there is none it reads the npm package README, where the rescue
line lives (OV170-089 3.4). It never repeats a command that just failed (contract U8).
"""

from __future__ import annotations

import argparse
import json
import re
import shlex
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SKILL_NAMES = ("product-update", "hive-update")
RESCUE = re.compile(r"npx\s+(?:-y|--yes)\s+aigent-hive@[A-Za-z0-9.\-]+\s+update\b[^\n`'\"<>|&;]*")
MAX_HOPS = 3


def skill_path(version: str) -> Path | None:
    for name in SKILL_NAMES:
        path = ROOT / "harness/user-bases" / version / "plugins/aigent-hive/skills" / name / "SKILL.md"
        if path.is_file():
            return path
    return None


def global_update_commands(skill_text: str) -> list[str]:
    """Backticked `hive update` commands for the global binary, in Skill order.

    Project-harness commands (`--target`, `--bundle`, `--recover`) and placeholders are not
    part of a global update."""
    found = []
    for command in re.findall(r"`(hive update[^`]*)`", skill_text):
        command = command.strip()
        if "<" in command or any(flag in command for flag in ("--target", "--bundle", "--recover", "--help")):
            continue
        if command not in found:
            found.append(command)
    return found


def find_followup(output: str) -> str | None:
    """The command Hive asked for: JSON next_action first, then a rescue line."""
    for line in output.splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                action = json.loads(line).get("next_action")
            except (ValueError, AttributeError):
                action = None
            if isinstance(action, str):
                rescue = RESCUE.search(action)
                if rescue:
                    return clean(rescue.group(0))
                if action.startswith("hive "):
                    return action.strip()
    match = RESCUE.search(output)
    return clean(match.group(0)) if match else None


def clean(command: str) -> str:
    return command.strip().rstrip(".,:)").strip()


def channelize(command: str, tag: str, channel_args: list[str]) -> list[str]:
    """Argument list for the command in this registry mode.

    A rescue line names `@latest`; in public-test mode the candidate is under the `test` tag,
    so the package spec takes the tag and the update gets `--channel test`."""
    words = shlex.split(command)
    words = [re.sub(r"^aigent-hive@[A-Za-z0-9.\-]+$", f"aigent-hive@{tag}", w) for w in words]
    if "update" not in words:
        return words
    # Add only the options the command lacks: a README rescue line already carries --confirm,
    # and Hive refuses a repeated option (OV170-116).
    index = 0
    while index < len(channel_args):
        flag = channel_args[index]
        takes_value = index + 1 < len(channel_args) and not channel_args[index + 1].startswith("-")
        group = channel_args[index:index + (2 if takes_value else 1)]
        if flag not in words:
            words += group
        index += len(group)
    return words


def replay(skill_text: str, run, *, tag: str, channel_args: list[str], readme,
           followup_channel_args: list[str] | None = None) -> dict:
    """Run the replay. `run(argv)` returns (exit_code, combined_output) where argv starts with
    `hive` or `npx`; `readme()` returns the npm README text. `channel_args` go to the old
    Skill command (only old versions that know `--channel`); `followup_channel_args` go to the
    commands Hive or the README named, which the new program runs. Returns a receipt."""
    followup_channel_args = channel_args if followup_channel_args is None else followup_channel_args
    steps = []
    commands = global_update_commands(skill_text)
    if not commands:
        return {"exit_code": None, "steps": steps, "error": "Skill names no global update command"}
    last_code, last_output = None, ""
    for command in commands:
        argv = channelize(command, tag, channel_args)
        last_code, last_output = run(argv)
        steps.append({"command": argv, "exit_code": last_code, "source": "skill"})
    tried = {tuple(step["command"]) for step in steps}
    for _ in range(MAX_HOPS):
        if last_code == 0:
            break
        followup, source = find_followup(last_output), "hive-output"
        if followup is None:
            followup, source = find_followup(readme() or ""), "npm-readme"
        if followup is None:
            steps.append({"command": None, "exit_code": None, "source": "none",
                          "error": "no next_action in output and no rescue line in the npm README"})
            break
        argv = channelize(followup, tag, followup_channel_args)
        if tuple(argv) in tried:
            steps.append({"command": argv, "exit_code": None, "source": source,
                          "error": "Hive asked to repeat a command that just failed (U8)"})
            break
        tried.add(tuple(argv))
        last_code, last_output = run(argv)
        steps.append({"command": argv, "exit_code": last_code, "source": source})
    return {"exit_code": last_code, "steps": steps}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="old stable version whose Skill is replayed")
    parser.add_argument("--tag", default="latest")
    parser.add_argument("--channel-arg", action="append", default=[])
    args = parser.parse_args(argv)
    path = skill_path(args.version)
    if path is None:
        print(json.dumps({"version": args.version, "error": "no update Skill in harness/user-bases"}))
        return 1
    commands = global_update_commands(path.read_text(encoding="utf-8"))
    print(json.dumps({"version": args.version, "skill": path.relative_to(ROOT).as_posix(),
                      "commands": [channelize(c, args.tag, args.channel_arg) for c in commands]}, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
