#!/usr/bin/env python3
"""Keep values that a tool computes from the whole repository out of pull requests (OV170-297).

Two pull requests that both store such a value conflict although their work does not:

- Plan counts are not stored. `python scripts/check-plan-state.py --summary` prints them, and
  every `develop` CI run shows them. A stored `HIVE:PLAN-STATE` block fails the check.
- docs/facts source digests stay stored, but one actor refreshes all of them in the pull
  request that prepares a release, or in one that changes docs/facts only.

Commands:
- check --base REF: the check of a pull request. Every pin must name an existing file or
  section. A digest may change only with the text of its page, or in a refresh.
- check --release: also every digest must be current. release.yml runs it before a build.
- settle: run it in a branch after `git merge origin/develop`, with or without conflicts. It
  drops the computed changes of the branch and resolves the conflicts that they caused.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Sequence

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from scripts.plan_state import END, START, STATE_VIEWS
from scripts.source_section import PIN, SectionError, pin_digest

FACT_PAGE = re.compile(r"docs/facts/(?:en|ko)/[^/]+\.md")
RELEASE_INTENT = "docs/test-release-intent.json"
SETTLE = "python scripts/computed_state.py settle"
BLOCK = re.compile(re.escape(START) + r".*?" + re.escape(END) + r"\n?", re.S)
MAX_REVIEW_LINES = 10


class StateError(RuntimeError):
    """Git cannot give the bytes to check, or the command does not fit the checkout."""


def git(root: Path, *arguments: str, data: bytes | None = None, codes: Sequence[int] = (0,)) -> bytes:
    done = subprocess.run(["git", "-c", "core.quotePath=off", *arguments], cwd=root, input=data,
                          capture_output=True, check=False)
    if done.returncode not in codes:
        raise StateError(f"git {arguments[0]} failed: " + done.stderr.decode("utf-8", "replace").strip())
    return done.stdout


def lines(output: bytes) -> list[str]:
    return [line for line in output.decode("utf-8").splitlines() if line]


def blobs(paths: Sequence[str], *, root: Path = ROOT, ref: str = "HEAD") -> dict[str, bytes | None]:
    """Read the committed bytes of a ref; a path missing from it maps to None."""
    output = git(root, "cat-file", "--batch", data="".join(f"{ref}:{path}\n" for path in paths).encode("utf-8"))
    offset, result = 0, {}
    for path in paths:
        end = output.index(b"\n", offset)
        header = output[offset:end].split()
        offset = end + 1
        if header[-1] == b"missing" or len(header) != 3:
            result[path] = None
            continue
        size = int(header[2])
        result[path] = output[offset:offset + size] if header[1] == b"blob" else None
        offset += size + 1
    return result


def fact_pages(root: Path, ref: str) -> dict[str, str]:
    names = [name for name in lines(git(root, "ls-tree", "-r", "--name-only", ref, "--", "docs/facts"))
             if FACT_PAGE.fullmatch(name)]
    return {name: (payload or b"").decode("utf-8") for name, payload in blobs(names, root=root, ref=ref).items()}


def without_digests(text: str) -> str:
    return PIN.sub(lambda match: match[0][:-64], text)


def fact_pins(root: Path, ref: str = "HEAD") -> tuple[list[str], list[tuple[str, str, str]]]:
    """Return the pins that cite nothing, and the stale ones as (page, source path, message)."""
    pins = []
    for page, text in fact_pages(root, ref).items():
        if text.startswith("---\n") and "\n---\n" in text[4:]:
            frontmatter = text[4:].split("\n---\n", 1)[0]
            pins += [(page, match[1], match[2], match[3]) for match in PIN.finditer(frontmatter)]
    sources = blobs(sorted({path for _, path, _, _ in pins}), root=root, ref=ref)
    invalid, stale = [], []
    for page, path, selector, expected in pins:
        payload = sources[path]
        cited = f"{path}#{selector}" if selector else path
        if payload is None:
            invalid.append(f"{page}: pinned source {path} is missing from HEAD")
            continue
        try:
            actual = pin_digest(payload, path, selector)
        except SectionError as error:
            invalid.append(f"{page}: {cited}: {error}")
            continue
        if actual != expected:
            stale.append((page, path,
                          f"{page}: stale pin for {cited} (pinned {expected[:12]}, HEAD {actual[:12]})"))
    return invalid, stale


def check(root: Path, base: str | None) -> tuple[list[str], list[str]]:
    """Return (failures, notes) of HEAD: against a base ref, or for a release when base is None."""
    failures, stale = fact_pins(root)
    failures += [f"{path}: stores a computed plan block; run `{SETTLE}`"
                 for path, payload in blobs(STATE_VIEWS, root=root).items()
                 if payload and (START.encode() in payload or END.encode() in payload)]
    if base is None:
        return failures + [message for _, _, message in stale], []
    fork = git(root, "merge-base", base, "HEAD").decode().strip()
    changed = lines(git(root, "diff", "--name-only", "--no-renames", fork, "HEAD"))
    pages = [path for path in changed if FACT_PAGE.fullmatch(path)]
    before, after = blobs(pages, root=root, ref=fork), blobs(pages, root=root)
    repinned = [page for page in pages if before[page] and after[page]
                and without_digests(before[page].decode("utf-8")) == without_digests(after[page].decode("utf-8"))]
    release = RELEASE_INTENT in changed
    if release or (repinned and all(path.startswith("docs/facts/") for path in changed)):
        # A refresh is complete or it is refused: a release needs every digest current.
        return failures + [f"{message}; run scripts/repin-fact-sources.py" for _, _, message in stale], []
    failures += [f"{page}: only its source digests changed; run `{SETTLE}`" for page in repinned]
    review = sorted({f"{path} is cited by {page}" for page, path, _ in stale if path in changed and "/en/" in page})
    notes = [f"review the fact text, leave its digest: {item}" for item in review[:MAX_REVIEW_LINES]]
    if len(review) > MAX_REVIEW_LINES:
        notes.append(f"and {len(review) - MAX_REVIEW_LINES} more cited sources")
    return failures, notes


def normalized(path: str, text: str, theirs: str) -> str:
    """The text without the computed changes of this branch."""
    if path in STATE_VIEWS:
        return BLOCK.sub("", text)
    known = {(match[1], match[2]): match[0] for match in PIN.finditer(theirs)}
    return PIN.sub(lambda match: known.get((match[1], match[2]), match[0]), text)


def merged(root: Path, base: str, ours: str, theirs: str) -> tuple[str, bool]:
    with tempfile.TemporaryDirectory() as directory:
        names = []
        for name, text in (("branch", ours), ("base", base), ("develop", theirs)):
            path = Path(directory) / name
            path.write_text(text, encoding="utf-8", newline="\n")
            names.append(str(path))
        done = subprocess.run(["git", "merge-file", "-p", "-L", "branch", "-L", "base", "-L", "develop", *names],
                              cwd=root, capture_output=True, check=False)
    if done.returncode < 0 or done.returncode > 127:
        raise StateError("git merge-file failed: " + done.stderr.decode("utf-8", "replace").strip())
    return done.stdout.decode("utf-8"), done.returncode == 0


def settle(root: Path, ref: str) -> tuple[list[str], list[str]]:
    """Drop this branch's computed changes. Return (settled paths, paths still in conflict)."""
    merging = git(root, "rev-parse", "--verify", "-q", "MERGE_HEAD", codes=(0, 1)).decode().strip()
    theirs = merging or git(root, "rev-parse", "--verify", f"{ref}^{{commit}}").decode().strip()
    fork = git(root, "merge-base", "HEAD", theirs).decode().strip()
    if not merging and fork != theirs:
        raise StateError(f"run `git merge {ref}` first")
    unmerged = set(lines(git(root, "diff", "--name-only", "--diff-filter=U")))
    changed = set(lines(git(root, "diff", "--name-only", "--no-renames", fork, "HEAD"))) | unmerged
    paths = sorted(path for path in changed if path in STATE_VIEWS or FACT_PAGE.fullmatch(path))
    versions = {name: blobs(paths, root=root, ref=commit)
                for name, commit in (("base", fork), ("ours", "HEAD"), ("theirs", theirs))}
    settled = []
    for path in paths:
        if any(version[path] is None for version in versions.values()):
            continue  # Added or deleted on one side: nothing computed to compare.
        base, ours, develop = (versions[name][path].decode("utf-8") for name in ("base", "ours", "theirs"))
        target = root / path
        if path in unmerged:
            text, clean = merged(root, normalized(path, base, develop), normalized(path, ours, develop), develop)
        else:
            text, clean = normalized(path, target.read_text(encoding="utf-8"), develop), True
            if text == target.read_text(encoding="utf-8"):
                continue
        target.write_text(text, encoding="utf-8", newline="\n")
        if clean:
            git(root, "add", "--", path)
            settled.append(path)
    return settled, lines(git(root, "diff", "--name-only", "--diff-filter=U"))


def main(arguments: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT)
    commands = parser.add_subparsers(dest="command", required=True)
    mode = commands.add_parser("check").add_mutually_exclusive_group(required=True)
    mode.add_argument("--base", help="ref that the pull request merges into")
    mode.add_argument("--release", action="store_true")
    commands.add_parser("settle").add_argument("--ref", default="origin/develop")
    args = parser.parse_args(arguments)
    try:
        if args.command == "settle":
            settled, conflicts = settle(args.root, args.ref)
            result = ("resolve the remaining conflicts, then commit" if conflicts
                      else "done; commit the result" if settled else "nothing to settle")
            print("\n".join([f"settled {path}" for path in settled] + [f"CONFLICT {path}" for path in conflicts]
                            + [f"computed-state: {result}"]))
            return int(bool(conflicts))
        failures, notes = check(args.root, None if args.release else args.base)
    except StateError as error:
        print(f"computed-state: {error}", file=sys.stderr)
        return 2
    print("\n".join([f"NOTE {item}" for item in notes] + [f"FAIL {item}" for item in failures]
                    + [f"computed-state: {len(failures)} problem(s)"]))
    return int(bool(failures))


if __name__ == "__main__":
    sys.exit(main())
