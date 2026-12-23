#!/usr/bin/env python3
"""Check, create or rename a work branch by the project's naming rule.

Covers names only. The rule is read from the generated GitHub ruleset, which CI keeps equal to
the policy the Git hooks enforce, so this script holds no second copy of it.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import subprocess
import sys


RULESET_PATH = Path(__file__).resolve().parents[1] / ".github/branch-policy-ruleset.json"
HEADS = "refs/heads/"


class BranchNameError(ValueError):
    """A rejected branch name or a rule file this script cannot read."""


def allowed_names(path: Path = RULESET_PATH) -> tuple[tuple[str, ...], tuple[str, ...]]:
    """Return (exact names, work-class prefixes ending in "/") from the ruleset."""
    try:
        refs = json.loads(path.read_text(encoding="utf-8"))["conditions"]["ref_name"]["exclude"]
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise BranchNameError(f"cannot read the branch rule {path}: {error!r}") from error
    exact, prefixes = [], []
    for ref in refs:
        if not isinstance(ref, str) or not ref.startswith(HEADS):
            raise BranchNameError(f"unexpected entry in the branch rule: {ref!r}")
        name = ref[len(HEADS):]
        if name.endswith("/**/*"):
            name = name.removesuffix("**/*")
        elif name.endswith("/*"):
            name = name.removesuffix("*")
        if "*" in name:
            raise BranchNameError(f"unexpected entry in the branch rule: {ref!r}")
        target = prefixes if name.endswith("/") else exact
        if name not in target:
            target.append(name)
    if not exact or not prefixes:
        raise BranchNameError(f"the branch rule names no allowed branches: {path}")
    return tuple(exact), tuple(prefixes)


def git(repo: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        ["git", "-C", str(repo), *args], capture_output=True, text=True,
        encoding="utf-8", errors="replace", timeout=30,
    )
    if check and result.returncode:
        raise BranchNameError(result.stderr.strip() or f"git {args[0]} failed")
    return result


def validate(name: str, repo: Path) -> None:
    exact, prefixes = allowed_names()
    if name not in exact and not any(
            name.startswith(prefix) and len(name) > len(prefix) for prefix in prefixes):
        raise BranchNameError(
            f"branch {name!r} is prohibited; use {', '.join(exact)}, or "
            + ", ".join(f"{prefix}<name>" for prefix in prefixes)
        )
    if git(repo, "check-ref-format", f"{HEADS}{name}", check=False).returncode:
        raise BranchNameError(f"invalid Git branch syntax: {name!r}")


def work_branch(name: str) -> None:
    if name in allowed_names()[0]:
        raise BranchNameError(f"{name} is not a work branch; this helper never creates or renames it")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check").add_argument("names", nargs="+")
    commands.add_parser("create").add_argument("name")
    rename = commands.add_parser("rename")
    rename.add_argument("old")
    rename.add_argument("new")
    args = parser.parse_args(argv)
    try:
        if args.command == "check":
            for name in args.names:
                validate(name, args.repo)
                print(f"branch-name: PASS allowed: {name}")
        elif args.command == "create":
            validate(args.name, args.repo)
            work_branch(args.name)
            git(args.repo, "switch", "-c", args.name)
            print(f"branch-name: PASS created: {args.name}")
        else:
            validate(args.new, args.repo)
            work_branch(args.old)
            work_branch(args.new)
            git(args.repo, "branch", "-m", "--", args.old, args.new)
            print(f"branch-name: PASS renamed: {args.old} -> {args.new}")
    except (BranchNameError, OSError, subprocess.SubprocessError) as error:
        print(f"branch-name: FAIL {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
