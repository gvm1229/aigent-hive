#!/usr/bin/env python3
"""Check the npm registry document that every Hive update check downloads (OV170-089 3.6).

`hive update` reads https://registry.npmjs.org/aigent-hive and stops reading at 1 MiB
(crates/hive-cli/src/update_discovery.rs MAX_METADATA_BYTES). Past that limit every installed
Hive loses update discovery. The document also has to deserialize in the Rust client: a
`dist-tags.latest` string and an `aigentHive.productVersion` string in every version.

Warns at 50% of the limit and fails at 90% (OV170-089 3.6). With --incoming-tarball the check projects the
size after publishing that package: the largest existing version entry (or the incoming
manifest, if larger) is added, and a larger README replaces the current one.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DISCOVERY = ROOT / "crates/hive-cli/src/update_discovery.rs"
URL = "https://registry.npmjs.org/aigent-hive"
WARN_PERCENT = 50
FAIL_PERCENT = 90
# Fields npm adds to a published version entry beyond package.json (dist, _npmUser, etc.).
ENTRY_OVERHEAD = 2048


def client_limit(source: str | None = None) -> int:
    """MAX_METADATA_BYTES from the Rust client, so the check moves with the code."""
    text = DISCOVERY.read_text(encoding="utf-8") if source is None else source
    match = re.search(r"const MAX_METADATA_BYTES: usize = ([0-9_ *]+);", text)
    if not match:
        raise ValueError("update_discovery.rs has no MAX_METADATA_BYTES")
    value = 1
    for factor in match.group(1).replace("_", "").split("*"):
        value *= int(factor.strip())
    return value


def fetch(url: str = URL) -> bytes:
    # No Accept-Encoding: the Rust client reads the identity body, so measure that.
    request = urllib.request.Request(url, headers={"Accept": "application/json", "User-Agent": "aigent-hive-ci"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def compact(value) -> int:
    return len(json.dumps(value, separators=(",", ":"), ensure_ascii=False).encode("utf-8"))


def incoming(tarball: Path) -> tuple[dict, int]:
    with tarfile.open(tarball, "r:gz") as archive:
        manifest = json.load(archive.extractfile("package/package.json"))
        try:
            readme = archive.extractfile("package/README.md").read()
        except KeyError:
            readme = b""
    return manifest, len(readme)


def check(raw: bytes, limit: int, manifest: dict | None = None, readme_bytes: int = 0) -> dict:
    errors, warnings = [], []
    try:
        document = json.loads(raw)
    except ValueError as error:
        return {"status": "fail", "errors": [f"registry document is not JSON: {error}"], "warnings": []}
    versions = document.get("versions")
    if not isinstance(versions, dict) or not versions:
        errors.append("registry document has no versions")
        versions = {}
    if not isinstance((document.get("dist-tags") or {}).get("latest"), str):
        errors.append("dist-tags.latest is missing; the Rust client cannot read the document")
    missing = sorted(v for v, entry in versions.items()
                     if not isinstance(((entry or {}).get("aigentHive") or {}).get("productVersion"), str))
    if missing:
        errors.append(f"versions without aigentHive.productVersion: {', '.join(missing)}")
    size = len(raw)
    projected = size
    if manifest is not None:
        name, version = manifest.get("name"), manifest.get("version")
        if not isinstance((manifest.get("aigentHive") or {}).get("productVersion"), str):
            errors.append(f"incoming {name}@{version} lacks aigentHive.productVersion")
        if version in versions:
            warnings.append(f"incoming version {version} is already published; size projection adds nothing")
        else:
            largest = max((compact(entry) for entry in versions.values()), default=0)
            projected += max(largest, compact(manifest) + ENTRY_OVERHEAD) + len(f',"{version}":""') + 32
            current_readme = len(str(document.get("readme", "")).encode("utf-8"))
            projected += max(0, readme_bytes - current_readme)
    measured = max(size, projected)
    percent = measured * 100 / limit
    if percent >= FAIL_PERCENT:
        errors.append(f"metadata {measured} bytes reaches {percent:.1f}% of the {limit}-byte client limit")
    elif percent >= WARN_PERCENT:
        warnings.append(f"metadata {measured} bytes is {percent:.1f}% of the {limit}-byte client limit; "
                        "ask the user about unpublishing old numbered tests (OV170-089 decision 3)")
    return {"status": "fail" if errors else "warn" if warnings else "pass", "size_bytes": size,
            "projected_bytes": projected, "limit_bytes": limit, "percent": round(percent, 2),
            "version_count": len(versions), "errors": errors, "warnings": warnings}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--file", type=Path, help="saved registry document instead of fetching")
    parser.add_argument("--url", default=URL)
    parser.add_argument("--incoming-tarball", type=Path, help="umbrella npm archive about to be published")
    parser.add_argument("--output", choices=("text", "json"), default="text")
    args = parser.parse_args(argv)
    raw = args.file.read_bytes() if args.file else fetch(args.url)
    manifest, readme = incoming(args.incoming_tarball) if args.incoming_tarball else (None, 0)
    result = check(raw, client_limit(), manifest, readme)
    if args.output == "json":
        print(json.dumps(result, indent=2))
    else:
        print(f"npm metadata {result['status']}: {result.get('projected_bytes')} / {result.get('limit_bytes')} bytes")
        for line in result["errors"] + result["warnings"]:
            print(f"- {line}")
    if os.environ.get("GITHUB_ACTIONS") == "true":
        for line in result["warnings"]:
            print(f"::warning title=npm metadata::{line}")
        for line in result["errors"]:
            print(f"::error title=npm metadata::{line}")
    return 1 if result["status"] == "fail" else 0


if __name__ == "__main__":
    sys.exit(main())
