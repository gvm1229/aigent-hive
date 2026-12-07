"""npm registry metadata gate before publication (OV170-089 3.6)."""

from __future__ import annotations

import importlib.util
import io
import json
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts/check-npm-metadata.py"
FIXTURES = ROOT / "tests/fixtures/npm-metadata"
LIMIT = 1024 * 1024


def load():
    spec = importlib.util.spec_from_file_location("check_npm_metadata", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def padded(size: int) -> bytes:
    """The valid fixture grown to exactly `size` bytes through its README."""
    document = json.loads((FIXTURES / "valid.json").read_bytes())
    document["readme"] = ""
    base = len(json.dumps(document, separators=(",", ":")).encode())
    document["readme"] = "x" * (size - base)
    raw = json.dumps(document, separators=(",", ":")).encode()
    assert len(raw) == size
    return raw


def umbrella(directory: Path, manifest: dict, readme: bytes = b"# Aigent Hive\n") -> Path:
    archive = directory / f"aigent-hive-{manifest['version']}.tgz"
    with tarfile.open(archive, "w:gz") as tar:
        for name, data in (("package/package.json", json.dumps(manifest).encode()), ("package/README.md", readme)):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return archive


class NpmMetadataGate(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.module = load()

    def test_limit_tracks_the_rust_update_client(self):
        self.assertEqual(self.module.client_limit(), LIMIT)
        self.assertEqual(self.module.client_limit("const MAX_METADATA_BYTES: usize = 2 * 1024;"), 2048)

    def test_valid_fixture_passes(self):
        result = self.module.check((FIXTURES / "valid.json").read_bytes(), LIMIT)
        self.assertEqual(result["status"], "pass", result)
        self.assertEqual(result["version_count"], 2)

    def test_version_without_product_version_fails(self):
        result = self.module.check((FIXTURES / "missing-product-version.json").read_bytes(), LIMIT)
        self.assertEqual(result["status"], "fail")
        self.assertIn("0.16.2-test.1", result["errors"][0])

    def test_missing_latest_tag_fails(self):
        result = self.module.check((FIXTURES / "missing-latest.json").read_bytes(), LIMIT)
        self.assertEqual(result["status"], "fail")
        self.assertIn("dist-tags.latest", result["errors"][0])

    def test_half_of_the_limit_warns_and_the_full_limit_fails(self):
        self.assertEqual(self.module.check(padded(LIMIT // 2 - 1), LIMIT)["status"], "pass")
        self.assertEqual(self.module.check(padded(LIMIT // 2), LIMIT)["status"], "warn")
        self.assertEqual(self.module.check(padded(LIMIT - 1), LIMIT)["status"], "warn")
        self.assertEqual(self.module.check(padded(LIMIT), LIMIT)["status"], "fail")

    def test_incoming_package_is_projected_and_bound(self):
        raw = padded(LIMIT // 2 - 1000)
        manifest = {"name": "aigent-hive", "version": "0.17.0", "aigentHive": {"productVersion": "0.17.0"}}
        projected = self.module.check(raw, LIMIT, manifest, 0)
        self.assertEqual(projected["status"], "warn", projected)
        self.assertGreater(projected["projected_bytes"], len(raw))
        unbound = self.module.check((FIXTURES / "valid.json").read_bytes(), LIMIT,
                                    {"name": "aigent-hive", "version": "0.17.0"}, 0)
        self.assertEqual(unbound["status"], "fail")
        self.assertIn("lacks aigentHive.productVersion", unbound["errors"][0])

    def test_larger_incoming_readme_counts(self):
        raw = (FIXTURES / "valid.json").read_bytes()
        manifest = {"name": "aigent-hive", "version": "0.17.0", "aigentHive": {"productVersion": "0.17.0"}}
        result = self.module.check(raw, LIMIT, manifest, LIMIT)
        self.assertEqual(result["status"], "fail")

    def test_command_line_reads_a_saved_document_and_tarball(self):
        with tempfile.TemporaryDirectory() as directory:
            archive = umbrella(Path(directory), {"name": "aigent-hive", "version": "0.17.0",
                                                 "aigentHive": {"productVersion": "0.17.0"}})
            ok = subprocess.run([sys.executable, str(SCRIPT), "--file", str(FIXTURES / "valid.json"),
                                 "--incoming-tarball", str(archive), "--output", "json"],
                                capture_output=True, text=True, check=False)
            self.assertEqual(ok.returncode, 0, ok.stderr)
            self.assertEqual(json.loads(ok.stdout)["status"], "pass")
        bad = subprocess.run([sys.executable, str(SCRIPT), "--file", str(FIXTURES / "missing-product-version.json")],
                             capture_output=True, text=True, check=False)
        self.assertEqual(bad.returncode, 1)

    def test_publication_checks_metadata_before_publishing(self):
        steps = yaml.safe_load((ROOT / ".github/workflows/release-publish.yml").read_text(encoding="utf-8"))["jobs"]["publish"]["steps"]
        names = [step.get("name", "") for step in steps]
        check = names.index("Check npm registry metadata against the update client limit")
        publish = names.index("Publish npm package family through trusted publishing")
        self.assertLess(check, publish)
        self.assertIn("scripts/check-npm-metadata.py", steps[check]["run"])
        self.assertIn("--incoming-tarball", steps[check]["run"])


if __name__ == "__main__":
    unittest.main()
