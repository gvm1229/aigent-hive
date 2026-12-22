"""New model table keys (OV170-201): private keys stay out of the repository and of the output."""

from __future__ import annotations

import base64
import contextlib
import datetime as dt
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts"))

import model_table_new_keys as NEW  # noqa: E402
import model_table_publish as PUB  # noqa: E402

IDS = ("mt-recovery-test", "mt-test-x", "mt-test-y")


class NewKeysTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "repo"
        self.keys = Path(temp.name) / "keys"
        self.trust_dir = self.root / PUB.TRUST_DIR_REPO_PATH
        shutil.copytree(ROOT / PUB.TRUST_DIR_REPO_PATH, self.trust_dir)
        self.before = {path.name: path.read_bytes() for path in self.trust_dir.iterdir()}

    def make(self, ids: tuple[str, str, str] = IDS, out: Path | None = None) -> dict:
        return NEW.new_keys(self.root, out or self.keys, *ids, dt.date(2026, 12, 22))

    def assert_refused(self, message: str, **kwargs) -> None:
        with self.assertRaisesRegex(PUB.PublishError, message):
            self.make(**kwargs)
        self.assertEqual(self.before, {path.name: path.read_bytes() for path in self.trust_dir.iterdir()})

    def test_new_trust_verifies_and_revokes_the_old_signing_keys(self) -> None:
        old = json.loads(self.before["trust.json"])
        report = self.make()
        trust = PUB.verify_trust(
            (self.trust_dir / "trust.json").read_bytes(),
            (self.trust_dir / "trust.json.sig").read_bytes(),
            PUB.load_recovery_key((self.trust_dir / "recovery-key.json").read_bytes()),
        )
        self.assertEqual(old["trust_epoch"] + 1, trust["trust_epoch"])
        self.assertLessEqual({key["key_id"] for key in old["signing_keys"]}, set(trust["revoked_key_ids"]))
        self.assertEqual("mt-test-x", report["active_key_id"])
        seed = base64.b64decode((self.keys / "mt-test-x.key").read_text(encoding="ascii"))
        self.assertEqual(PUB.trusted_signing_key(trust, "mt-test-x"), PUB.ed25519.public_key(seed))

    def test_private_values_stay_in_the_key_files(self) -> None:
        report = json.dumps(self.make())
        public = b"".join(path.read_bytes() for path in self.trust_dir.iterdir()).decode("utf-8")
        for key_id in IDS:
            path = self.keys / f"{key_id}.key"
            secret = path.read_text(encoding="ascii").strip()
            self.assertNotIn(secret, report)
            self.assertNotIn(secret, public)
            if os.name == "posix":
                self.assertEqual(0o600, path.stat().st_mode & 0o777)

    def test_refusals_change_nothing(self) -> None:
        self.assert_refused("outside the repository", out=self.root / "keys")
        self.assert_refused("different", ids=("mt-test-x", "mt-test-x", "mt-test-y"))
        used = json.loads(self.before["trust.json"])["signing_keys"][0]["key_id"]
        self.assert_refused("already used", ids=("mt-recovery-test", used, "mt-test-y"))
        self.keys.mkdir()
        (self.keys / "mt-test-y.key").write_text("keep", encoding="ascii")
        self.assert_refused("overwrite")
        self.assertEqual(["mt-test-y.key"], [path.name for path in self.keys.iterdir()])

    def test_command_reports_an_error_without_a_traceback(self) -> None:
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            code = NEW.main(["--out-dir", str(ROOT / "keys"), "--recovery-id", IDS[0], "--active-id", IDS[1], "--standby-id", IDS[2]])
        self.assertEqual(1, code)
        self.assertIn("outside the repository", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
