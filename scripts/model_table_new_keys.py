#!/usr/bin/env python3
"""Make a new set of model table keys and the trust files that name them (OV170-201).

The maintainer runs this once, when no usable key is left. It needs no network. It writes three
private keys to a folder outside the repository, readable only by the user, and three public files
to `harness/model-table/`. It prints public values only and never overwrites a key.
Procedure: docs/guides/model-table-signing.md, section 3.1.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import sys
from pathlib import Path

import model_table_publish as pub

ROOT = Path(__file__).resolve().parents[1]
TRUST_YEARS = 2


def json_bytes(doc: dict) -> bytes:
    return (json.dumps(doc, indent=2, sort_keys=True) + "\n").encode("utf-8")


def new_keys(root: Path, out_dir: Path, recovery_id: str, active_id: str, standby_id: str, today: dt.date) -> dict:
    ids = [recovery_id, active_id, standby_id]
    if len(set(ids)) != 3 or not all(pub.KEY_ID_RE.fullmatch(key_id) for key_id in ids):
        raise pub.PublishError("the three key IDs must be valid and different")
    out_dir = out_dir.expanduser().resolve()
    if out_dir == root.resolve() or root.resolve() in out_dir.parents:
        raise pub.PublishError("private keys must stay outside the repository")
    trust_dir = root / pub.TRUST_DIR_REPO_PATH
    old = pub.parse_trust((trust_dir / "trust.json").read_bytes())
    old_ids = {key["key_id"] for key in old["signing_keys"]} | set(old["revoked_key_ids"]) | {old["recovery_key_id"]}
    if reused := sorted(old_ids & set(ids)):
        raise pub.PublishError(f"key IDs already used: {reused}")
    files = {key_id: out_dir / f"{key_id}.key" for key_id in ids}
    if existing := [str(path) for path in files.values() if path.exists()]:
        raise pub.PublishError(f"refusing to overwrite {existing}")

    out_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    public = {
        key_id: pub.cmd_keygen(argparse.Namespace(out=path, key_id=key_id))["public_key"]
        for key_id, path in files.items()
    }
    trust = {
        "schema": pub.TRUST_SCHEMA,
        "trust_epoch": old["trust_epoch"] + 1,
        "min_serial": 1,
        "issued": today.isoformat(),
        "expires": (today + dt.timedelta(days=365 * TRUST_YEARS)).isoformat(),
        "recovery_key_id": recovery_id,
        "revoked_key_ids": sorted(old_ids - {old["recovery_key_id"]}),
        "signing_keys": [
            {"key_id": active_id, "public_key": public[active_id], "status": "active"},
            {"key_id": standby_id, "public_key": public[standby_id], "status": "standby"},
        ],
    }
    recovery = json_bytes({"schema": pub.RECOVERY_SCHEMA, "key_id": recovery_id, "public_key": public[recovery_id]})
    (trust_dir / "recovery-key.json").write_bytes(recovery)
    (trust_dir / "trust.json").write_bytes(json_bytes(trust))
    pub.cmd_trust_sign(argparse.Namespace(trust=trust_dir / "trust.json", key_file=files[recovery_id]))
    pub.verify_trust(
        (trust_dir / "trust.json").read_bytes(),
        (trust_dir / "trust.json.sig").read_bytes(),
        pub.load_recovery_key(recovery),
    )
    return {
        "ok": True,
        "trust_epoch": trust["trust_epoch"],
        "active_key_id": active_id,
        "private_key_files": [str(path) for path in files.values()],
        "public_files": [f"{pub.TRUST_DIR_REPO_PATH}/{name}" for name in ("recovery-key.json", "trust.json", "trust.json.sig")],
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out-dir", type=Path, required=True, help="folder for the private keys, outside the repository")
    parser.add_argument("--recovery-id", required=True)
    parser.add_argument("--active-id", required=True)
    parser.add_argument("--standby-id", required=True)
    args = parser.parse_args(argv)
    try:
        report = new_keys(
            ROOT, args.out_dir, args.recovery_id, args.active_id, args.standby_id, dt.datetime.now(dt.timezone.utc).date()
        )
    except (pub.PublishError, OSError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
