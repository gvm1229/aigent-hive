"""Exact bytes of the candidate the matrix installed (OV170-089 stable gate).

A dist-tag such as `test` can move while a matrix runs. Each job therefore records the exact
package version and the npm integrity (sha512 SRI) of the umbrella tarball the registry
served, plus the SHA-256 of the native binary inside the platform tarball. Every run then
checks the installed bytes against those values, and the verdict compares all jobs with the
release receipt.
"""

from __future__ import annotations

import base64
import hashlib
import io
import json
import tarfile
import urllib.parse
import urllib.request
from pathlib import Path

MAX_TARBALL = 128 * 1024 * 1024


def sri(data: bytes) -> str:
    return "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode()


def fetch_json(url: str) -> dict:
    request = urllib.request.Request(url, headers={"Accept": "application/json", "User-Agent": "aigent-hive-ci"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


def fetch_tarball(url: str) -> bytes:
    with urllib.request.urlopen(url, timeout=120) as response:
        data = response.read(MAX_TARBALL + 1)
    if len(data) > MAX_TARBALL:
        raise ValueError(f"{url} is larger than {MAX_TARBALL} bytes")
    return data


def binary_sha256(tarball: bytes, executable: str) -> str:
    with tarfile.open(fileobj=io.BytesIO(tarball), mode="r:gz") as archive:
        member = archive.getmember("package/bin/" + executable)
        if not member.isfile():
            raise ValueError("platform tarball binary is not a regular file")
        return hashlib.sha256(archive.extractfile(member).read()).hexdigest()


def verified(registry: str, name: str, version: str) -> tuple[dict, bytes]:
    """Version metadata and tarball bytes whose sha512 equals dist.integrity."""
    metadata = fetch_json(registry.rstrip("/") + "/" + urllib.parse.quote(name, safe="@") + "/" + version)
    if metadata.get("version") != version:
        raise ValueError(f"{name}@{version} metadata names {metadata.get('version')}")
    data = fetch_tarball(metadata["dist"]["tarball"])
    if sri(data) != metadata["dist"]["integrity"]:
        raise ValueError(f"{name}@{version} tarball does not match dist.integrity")
    return metadata, data


def candidate_identity(registry: str, package_version: str, platform_package: str, executable: str) -> dict:
    umbrella, _ = verified(registry, "aigent-hive", package_version)
    platform, data = verified(registry, f"@aigent-hive/{platform_package}", package_version)
    return {"package_version": package_version, "product_version": umbrella["aigentHive"]["productVersion"],
            "registry": registry, "umbrella_integrity": umbrella["dist"]["integrity"],
            "platform_package": platform_package, "platform_integrity": platform["dist"]["integrity"],
            "binary_sha256": binary_sha256(data, executable)}


def lockfile_integrity(npm_root: Path, name: str = "aigent-hive") -> tuple[str | None, str | None]:
    """(version, integrity) npm recorded for an installed package in the hidden lockfile."""
    lockfile = npm_root / ".package-lock.json"
    if not lockfile.is_file():
        return None, None
    entry = json.loads(lockfile.read_text(encoding="utf-8")).get("packages", {}).get(f"node_modules/{name}", {})
    return entry.get("version"), entry.get("integrity")


def tarball_integrity(path: Path) -> str:
    return sri(path.read_bytes())
