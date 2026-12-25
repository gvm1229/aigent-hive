#!/usr/bin/env python3
"""Recompute docs/facts source pins from the working tree (OV170-229).

Rewrites every `repo:<path>[#<section>]#sha256:<hex>` pin in the front matter of the named fact
pages, or of every page under docs/facts when none is named, to the digest of the cited file or
section as it is now on disk. A missing file or section is reported and left as it was.

Ordinary pull requests do not run it (OV170-297): only the one that prepares a release
(docs/test-release-intent.json) or one that changes docs/facts alone refreshes all pages.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from scripts.source_section import PIN, SectionError, pin_digest


def repin(page: Path, root: Path = ROOT) -> tuple[bool, list[str]]:
    text = page.read_text(encoding="utf-8")
    if not text.startswith("---\n") or "\n---\n" not in text[4:]:
        return False, []
    frontmatter, body = text[4:].split("\n---\n", 1)
    problems: list[str] = []

    def fix(match) -> str:
        path, selector = match[1], match[2]
        source = root / path
        if not source.is_file():
            problems.append(f"{page.relative_to(root).as_posix()}: {path} is missing")
            return match[0]
        try:
            digest = pin_digest(source.read_bytes(), path, selector)
        except SectionError as error:
            problems.append(f"{page.relative_to(root).as_posix()}: {path}: {error}")
            return match[0]
        return f"repo:{path}{'#' + selector if selector else ''}#sha256:{digest}"

    updated = "---\n" + PIN.sub(fix, frontmatter) + "\n---\n" + body
    if updated != text:
        page.write_text(updated, encoding="utf-8", newline="\n")
        return True, problems
    return False, problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("pages", nargs="*", type=Path)
    arguments = parser.parse_args()
    root = arguments.root.resolve()
    pages = [page.resolve() for page in arguments.pages] or sorted((root / "docs/facts").glob("*/*.md"))
    changed = 0
    failures: list[str] = []
    for page in pages:
        was_changed, problems = repin(page, root)
        changed += was_changed
        failures.extend(problems)
    for failure in failures:
        print(f"FAIL {failure}")
    print(f"repin-fact-sources: {changed} page(s) updated, {len(failures)} problem(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
