"""Local Verdaccio registry holding only the candidate package family (OV170-089 5.1).

`aigent-hive` and `@aigent-hive/*` have no uplink, so the local registry knows the candidate
and nothing else: its `latest` is the candidate without any merge with npmjs.org tags. Old
stable versions are always installed from https://registry.npmjs.org before npm is pointed
here. Every other package is proxied to npmjs.org.
"""

from __future__ import annotations

import json
import os
import secrets
import subprocess
import tarfile
import time
import urllib.request
from pathlib import Path

PORT = int(os.environ.get("HIVE_MATRIX_REGISTRY_PORT", "4873"))
URL = f"http://127.0.0.1:{PORT}/"
CONFIG = """storage: {storage}
max_body_size: 300mb
auth:
  htpasswd:
    file: {htpasswd}
    max_users: 1
uplinks:
  npmjs:
    url: https://registry.npmjs.org/
packages:
  'aigent-hive':
    access: $all
    publish: $authenticated
  '@aigent-hive/*':
    access: $all
    publish: $authenticated
  '**':
    access: $all
    publish: $authenticated
    proxy: npmjs
log: {{ type: stdout, format: pretty, level: warn }}
"""


def manifest(archive: Path) -> dict:
    with tarfile.open(archive, "r:gz") as tar:
        member = tar.extractfile("package/package.json")
        if member is None:
            raise ValueError(f"{archive} has no package/package.json")
        return json.load(member)


def candidate_archives(directory: Path, package_version: str) -> list[Path]:
    """Platform packages first, umbrella last, so the umbrella never names a missing package."""
    archives = sorted(directory.glob(f"aigent-hive-*-{package_version}.tgz"))
    umbrella = directory / f"aigent-hive-{package_version}.tgz"
    if not umbrella.is_file() or not archives:
        raise SystemExit(f"candidate npm archives for {package_version} are missing in {directory}")
    for archive in [*archives, umbrella]:
        data = manifest(archive)
        if data.get("version") != package_version or not data.get("aigentHive", {}).get("productVersion"):
            raise SystemExit(f"{archive.name} is not package {package_version} with aigentHive.productVersion")
    return [*archives, umbrella]


class Verdaccio:
    def __init__(self, work: Path, verdaccio_bin: Path, node: Path, npm_js: Path, env: dict):
        self.work, self.verdaccio_bin, self.node, self.npm_js, self.env = work, verdaccio_bin, node, npm_js, env
        self.process = None
        self.npmrc = work / "publish.npmrc"

    def __enter__(self):
        storage = self.work / "storage"
        storage.mkdir(parents=True)
        config = self.work / "config.yaml"
        config.write_text(CONFIG.format(storage=storage.as_posix(), htpasswd=(self.work / "htpasswd").as_posix()),
                          encoding="utf-8")
        log = (self.work / "verdaccio.log").open("wb")
        self.process = subprocess.Popen([str(self.node), str(self.verdaccio_bin), "--config", str(config),
                                         "--listen", f"127.0.0.1:{PORT}"], stdout=log, stderr=subprocess.STDOUT,
                                        env=self.env, cwd=self.work)
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            try:
                with urllib.request.urlopen(URL + "-/ping", timeout=2):
                    break
            except OSError:
                if self.process.poll() is not None:
                    raise SystemExit("Verdaccio exited during start; see verdaccio.log")
                time.sleep(0.5)
        else:
            raise SystemExit("Verdaccio did not answer /-/ping within 90 seconds")
        password = secrets.token_hex(16)
        request = urllib.request.Request(URL + "-/user/org.couchdb.user:matrix", method="PUT",
            data=json.dumps({"name": "matrix", "password": password}).encode(),
            headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=10) as response:
            token = json.load(response)["token"]
        self.npmrc.write_text(f"registry={URL}\n//127.0.0.1:{PORT}/:_authToken={token}\n", encoding="utf-8")
        return self

    def __exit__(self, *exc):
        if self.process and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=20)
            except subprocess.TimeoutExpired:
                self.process.kill()
        return False

    def publish(self, archives: list[Path], tag: str, package_version: str) -> None:
        for archive in archives:
            # CLI flags win over publishConfig in npm 9+, so provenance stays off here only.
            result = subprocess.run([str(self.node), str(self.npm_js), "publish", str(archive), "--tag", tag,
                                     "--registry", URL, "--userconfig", str(self.npmrc), "--provenance=false",
                                     "--access", "public"], env=self.env, cwd=self.work,
                                    capture_output=True, text=True, timeout=300)
            if result.returncode != 0:
                raise SystemExit(f"local publish of {archive.name} failed: {result.stderr[-2000:]}")
        with urllib.request.urlopen(URL + "aigent-hive", timeout=30) as response:
            tags = json.load(response)["dist-tags"]
        if tags.get(tag) != package_version:
            raise SystemExit(f"local registry {tag} is {tags.get(tag)!r}, not the candidate {package_version}")

    def add_tag(self, tag: str, package_version: str) -> None:
        """Point one more dist-tag of the candidate family at the candidate."""
        names = ["aigent-hive"] + sorted({path.name for path in (self.work / "storage" / "@aigent-hive").glob("*")})
        for name in names:
            spec = f"{name}@{package_version}" if name == "aigent-hive" else f"@aigent-hive/{name}@{package_version}"
            result = subprocess.run([str(self.node), str(self.npm_js), "dist-tag", "add", spec, tag,
                                     "--registry", URL, "--userconfig", str(self.npmrc)], env=self.env,
                                    cwd=self.work, capture_output=True, text=True, timeout=120)
            if result.returncode != 0:
                raise SystemExit(f"local dist-tag {tag} for {spec} failed: {result.stderr[-2000:]}")
        with urllib.request.urlopen(URL + "aigent-hive", timeout=30) as response:
            tags = json.load(response)["dist-tags"]
        if tags.get(tag) != package_version:
            raise SystemExit(f"local registry {tag} is {tags.get(tag)!r}, not the candidate {package_version}")
