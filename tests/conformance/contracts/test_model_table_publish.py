"""Publishing-side tests for the signed model table (OV170-155).

Covers the design's signed-table checks on the publishing side: trust changes signed by a
signing key are rejected, a new trust epoch overtakes a leaked key's huge serial, workflow or
merge-commit fingerprint mismatches sign nothing, renewal PRs may change only three fields, and
a failed run publishes nothing. All keys here are throwaway test keys derived from fixed bytes.
"""

from __future__ import annotations

import base64
import datetime as dt
import importlib.util
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

import yaml


ROOT = Path(__file__).resolve().parents[3]
SCRIPTS = ROOT / "scripts"
WORKFLOW_DIR = ROOT / ".github" / "workflows"
PUBLISH_WORKFLOW = WORKFLOW_DIR / "model-table-publish.yml"
CHECK_WORKFLOW = WORKFLOW_DIR / "model-table-check.yml"
RENEW_WORKFLOW = WORKFLOW_DIR / "model-table-renew.yml"


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


ED = _load("model_table_ed25519", SCRIPTS / "model_table_ed25519.py")
PUB = _load("model_table_publish", SCRIPTS / "model_table_publish.py")

TODAY = dt.date(2026, 12, 20)
RECOVERY_SEED = bytes(range(32))
SIGNING_SEED = bytes(range(32, 64))
STANDBY_SEED = bytes(range(64, 96))
SIGNING_KEY_ID = "mt-2026-a"


def b64(data: bytes) -> str:
    return base64.b64encode(data).decode("ascii")


def recovery_doc(seed: bytes = RECOVERY_SEED) -> bytes:
    return PUB.canonical_json({"schema": PUB.RECOVERY_SCHEMA, "key_id": "mt-recovery-test", "public_key": b64(ED.public_key(seed))})


def trust_doc(epoch: int = 1, min_serial: int = 1, revoked: tuple[str, ...] = (), keys: dict | None = None) -> bytes:
    keys = keys if keys is not None else {SIGNING_KEY_ID: (SIGNING_SEED, "active"), "mt-2026-b": (STANDBY_SEED, "standby")}
    return PUB.canonical_json(
        {
            "schema": PUB.TRUST_SCHEMA,
            "trust_epoch": epoch,
            "issued": "2026-12-01",
            "expires": "2028-12-01",
            "min_serial": min_serial,
            "recovery_key_id": "mt-recovery-test",
            "signing_keys": [
                {"key_id": key_id, "public_key": b64(ED.public_key(seed)), "status": status}
                for key_id, (seed, status) in keys.items()
                if key_id not in revoked
            ],
            "revoked_key_ids": list(revoked),
        }
    )


def sig(seed: bytes, data: bytes) -> bytes:
    return (b64(ED.sign(seed, data)) + "\n").encode("ascii")


def recovery() -> tuple[str, bytes]:
    return PUB.load_recovery_key(recovery_doc())


def table_text(serial: int, published: str = "2026-12-20", expires: str = "2027-04-19") -> str:
    text = (ROOT / "harness" / "roles" / "model-tiers.toml").read_text(encoding="utf-8")
    text = re.sub(r"(?m)^serial = \d+", f"serial = {serial}", text, count=1)
    text = re.sub(r'(?m)^key_id = "[^"]*"', f'key_id = "{SIGNING_KEY_ID}"', text, count=1)
    text = re.sub(r'(?m)^published = "[^"]*"', f'published = "{published}"', text, count=1)
    return re.sub(r'(?m)^expires = "[^"]*"', f'expires = "{expires}"', text, count=1)


def package(serial: int, epoch: int = 1, seed: bytes = SIGNING_SEED, key_id: str = SIGNING_KEY_ID, trust: bytes | None = None, trust_seed: bytes = RECOVERY_SEED) -> dict[str, bytes]:
    table = table_text(serial).encode("utf-8")
    trust = trust if trust is not None else trust_doc(epoch)
    parsed = PUB.load_table_bytes(table)
    manifest = PUB.canonical_json(PUB.build_manifest(parsed, table, epoch, key_id, "a" * 40, "b" * 64))
    return {
        "model-tiers.toml": table,
        "manifest.json": manifest,
        "manifest.json.sig": sig(seed, manifest),
        "trust.json": trust,
        "trust.json.sig": sig(trust_seed, trust),
    }


class Ed25519Tests(unittest.TestCase):
    # RFC 8032 section 7.1, tests 1-3.
    VECTORS = (
        ("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60", "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
         "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"),
        ("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb", "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
         "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"),
        ("c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7", "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025", "af82",
         "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"),
    )

    def test_rfc8032_vectors(self) -> None:
        for seed, public, message, signature in self.VECTORS:
            seed_b, msg = bytes.fromhex(seed), bytes.fromhex(message)
            self.assertEqual(ED.public_key(seed_b).hex(), public)
            self.assertEqual(ED.sign(seed_b, msg).hex(), signature)
            self.assertTrue(ED.verify(bytes.fromhex(public), msg, bytes.fromhex(signature)))
            self.assertFalse(ED.verify(bytes.fromhex(public), msg + b"x", bytes.fromhex(signature)))

    def test_rejects_malformed_inputs(self) -> None:
        public = ED.public_key(SIGNING_SEED)
        good = ED.sign(SIGNING_SEED, b"m")
        self.assertFalse(ED.verify(public[:31], b"m", good))
        self.assertFalse(ED.verify(public, b"m", good[:63]))
        high_s = good[:32] + (int.from_bytes(good[32:], "little") + ED.L).to_bytes(32, "little")
        self.assertFalse(ED.verify(public, b"m", high_s))

    def test_matches_cryptography_when_installed(self) -> None:
        try:
            from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        except ImportError:
            self.skipTest("cryptography is not installed; RFC vectors still checked")
        for index in range(4):
            seed = bytes([index]) * 32
            message = bytes(range(index * 50 % 256)) * 3
            self.assertEqual(Ed25519PrivateKey.from_private_bytes(seed).sign(message), ED.sign(seed, message))


class TrustTests(unittest.TestCase):
    def test_trust_change_signed_by_signing_key_is_rejected(self) -> None:
        # A leaked signing key tries to revoke the standby key and to raise the epoch.
        forged = trust_doc(epoch=2, revoked=("mt-2026-b",))
        with self.assertRaisesRegex(PUB.PublishError, "not by the recovery key"):
            PUB.verify_trust(forged, sig(SIGNING_SEED, forged), recovery())
        files = package(1, trust=forged, trust_seed=SIGNING_SEED)
        with self.assertRaisesRegex(PUB.PublishError, "recovery key"):
            PUB.verify_package(files, recovery())

    def test_leaked_key_huge_serial_then_new_epoch(self) -> None:
        # The leaked key publishes serial 999999 in epoch 1; a receiver accepted it.
        leaked = package(999_999)
        accepted = PUB.verify_package(leaked, recovery())
        state = {"trust_epoch": 1, "serial": 999_999, "table_sha256": accepted["manifest"]["table_sha256"], "trust": leaked["trust.json"]}
        # Recovery signs epoch 2: leaked key revoked, standby key active, serial restarts at 1.
        epoch2 = trust_doc(epoch=2, revoked=(SIGNING_KEY_ID,), keys={SIGNING_KEY_ID: (SIGNING_SEED, "active"), "mt-2026-b": (STANDBY_SEED, "active")})
        fresh = package(1, epoch=2, seed=STANDBY_SEED, key_id="mt-2026-b", trust=epoch2)
        fresh["model-tiers.toml"] = fresh["model-tiers.toml"].replace(b'key_id = "mt-2026-a"', b'key_id = "mt-2026-b"')
        manifest = json.loads(fresh["manifest.json"])
        manifest["table_sha256"] = PUB.sha256_hex(fresh["model-tiers.toml"])
        fresh["manifest.json"] = PUB.canonical_json(manifest)
        fresh["manifest.json.sig"] = sig(STANDBY_SEED, fresh["manifest.json"])
        result = PUB.verify_package(fresh, recovery(), state=state)
        self.assertEqual((result["trust_epoch"], result["serial"]), (2, 1))
        self.assertEqual(result["manifest"]["version"], "2.0.1")
        state2 = {"trust_epoch": 2, "serial": 1, "table_sha256": result["manifest"]["table_sha256"], "trust": epoch2}
        # The old epoch's huge serial is now rejected: lower trust epoch.
        with self.assertRaisesRegex(PUB.PublishError, "lower trust epoch"):
            PUB.verify_package(leaked, recovery(), state=state2)
        # The leaked key cannot sign in epoch 2 either.
        forged = package(5, epoch=2, trust=epoch2)
        with self.assertRaisesRegex(PUB.PublishError, "revoked"):
            PUB.verify_package(forged, recovery(), state=state2)

    def test_same_epoch_different_trust_bytes_rejected(self) -> None:
        current = trust_doc(epoch=1)
        other = trust_doc(epoch=1, min_serial=3)
        with self.assertRaisesRegex(PUB.PublishError, "same trust epoch"):
            PUB.accept_trust_update(PUB.parse_trust(current), current, other, sig(RECOVERY_SEED, other), recovery())

    def test_order_pairs(self) -> None:
        self.assertEqual(PUB.compare_order((1, 999_999), (2, 1)), "newer")
        self.assertEqual(PUB.compare_order((2, 1), (1, 999_999)), "older")
        self.assertEqual(PUB.compare_order((2, 1), (2, 1)), "same")
        self.assertEqual(PUB.compare_order(None, (1, 1)), "newer")


class PackageCheckTests(unittest.TestCase):
    def test_good_package_passes(self) -> None:
        result = PUB.verify_package(package(2), recovery(), expected_version="1.0.2", today=TODAY)
        self.assertEqual(result["manifest"]["package"], PUB.PACKAGE_NAME)

    def test_name_version_and_table_mismatches_rejected(self) -> None:
        cases = {
            "package name": lambda m: m.update(package="other-table"),
            "version": lambda m: m.update(version="1.0.9"),
            "fingerprint": lambda m: m.update(table_sha256="0" * 64),
        }
        for message, change in cases.items():
            files = package(2)
            manifest = json.loads(files["manifest.json"])
            change(manifest)
            files["manifest.json"] = PUB.canonical_json(manifest)
            files["manifest.json.sig"] = sig(SIGNING_SEED, files["manifest.json"])
            with self.subTest(message), self.assertRaisesRegex(PUB.PublishError, message):
                PUB.verify_package(files, recovery())
        with self.assertRaisesRegex(PUB.PublishError, "requested version"):
            PUB.verify_package(package(2), recovery(), expected_version="1.0.3")

    def test_reserialized_manifest_bytes_rejected(self) -> None:
        files = package(2)
        files["manifest.json"] = json.dumps(json.loads(files["manifest.json"]), separators=(",", ":")).encode("utf-8")
        with self.assertRaisesRegex(PUB.PublishError, "exact bytes"):
            PUB.verify_package(files, recovery())

    def test_oversized_file_rejected(self) -> None:
        files = package(2)
        files["model-tiers.toml"] += b"#" * PUB.MAX_FILE_BYTES
        with self.assertRaisesRegex(PUB.PublishError, "larger than"):
            PUB.verify_package(files, recovery())

    def test_same_pair_different_table_rejected(self) -> None:
        files = package(2)
        state = {"trust_epoch": 1, "serial": 2, "table_sha256": "f" * 64, "trust": files["trust.json"]}
        with self.assertRaisesRegex(PUB.PublishError, "different table fingerprint"):
            PUB.verify_package(files, recovery(), state=state)


class UpdateRuleTests(unittest.TestCase):
    def test_unchanged_table_passes(self) -> None:
        text = table_text(1)
        self.assertFalse(PUB.check_update(text, text)["changed"])

    def test_serial_must_move_by_one(self) -> None:
        with self.assertRaisesRegex(PUB.PublishError, "serial must be 2"):
            PUB.check_update(table_text(1), table_text(3))
        self.assertTrue(PUB.check_update(table_text(1), table_text(2))["changed"])

    def test_lifetime_must_be_120_days(self) -> None:
        with self.assertRaisesRegex(PUB.PublishError, "120 days"):
            PUB.check_update(table_text(1), table_text(2, expires="2027-06-01"))

    def test_renewal_pr_outside_three_fields_fails(self) -> None:
        base = table_text(1)
        good = table_text(2)
        self.assertTrue(PUB.check_update(base, good, PUB.RENEWAL_BRANCH)["renewal"])
        bad = good.replace('effort = "medium" }', 'effort = "low" }', 1)
        self.assertNotEqual(bad, good)
        with self.assertRaisesRegex(PUB.PublishError, "only serial, published and expires"):
            PUB.check_update(base, bad, PUB.RENEWAL_BRANCH)
        # The same edit is a normal content change outside the renewal branch.
        self.assertTrue(PUB.check_update(base, bad, "feature/x")["changed"])

    def test_gpt_6_2_family_may_stay_in_the_base_but_never_in_the_head(self) -> None:
        current = table_text(1)
        sol = next(line for line in current.splitlines() if line.startswith('model = "gpt-') and line.endswith('-sol"'))
        banned = current.replace(sol, 'model = "gpt-6.2-sol"', 1)
        self.assertNotEqual(banned, current)
        # The table published before the ban is a valid base for the PR that removes 6.2.
        self.assertTrue(PUB.check_update(banned, table_text(2))["changed"])
        with self.assertRaisesRegex(PUB.PublishError, "prohibited GPT-6.2"):
            PUB.check_update(current, banned.replace("serial = 1", "serial = 2", 1))
        with self.assertRaisesRegex(PUB.PublishError, "prohibited GPT-6.2"):
            PUB.load_table_bytes(banned.encode("utf-8"))

    def test_check_update_cli_exit_code(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base, head = Path(tmp) / "base.toml", Path(tmp) / "head.toml"
            base.write_text(table_text(1), encoding="utf-8")
            head.write_text(table_text(1).replace('effort = "medium" }', 'effort = "low" }', 1), encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(SCRIPTS / "model_table_publish.py"), "check-update", "--base", str(base), "--head", str(head), "--head-ref", PUB.RENEWAL_BRANCH],
                capture_output=True, text=True, check=False,
            )
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertFalse(json.loads(result.stdout)["ok"])

    def test_new_family_reported(self) -> None:
        base = table_text(1)
        head = table_text(2)
        model = re.search(r'(?m)^model = "([^"]+)"', head).group(1)
        parsed = PUB.SYNC.parse_family(model)[0]
        renamed = f"zz{parsed.prefix}9{parsed.suffix}"
        head = head.replace(f'model = "{model}"', f'model = "{renamed}"', 1)
        self.assertTrue(PUB.check_update(base, head)["new_families"])

    def test_renew_changes_only_three_fields_inside_window(self) -> None:
        text = table_text(1, published="2026-12-16", expires="2027-04-15")
        same, changed = PUB.renew(text, dt.date(2027, 3, 1))
        self.assertFalse(changed)
        self.assertEqual(same, text)
        new, changed = PUB.renew(text, dt.date(2027, 3, 20))
        self.assertTrue(changed)
        diff = PUB.changed_lines(text, new)
        self.assertEqual([pair[0].split(" ")[0] for pair in diff], ["serial", "published", "expires"])
        report = PUB.check_update(text, new, PUB.RENEWAL_BRANCH)
        self.assertTrue(report["renewal"])


class SignGateTests(unittest.TestCase):
    """The sign gate in a throwaway git repository with throwaway keys."""

    def setUp(self) -> None:
        if shutil.which("git") is None:
            self.skipTest("git not found")
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name) / "repo"
        self.root.mkdir()
        self.git("init", "-q", "-b", "develop")
        self.git("config", "user.email", "test@example.invalid")
        self.git("config", "user.name", "test")
        self.git("config", "core.autocrlf", "false")
        for path in (*PUB.SIGNER_REPO_PATHS, PUB.DEFAULTS_REPO_PATH, PUB.WORKFLOW_REPO_PATH):
            target = self.root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes((ROOT / path).read_bytes())
        self.write(PUB.TABLE_REPO_PATH, table_text(1, published="2026-12-16", expires="2027-04-15"))
        trust_dir = self.root / PUB.TRUST_DIR_REPO_PATH
        trust_dir.mkdir(parents=True)
        (trust_dir / "recovery-key.json").write_bytes(recovery_doc())
        trust = trust_doc()
        (trust_dir / "trust.json").write_bytes(trust)
        (trust_dir / "trust.json.sig").write_bytes(sig(RECOVERY_SEED, trust))
        self.set_require_approval(True)
        self.commit("base")
        bumped = PUB.SYNC.bump_release_fields((self.root / PUB.TABLE_REPO_PATH).read_text(encoding="utf-8"), TODAY)
        self.write(PUB.TABLE_REPO_PATH, bumped)
        self.source = self.commit("table change")
        self.git("update-ref", "refs/remotes/origin/develop", self.source)
        self.out = Path(self._tmp.name) / "package"

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def set_require_approval(self, value: bool) -> None:
        publishers = json.loads((ROOT / PUB.TRUST_DIR_REPO_PATH / "publishers.json").read_text(encoding="utf-8"))
        publishers["require_approval"] = value
        (self.root / PUB.TRUST_DIR_REPO_PATH / "publishers.json").write_text(json.dumps(publishers), encoding="utf-8")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", "-C", str(self.root), *args], capture_output=True, text=True, check=True).stdout.strip()

    def write(self, path: str, text: str) -> None:
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(text.encode("utf-8"))

    def commit(self, message: str) -> str:
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def pull(self, **changes) -> dict:
        pull = {
            "number": 7,
            "merged": True,
            "merged_at": "2026-12-20T00:00:00Z",
            "merge_commit_sha": self.source,
            "base": {"ref": "develop"},
            "head": {"ref": "build/role-models-sync"},
            "user": {"login": "hive-sync-bot"},
            "merged_by": {"login": "gvm1229"},
        }
        pull.update(changes)
        return pull

    def reviews(self, login: str = "gvm1229", state: str = "APPROVED") -> list:
        return [{"user": {"login": login}, "state": state, "commit_id": "c" * 40}]

    def fingerprints(self) -> tuple[str, str]:
        blobs = {p: (self.root / p).read_bytes() for p in PUB.SIGNER_REPO_PATHS}
        return PUB.sha256_hex((self.root / PUB.WORKFLOW_REPO_PATH).read_bytes()), PUB.signer_fingerprint(blobs)

    def sign(self, **overrides) -> dict:
        workflow_sha, signer_sha = self.fingerprints()
        args = {
            "root": self.root,
            "source_commit": self.source,
            "expected_table_sha256": PUB.sha256_hex((self.root / PUB.TABLE_REPO_PATH).read_bytes()),
            "expected_workflow_sha256": workflow_sha,
            "expected_signer_sha256": signer_sha,
            "pull": self.pull(),
            "reviews": self.reviews(),
            "key_id": SIGNING_KEY_ID,
            "seed": SIGNING_SEED,
            "out_dir": self.out,
            "today": TODAY,
        }
        args.update(overrides)
        return PUB.sign_package(**args)

    def assert_refused(self, pattern: str, **overrides) -> None:
        with self.assertRaisesRegex(PUB.PublishError, pattern):
            self.sign(**overrides)
        self.assertFalse(self.out.exists(), "a refused gate must write no signature or file")

    def test_all_gates_pass_and_package_verifies(self) -> None:
        report = self.sign()
        self.assertEqual(report["version"], "1.0.2")
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), sorted(PUB.PACKAGE_FILES))
        files = {name: (self.out / name).read_bytes() for name in PUB.PACKAGE_FILES[1:]}
        result = PUB.verify_package(files, recovery(), expected_version="1.0.2", today=TODAY)
        manifest = result["manifest"]
        self.assertEqual(manifest["source_commit"], self.source)
        self.assertEqual(manifest["workflow_sha256"], self.fingerprints()[0])
        package_json = json.loads((self.out / "package.json").read_bytes())
        self.assertNotIn("scripts", package_json)
        self.assertEqual(package_json["version"], "1.0.2")

    def test_workflow_fingerprint_mismatch_signs_nothing(self) -> None:
        self.assert_refused("workflow fingerprint", expected_workflow_sha256="0" * 64)

    def test_signer_fingerprint_mismatch_signs_nothing(self) -> None:
        self.assert_refused("signer files fingerprint", expected_signer_sha256="0" * 64)

    def test_merge_commit_table_mismatch_signs_nothing(self) -> None:
        self.assert_refused("table fingerprint", expected_table_sha256="0" * 64)
        # The checkout differs from the merge commit (an earlier step changed the file).
        (self.root / PUB.TABLE_REPO_PATH).write_bytes(b"# tampered\n" + (self.root / PUB.TABLE_REPO_PATH).read_bytes())
        self.assert_refused("table fingerprint")

    def test_source_commit_not_on_develop_signs_nothing(self) -> None:
        self.git("update-ref", "refs/remotes/origin/develop", self.git("rev-parse", "HEAD~1"))
        self.assert_refused("merge-base")

    def test_merge_facts_refusals(self) -> None:
        self.assert_refused("not merged", pull=self.pull(merged=False))
        self.assert_refused("merge commit is not", pull=self.pull(merge_commit_sha="d" * 40))
        self.assert_refused("did not merge into develop", pull=self.pull(base={"ref": "main"}))
        self.assert_refused("allowlist", pull=self.pull(merged_by={"login": "someone-else"}))
        self.assert_refused("approving review", reviews=[])
        self.assert_refused("approving review", reviews=self.reviews(state="CHANGES_REQUESTED"))
        self.assert_refused("approving review", pull=self.pull(user={"login": "gvm1229"}))

    def test_without_required_approval_only_an_allowlisted_merger_signs(self) -> None:
        # The repository setting (maintainer, 2026-12-22): one maintainer, so no second approver.
        self.set_require_approval(False)
        self.git("reset", "-q", "--soft", "HEAD~1")
        self.source = self.commit("table change without required approval")
        self.git("update-ref", "refs/remotes/origin/develop", self.source)
        own = {"merge_commit_sha": self.source, "user": {"login": "gvm1229"}}
        self.assert_refused("allowlist", pull=self.pull(**own, merged_by={"login": "someone-else"}), reviews=[])
        self.assertEqual("1.0.2", self.sign(pull=self.pull(**own), reviews=[])["version"])

    def test_new_family_needs_maintainer_merger(self) -> None:
        publishers = json.loads((self.root / PUB.TRUST_DIR_REPO_PATH / "publishers.json").read_text(encoding="utf-8"))
        publishers["publishers"].append("helper")
        (self.root / PUB.TRUST_DIR_REPO_PATH / "publishers.json").write_text(json.dumps(publishers), encoding="utf-8")
        text = (self.root / PUB.TABLE_REPO_PATH).read_text(encoding="utf-8")
        model = re.search(r'(?m)^model = "([^"]+)"', text).group(1)
        parsed = PUB.SYNC.parse_family(model)[0]
        renamed = f"zz{parsed.prefix}9{parsed.suffix}"
        self.write(PUB.TABLE_REPO_PATH, text.replace(f'model = "{model}"', f'model = "{renamed}"', 1))
        self.git("reset", "-q", "--soft", "HEAD~1")
        self.source = self.commit("table change with new family")
        self.git("update-ref", "refs/remotes/origin/develop", self.source)
        # Defaults still name the old model; skip defaults validation for this gate-only check.
        original = PUB.SYNC.validate_defaults
        PUB.SYNC.validate_defaults = lambda defaults, table: None
        try:
            self.assert_refused("need a maintainer", pull=self.pull(merged_by={"login": "helper"}, merge_commit_sha=self.source))
        finally:
            PUB.SYNC.validate_defaults = original

    def test_trust_and_key_refusals(self) -> None:
        trust_dir = self.root / PUB.TRUST_DIR_REPO_PATH
        self.assert_refused("does not match the trusted public key", seed=STANDBY_SEED)
        self.assert_refused("differs from the table's key_id", key_id="mt-2026-b")
        # A trust document signed by the signing key (revoking the standby key) is refused.
        forged = trust_doc(epoch=2, revoked=("mt-2026-b",))
        (trust_dir / "trust.json").write_bytes(forged)
        (trust_dir / "trust.json.sig").write_bytes(sig(SIGNING_SEED, forged))
        self.git("reset", "-q", "--soft", "HEAD~1")
        self.source = self.commit("forged trust")
        self.git("update-ref", "refs/remotes/origin/develop", self.source)
        self.assert_refused("recovery key", pull=self.pull(merge_commit_sha=self.source))

    def test_revoked_signing_key_refused(self) -> None:
        trust_dir = self.root / PUB.TRUST_DIR_REPO_PATH
        revoked = trust_doc(epoch=2, revoked=(SIGNING_KEY_ID,))
        (trust_dir / "trust.json").write_bytes(revoked)
        (trust_dir / "trust.json.sig").write_bytes(sig(RECOVERY_SEED, revoked))
        self.git("reset", "-q", "--soft", "HEAD~1")
        self.source = self.commit("revoke")
        self.git("update-ref", "refs/remotes/origin/develop", self.source)
        self.assert_refused("revoked", pull=self.pull(merge_commit_sha=self.source))

    def test_renewal_branch_with_other_change_refused_at_sign_time(self) -> None:
        text = (self.root / PUB.TABLE_REPO_PATH).read_text(encoding="utf-8")
        self.write(PUB.TABLE_REPO_PATH, text.replace('effort = "medium" }', 'effort = "low" }', 1))
        self.git("reset", "-q", "--soft", "HEAD~1")
        self.source = self.commit("renewal with extra change")
        self.git("update-ref", "refs/remotes/origin/develop", self.source)
        self.assert_refused("only serial, published and expires", pull=self.pull(head={"ref": PUB.RENEWAL_BRANCH}, merge_commit_sha=self.source))

    def test_sign_cli_without_key_fails_nonzero(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pull, reviews = Path(tmp) / "pull.json", Path(tmp) / "reviews.json"
            pull.write_text(json.dumps(self.pull()), encoding="utf-8")
            reviews.write_text(json.dumps(self.reviews()), encoding="utf-8")
            env = {k: v for k, v in __import__("os").environ.items() if not k.startswith("MODEL_TABLE_")}
            result = subprocess.run(
                [sys.executable, str(SCRIPTS / "model_table_publish.py"), "sign", "--root", str(self.root), "--source-commit", self.source,
                 "--expected-table-sha256", "0" * 64, "--pull", str(pull), "--reviews", str(reviews), "--out-dir", str(self.out)],
                capture_output=True, text=True, check=False, env=env,
            )
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertFalse(self.out.exists())


def _steps(workflow: dict):
    for job_name, job in (workflow.get("jobs") or {}).items():
        for index, step in enumerate(job.get("steps") or []):
            yield job_name, index, job, step


class WorkflowContractTests(unittest.TestCase):
    def setUp(self) -> None:
        self.text = PUBLISH_WORKFLOW.read_text(encoding="utf-8")
        self.workflow = yaml.safe_load(self.text)
        self.jobs = self.workflow["jobs"]

    def test_triggers_only_on_develop_push_of_the_table(self) -> None:
        triggers = self.workflow.get("on", self.workflow.get(True))
        self.assertEqual(set(triggers), {"push"})
        self.assertEqual(triggers["push"]["branches"], ["develop"])
        self.assertEqual(triggers["push"]["paths"], ["harness/roles/model-tiers.toml"])
        code = "\n".join(line for line in self.text.splitlines() if not line.lstrip().startswith("#"))
        self.assertFalse(re.search(r"pull_request|workflow_run|workflow_dispatch", code), "only a develop push may start signing")

    def test_job_chain_means_failed_run_publishes_nothing(self) -> None:
        self.assertEqual(list(self.jobs), ["verify", "sign", "release", "npm"])
        self.assertEqual(self.jobs["sign"]["needs"], "verify")
        self.assertEqual(self.jobs["release"]["needs"], ["verify", "sign"])
        self.assertEqual(self.jobs["npm"]["needs"], ["verify", "sign", "release"])
        for name in ("continue-on-error", "always()", "failure()", "cancelled()", "set +e", "|| true"):
            self.assertNotIn(name, self.text)
        for job in self.jobs.values():
            self.assertNotIn("if", job)
            for step in job["steps"]:
                self.assertNotIn("if", step)

    def test_every_run_step_uses_bash_pipefail(self) -> None:
        for workflow_path in (PUBLISH_WORKFLOW, CHECK_WORKFLOW, RENEW_WORKFLOW):
            workflow = yaml.safe_load(workflow_path.read_text(encoding="utf-8"))
            for job_name, index, _, step in _steps(workflow):
                if "run" in step:
                    self.assertEqual(step.get("shell"), "bash", f"{workflow_path.name} {job_name} step {index}")

    def test_actions_pinned_runner_and_permissions(self) -> None:
        for workflow_path in (PUBLISH_WORKFLOW, CHECK_WORKFLOW, RENEW_WORKFLOW):
            workflow = yaml.safe_load(workflow_path.read_text(encoding="utf-8"))
            for job_name, index, job, step in _steps(workflow):
                self.assertEqual(job["runs-on"], "ubuntu-24.04")
                if "uses" in step:
                    self.assertRegex(step["uses"], r"^[\w.-]+/[\w.-]+@[0-9a-f]{40}$", f"{workflow_path.name} {job_name} step {index}")
        self.assertEqual(self.workflow["permissions"], {"contents": "read"})
        self.assertEqual(self.jobs["verify"].get("permissions"), None)
        self.assertEqual(self.jobs["sign"]["permissions"], {"contents": "read", "pull-requests": "read"})
        self.assertEqual(self.jobs["release"]["permissions"], {"contents": "write"})
        self.assertEqual(self.jobs["npm"]["permissions"], {"contents": "read", "id-token": "write"})
        for name in ("sign", "release", "npm"):
            self.assertEqual(self.jobs[name]["environment"]["name"], "model-table-signing")
        self.assertNotIn("environment", self.jobs["verify"])

    def test_signing_secret_reaches_only_the_sign_step(self) -> None:
        holders = []
        for job_name, index, _, step in _steps(self.workflow):
            if "secrets." in json.dumps(step):
                holders.append((job_name, step.get("name")))
        self.assertEqual(holders, [("sign", "Check every gate, then sign the manifest")])
        self.assertEqual(self.text.count("secrets."), 1)
        sign_step = next(s for _, _, _, s in _steps(self.workflow) if s.get("name") == "Check every gate, then sign the manifest")
        for var in ("MODEL_TABLE_WORKFLOW_SHA256", "MODEL_TABLE_SIGNER_SHA256", "MODEL_TABLE_KEY_ID"):
            self.assertEqual(sign_step["env"][var], "${{ vars.%s }}" % var)

    def test_publish_steps_check_downloaded_bytes(self) -> None:
        self.assertIn("npm publish", self.text)
        self.assertIn("--provenance", self.text)
        self.assertIn("gh release create", self.text)
        self.assertEqual(self.text.count("verify-package"), 4)
        # The registry can take minutes to show a new version, so the check waits up to ten minutes.
        self.assertIn("for attempt in $(seq 1 30)", self.text)
        self.assertIn('npm pack "$PACKAGE_NAME@$VERSION" --prefer-online', self.text)
        self.assertNotIn("NPM_TOKEN", self.text)
        self.assertNotIn("NODE_AUTH_TOKEN", self.text)

    def test_check_and_renew_workflows_hold_no_signing_material(self) -> None:
        check = CHECK_WORKFLOW.read_text(encoding="utf-8")
        renew = RENEW_WORKFLOW.read_text(encoding="utf-8")
        for text in (check, renew):
            self.assertNotIn("MODEL_TABLE_SIGNING_KEY", text)
            self.assertNotIn("model-table-signing", text)
            self.assertNotIn("gh pr merge", text)
        check_workflow = yaml.safe_load(check)
        self.assertEqual(set(check_workflow.get("on", check_workflow.get(True))), {"pull_request"})
        self.assertEqual(check_workflow["permissions"], {"contents": "read"})
        self.assertIn(PUB.RENEWAL_BRANCH, renew)
        self.assertIn("ref: develop", renew)
        self.assertIn("scripts/sync-notice.py changed --job model-table-renew", renew)
        self.assertNotIn("gh pr create", renew)

    def test_codeowners_cover_signing_paths(self) -> None:
        owners = (ROOT / ".github" / "CODEOWNERS").read_text(encoding="utf-8")
        for path in (PUB.WORKFLOW_REPO_PATH, PUB.TABLE_REPO_PATH, *PUB.SIGNER_REPO_PATHS, ".github/workflows/model-table-check.yml", "harness/model-table/"):
            self.assertRegex(owners, rf"(?m)^/{re.escape(path)} @\S+$")

    def test_fingerprint_command_reports_both_values(self) -> None:
        result = subprocess.run([sys.executable, str(SCRIPTS / "model_table_publish.py"), "fingerprint"], capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        self.assertRegex(report["MODEL_TABLE_WORKFLOW_SHA256"], r"^[0-9a-f]{64}$")
        self.assertRegex(report["MODEL_TABLE_SIGNER_SHA256"], r"^[0-9a-f]{64}$")

    def test_repository_holds_no_private_key(self) -> None:
        trust_dir = ROOT / PUB.TRUST_DIR_REPO_PATH
        for path in trust_dir.rglob("*"):
            if path.is_file():
                text = path.read_text(encoding="utf-8")
                self.assertNotIn("PRIVATE", text.upper())
                self.assertNotIn("seed", text.lower())


class RepositoryTrustRootTests(unittest.TestCase):
    """The trust root the build embeds (OV170-201): all three files or none, byte-exact."""

    TRUST_DIR = ROOT / "harness" / "model-table"
    NAMES = ("recovery-key.json", "trust.json", "trust.json.sig")

    def test_trust_root_files_keep_exact_bytes(self) -> None:
        for name in self.NAMES:
            result = subprocess.run(
                ["git", "check-attr", "text", "--", f"harness/model-table/{name}"],
                cwd=ROOT,
                capture_output=True,
                text=True,
                check=True,
            )
            self.assertTrue(result.stdout.strip().endswith(": text: unset"), result.stdout)

    def test_repository_trust_root_is_all_or_none_and_verifies(self) -> None:
        present = [name for name in self.NAMES if (self.TRUST_DIR / name).is_file()]
        if not present:
            self.skipTest("the maintainer has not added the trust root yet")
        self.assertEqual(list(self.NAMES), present, "all three trust root files or none")
        report = PUB.cmd_verify(type("Args", (), {"root": ROOT, "today": None})())
        trust = json.loads((self.TRUST_DIR / "trust.json").read_bytes())
        active = [key["key_id"] for key in trust["signing_keys"] if key["status"] == "active"]
        self.assertIn(report["key_id"], active, "the table's key_id must be the active signing key")
        self.assertLessEqual(trust["min_serial"], report["serial"])


if __name__ == "__main__":
    unittest.main()
