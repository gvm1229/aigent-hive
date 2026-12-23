#!/usr/bin/env python3
"""Regenerate the signed model table fixture with the publisher's own code (OV170-156).

The Rust receiver test `files_signed_by_the_python_publisher_verify` checks that bytes signed by
`scripts/model_table_publish.py` verify in Hive. The seeds below are public test values: they
sign nothing but this fixture and are never trusted by a built Hive.
"""

from __future__ import annotations

import base64
import importlib.util
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
OUT = Path(__file__).resolve().parent / "signed"
spec = importlib.util.spec_from_file_location("model_table_publish", ROOT / "scripts" / "model_table_publish.py")
assert spec is not None and spec.loader is not None
PUB = importlib.util.module_from_spec(spec)
sys.modules["model_table_publish"] = PUB
spec.loader.exec_module(PUB)
ED = PUB.ed25519

RECOVERY_SEED = bytes([11]) * 32
SIGNING_SEED = bytes([12]) * 32
STANDBY_SEED = bytes([13]) * 32
TABLE = """schema_version = 1
serial = 1
published = "2026-12-16"
expires = "2027-04-15"
key_id = "mt-fixture-a"

[roles]
orchestrator = { tier = 2, effort = "high" }
worker = { tier = 2, effort = "medium" }
advisor = { tier = 2, effort = "high" }

[hosts.claude]
provider = "fixture"

[[hosts.claude.models]]
tier = 2
name = "Fixture Model"
model = "fixture-model"
efforts = ["low", "medium", "high"]
"""


def b64(raw: bytes) -> str:
    return base64.b64encode(raw).decode("ascii")


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    recovery = PUB.canonical_json({
        "key_id": "mt-recovery-fixture",
        "public_key": b64(ED.public_key(RECOVERY_SEED)),
        "schema": PUB.RECOVERY_SCHEMA,
    })
    trust = PUB.canonical_json({
        "expires": "2028-12-16",
        "issued": "2026-12-16",
        "min_serial": 1,
        "recovery_key_id": "mt-recovery-fixture",
        "revoked_key_ids": [],
        "schema": PUB.TRUST_SCHEMA,
        "signing_keys": [
            {"key_id": "mt-fixture-a", "public_key": b64(ED.public_key(SIGNING_SEED)), "status": "active"},
            {"key_id": "mt-fixture-b", "public_key": b64(ED.public_key(STANDBY_SEED)), "status": "standby"},
        ],
        "trust_epoch": 1,
    })
    trust_sig = (b64(ED.sign(RECOVERY_SEED, trust)) + "\n").encode("ascii")
    table = TABLE.encode("utf-8")
    manifest = PUB.canonical_json({
        "schema": PUB.MANIFEST_SCHEMA,
        "package": PUB.PACKAGE_NAME,
        "version": PUB.package_version(1, 1),
        "trust_epoch": 1,
        "serial": 1,
        "published": "2026-12-16",
        "expires": "2027-04-15",
        "key_id": "mt-fixture-a",
        "table_sha256": PUB.sha256_hex(table),
        "source_commit": "0" * 40,
        "workflow_sha256": "0" * 64,
    })
    manifest_sig = (b64(ED.sign(SIGNING_SEED, manifest)) + "\n").encode("ascii")
    # The publisher's own trust check must accept what it signed.
    PUB.verify_trust(trust, trust_sig, PUB.load_recovery_key(recovery))
    for name, data in {
        "recovery-key.json": recovery,
        "trust.json": trust,
        "trust.json.sig": trust_sig,
        "table.toml": table,
        "manifest.json": manifest,
        "manifest.json.sig": manifest_sig,
    }.items():
        (OUT / name).write_bytes(data)


if __name__ == "__main__":
    main()
