"""Sections of a repository file that a docs/facts source pin may cite (OV170-229).

A pin is `repo:<path>#sha256:<hex>` (the whole file) or `repo:<path>#<selector>#sha256:<hex>`
(one section). The digest is the SHA-256 of the section's bytes, cut from the file after CRLF
normalization of files checked out with CRLF (`scripts/plan_state.py::repository_digest`).
Lines keep their `\\n`. `crates/hive-wiki/src/source.rs::source_section` applies the same rules.

Selectors:
- `fn:<name>`: a rustfmt-formatted Rust function. It starts at the one line whose text after
  leading spaces is `[pub[(..)] ][const ][async ][unsafe ][extern "..." ]fn <name>` followed by
  `<` or `(`, and ends at the first later line that is exactly the start's indentation plus `}`.
  A start line that ends with `}` is the whole function. No match or more than one match fails.
- `heading:<text>`: a Markdown heading line `#... <text>` outside code fences, through the line
  before the next heading of the same or a higher level (or the end of the file). No match or
  more than one match fails.
"""

from __future__ import annotations

import hashlib
import re

from scripts.plan_state import CRLF_CHECKOUT_SUFFIXES

SELECTOR = re.compile(r"(fn):([A-Za-z_][A-Za-z0-9_]*)|(heading):([^#\"\s](?:[^#\"\n]*[^#\"\s])?)")
PIN = re.compile(
    r"repo:([^#\s\"]+)(?:#((?:fn|heading):[^#\"\n]+))?#sha256:([0-9a-f]{64})"
)
FN_PREFIX = rb'(?:pub(?:\([^)]*\))? )?(?:const )?(?:async )?(?:unsafe )?(?:extern "[^"]*" )?fn '
HEADING = re.compile(rb"(#{1,6}) ")


class SectionError(ValueError):
    """The selector is malformed, or its section is missing or ambiguous."""


def lines_of(payload: bytes) -> list[bytes]:
    """Lines with their `\\n`; the last line may lack one (Rust `split_inclusive`)."""
    return re.findall(rb"[^\n]*\n|[^\n]+\Z", payload)


def bare(line: bytes) -> bytes:
    return line[:-1] if line.endswith(b"\n") else line


def rust_function(lines: list[bytes], name: str) -> bytes:
    start = re.compile(rb"( *)" + FN_PREFIX + re.escape(name.encode()) + rb"[<(]")
    found = [(index, match[1]) for index, line in enumerate(lines) if (match := start.match(line))]
    if not found:
        raise SectionError(f"fn:{name} is not found")
    if len(found) > 1:
        raise SectionError(f"fn:{name} matches {len(found)} functions; cite a heading or the file")
    index, indent = found[0]
    if bare(lines[index]).rstrip(b"\r").endswith(b"}"):
        return lines[index]
    closing = indent + b"}"
    for end in range(index + 1, len(lines)):
        if bare(lines[end]).rstrip(b"\r") == closing:
            return b"".join(lines[index:end + 1])
    raise SectionError(f"fn:{name} has no closing brace at its indentation")


def markdown_heading(lines: list[bytes], text: str) -> bytes:
    headings: list[tuple[int, int, bytes]] = []
    fenced = False
    for index, line in enumerate(lines):
        content = bare(line).rstrip(b"\r")
        if content.lstrip(b" ").startswith((b"```", b"~~~")):
            fenced = not fenced
        elif not fenced and (match := HEADING.match(content)):
            headings.append((index, len(match[1]), content[match.end():]))
    wanted = text.encode("utf-8")
    found = [(index, level) for index, level, title in headings if title == wanted]
    if not found:
        raise SectionError(f"heading:{text} is not found")
    if len(found) > 1:
        raise SectionError(f"heading:{text} matches {len(found)} headings")
    index, level = found[0]
    end = next((other for other, other_level, _ in headings if other > index and other_level <= level),
               len(lines))
    return b"".join(lines[index:end])


def section(payload: bytes, selector: str) -> bytes:
    match = SELECTOR.fullmatch(selector)
    if match is None:
        raise SectionError(f"unknown source section {selector!r}; use fn:<name> or heading:<text>")
    lines = lines_of(payload)
    if match[1]:
        return rust_function(lines, match[2])
    return markdown_heading(lines, match[4])


def pin_digest(payload: bytes, relative: str, selector: str | None) -> str:
    """Digest a pin compares: the whole file, or the selected section."""
    if relative.lower().endswith(CRLF_CHECKOUT_SUFFIXES):
        payload = payload.replace(b"\r\n", b"\n")
    if selector:
        payload = section(payload, selector)
    return hashlib.sha256(payload).hexdigest()
