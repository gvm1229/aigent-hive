#!/usr/bin/env python3
"""Fail when volatile operating system values can become stored identity (upgrade contract U5).

Device numbers, inodes, file IDs, volume serial numbers, mount points and file times change
after an operating system update, a restore or a reboot. Hive may compare them inside one
command (a same-run check against a swapped file), but must never store them or feed them
into a stored fingerprint. Two checks run over crates/**/*.rs:

1. A struct that derives `Serialize` may not have a field named like such a value.
2. A function that reads such a value (also Unix `mtime()`/`atime()`, `created()`/`accessed()`,
   Win32 `GetFileInformationByHandle` file index and volume serial) may not also call a
   fingerprint or serializer (`sha256_digest`, `Sha256::new`/`digest`, `serde_json`,
   `serde_yaml` and `toml` writers) unless the allow-list below names the function and says why
   the result is never stored. The check stays inside one function body; a value passed to a
   helper that stores it is not followed (OV170-224).

The allow-list is the only exception path. Each entry states its location and reason.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

VOLATILE_FIELD = re.compile(
    r"^(dev|ino|inode|device|device_id|file_id|file_index|volume_serial(_number)?|"
    r"mtime|ctime|atime|modified|mount|mount_point|.*_(dev|ino|inode|device_id|file_index))$"
)
VOLATILE_READ = re.compile(
    r"(?:\.|::)(?:dev|ino)\s*\(|\bfile_index\s*\(|\bvolume_serial_number\s*\(|\.modified\s*\(\)|\bctime\b"
    # Unix `MetadataExt` times, creation and access times, Win32 file and volume identity.
    r"|\.(?:mtime|atime|st_mtime|st_ctime|st_atime|st_dev|st_ino)\s*\(|\.(?:created|accessed)\s*\(\)"
    r"|\bGetFileInformationByHandle(?:Ex)?\b|\bnFileIndex(?:High|Low)\b|\bdwVolumeSerialNumber\b"
)
SINK = re.compile(
    r"\bsha256_digest\s*\(|serde_json::to_(?:vec|string|writer)|serde_yaml::to_(?:string|writer)"
    r"|\btoml::to_string|\bSha256::(?:new|digest)\b"
)

# (file, function or Struct.field): reason. Same-run comparisons need no entry because they
# never reach a fingerprint or serializer. Each entry states why nothing is stored.
ALLOW = {
    ("crates/hive-cli/src/update_activation/direct_replacement.rs", "legacy_prefix_identity"):
        "read-only compatibility: recomputed inside one run to accept a record that a 0.16 or "
        "earlier installer wrote; the value is never written (OV170-088.md 8)",
    ("crates/hive-wiki/src/vector.rs", "database_digest"):
        "same-run check: the modified time before and after hashing only detects a database that "
        "changed while it was read; the digest covers the file bytes alone",
    ("crates/hive-wiki/src/vector.rs", "copy_database"):
        "same-run check: device and inode of the staged and published handles prove one file; "
        "the digest covers the copied bytes alone",
}
VOLATILE_TYPE = re.compile(r"^\(\s*u64\s*,\s*u64\s*\)$")


def functions(text: str):
    """Yield (name, body, line) for every non-test `fn` with a braced body. A `#[test]`
    function stores nothing, so its same-run metadata comparisons are not checked."""
    for match in re.finditer(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\b", text):
        if re.search(r"#\[test\]\s*(?:#\[[^\]]*\]\s*)*$", text[max(0, match.start() - 300):match.start()]):
            continue
        start = text.find("{", match.end())
        semicolon = text.find(";", match.end())
        if start < 0 or (0 <= semicolon < start):
            continue
        depth = 0
        for index in range(start, len(text)):
            char = text[index]
            if char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if depth == 0:
                    yield match.group(1), text[start:index + 1], text.count("\n", 0, match.start()) + 1
                    break


def serialized_fields(text: str):
    """Yield (struct, field, type, line) for structs that derive Serialize."""
    for match in re.finditer(r"#\[derive\(([^)]*)\)\]", text):
        if "Serialize" not in match.group(1):
            continue
        header = re.compile(r"\s*(?:#\[[^\]]*\]\s*|///[^\n]*\n\s*)*(?:pub(?:\([^)]*\))?\s+)?struct\s+(\w+)[^{;(]*\{")
        found = header.match(text, match.end())
        if not found:
            continue
        depth = 1
        index = found.end()
        while index < len(text) and depth:
            depth += {"{": 1, "}": -1}.get(text[index], 0)
            index += 1
        body = text[found.end():index - 1]
        for field in re.finditer(
                r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?([a-z_][a-z0-9_]*)\s*:\s*([^,\n]+(?:,\s*u64\s*\))?)", body):
            line = text.count("\n", 0, found.end() + field.start()) + 1
            yield found.group(1), field.group(1), field.group(2).strip().rstrip(","), line


def blank_literals(text: str) -> str:
    """Empty string, char literals and comments so braces inside them do not count.
    Newlines are kept so line numbers stay exact."""
    def keep_lines(match: re.Match[str]) -> str:
        return "\n" * match.group(0).count("\n")
    text = re.sub(r'r(#+)"(?:.|\n)*?"\1', lambda m: '""' + keep_lines(m), text)
    text = re.sub(r'"(?:\\.|[^"\\])*"', lambda m: '""' + keep_lines(m), text)
    text = re.sub(r"'(?:\\.|[^'\\])'", "' '", text)
    text = re.sub(r"//[^\n]*", "", text)
    return text


def scan(root: Path) -> list[dict[str, object]]:
    findings = []
    for source in sorted((root / "crates").rglob("*.rs")):
        relative = source.relative_to(root).as_posix()
        text = blank_literals(source.read_text(encoding="utf-8"))
        for struct, field, kind, line in serialized_fields(text):
            if (relative, f"{struct}.{field}") in ALLOW:
                continue
            if VOLATILE_FIELD.match(field) or VOLATILE_TYPE.match(kind):
                findings.append({"file": relative, "line": line, "kind": "serialized-field",
                                 "name": f"{struct}.{field}"})
        for name, body, line in functions(text):
            if (relative, name) in ALLOW:
                continue
            if VOLATILE_READ.search(body) and SINK.search(body):
                findings.append({"file": relative, "line": line, "kind": "fingerprint-input",
                                 "name": name})
    return findings


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    findings = scan(args.root)
    print(json.dumps({"status": "invalid" if findings else "valid",
                      "allowed": [{"file": f, "function": n, "reason": r}
                                  for (f, n), r in sorted(ALLOW.items())],
                      "findings": findings}, ensure_ascii=False))
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
