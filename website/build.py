#!/usr/bin/env python3
"""Build the self-contained marketing page and the guide for several computers.

Reads website/src/index.html, embeds the canonical logo PNG as a data URI in place of
{{HIVE_LOGO}}, and writes website/dist/index.html. The only remaining network reference is the
Pretendard web-font stylesheet; offline, the page falls back to system fonts.

website/src/multiple-computers.html gets its text from docs/guides/multiple-computers*.md, so the
page and the guide cannot differ. Only the Markdown those two files use is understood.
"""

from __future__ import annotations

import base64
import hashlib
import html
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "website" / "src" / "index.html"
LOGO = ROOT / "docs" / "assets" / "branding" / "hive-logo-mark.png"
OUTPUT = ROOT / "website" / "dist" / "index.html"
PLACEHOLDER = "{{HIVE_LOGO}}"
COMPUTERS = ROOT / "website" / "src" / "multiple-computers.html"
GUIDES = {
    "ko": ROOT / "docs" / "guides" / "multiple-computers.md",
    "en": ROOT / "docs" / "guides" / "multiple-computers.en.md",
}
WORDS = {"ko": ("복사", "복사 완료", "차례"), "en": ("Copy", "Copied", "Contents")}


def data_uri() -> str:
    return "data:image/png;base64," + base64.b64encode(LOGO.read_bytes()).decode("ascii")


def inline(text: str) -> str:
    """Code, then links. Text inside code stays as it is."""
    parts = re.split(r"`([^`]+)`", text)
    for index, part in enumerate(parts):
        part = html.escape(part)
        if index % 2:
            parts[index] = f"<code>{part}</code>"
        else:
            parts[index] = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", r'<a href="\2">\1</a>', part)
    return "".join(parts)


def anchor(heading: str) -> str:
    """The anchor GitHub gives the same heading."""
    return re.sub(r"[^\w\- ]", "", heading.lower()).replace(" ", "-")


def render(text: str, language: str) -> str:
    copy, copied, contents = WORDS[language]
    # The page has its own language menu.
    text = re.sub(r"^\[[^\]]+\]\(multiple-computers[.\w]*\)\n", "", text, flags=re.MULTILINE)
    lines = text.splitlines()
    ids: set[str] = set()
    sections: list[str] = []
    out: list[str] = []
    at = 0
    while at < len(lines):
        line = lines[at]
        at += 1
        if fence := re.fullmatch(r"```(\w+)", line):
            end = lines.index("```", at)
            body = html.escape("\n".join(lines[at:end]))
            at = end + 1
            if fence[1] == "console":
                out.append(
                    f'<div class="command"><pre><code data-copy>{body}</code></pre>'
                    f'<button type="button" data-done="{copied}">{copy}</button></div>'
                )
            else:
                out.append(f'<pre class="screen"><code>{body}</code></pre>')
        elif heading := re.fullmatch(r"(#{1,3}) (.+)", line):
            level, title = len(heading[1]), heading[2]
            name = anchor(title)
            # The second article may repeat a heading of the first one.
            if level > 2:
                name = f"{language}-{len(ids)}-{name}"
            ids.add(name)
            out.append(f'<h{level} id="{name}">{inline(title)}</h{level}>')
            if level == 2:
                sections.append(f'<li><a href="#{name}">{inline(title)}</a></li>')
        elif line.startswith("|"):
            rows = [line]
            while at < len(lines) and lines[at].startswith("|"):
                rows.append(lines[at])
                at += 1
            cells = [[inline(cell.strip()) for cell in row.strip("|").split("|")] for row in rows]
            head = "".join(f'<th scope="col">{cell}</th>' for cell in cells[0])
            body = "".join(
                "<tr>" + "".join(f"<td>{cell}</td>" for cell in row) + "</tr>" for row in cells[2:]
            )
            out.append(
                f'<div class="table"><table><thead><tr>{head}</tr></thead>'
                f"<tbody>{body}</tbody></table></div>"
            )
        elif line.startswith("- "):
            items = [line]
            while at < len(lines) and lines[at].startswith("- "):
                items.append(lines[at])
                at += 1
            out.append("<ul>" + "".join(f"<li>{inline(item[2:])}</li>" for item in items) + "</ul>")
        elif line.strip():
            out.append(f"<p>{inline(line)}</p>")
    menu = f'<nav class="toc" aria-label="{contents}"><ul>{"".join(sections)}</ul></nav>'
    first = next(index for index, part in enumerate(out) if part.startswith("<h2"))
    out.insert(first, menu)
    return "\n".join(out)


def computers_page() -> str:
    page = COMPUTERS.read_text(encoding="utf-8").replace(PLACEHOLDER, data_uri())
    for language, path in GUIDES.items():
        guide = render(path.read_text(encoding="utf-8"), language)
        page = page.replace("{{GUIDE_" + language.upper() + "}}", guide)
    return page


def main() -> int:
    template = SOURCE.read_text(encoding="utf-8")
    if PLACEHOLDER not in template:
        print(f"error: {SOURCE} has no {PLACEHOLDER}", file=sys.stderr)
        return 1
    logo = LOGO.read_bytes()
    logo_uri = data_uri()
    page = template.replace(PLACEHOLDER, logo_uri)
    if "{{" in page:
        print("error: unresolved placeholder remains", file=sys.stderr)
        return 1
    embedded = base64.b64decode(logo_uri.split(",", 1)[1])
    if hashlib.sha256(embedded).digest() != hashlib.sha256(logo).digest():
        print("error: embedded logo differs from source bytes", file=sys.stderr)
        return 1
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(page, encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)} ({len(page.encode('utf-8')):,} bytes)")
    (OUTPUT.parent / "multiple-computers.html").write_text(computers_page(), encoding="utf-8")
    print("wrote website/dist/multiple-computers.html")
    print(f"logo sha256 {hashlib.sha256(logo).hexdigest()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
