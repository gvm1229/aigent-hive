#!/usr/bin/env python3
"""Sign and check the model table publication (OV170-155).

Subcommands (each prints one JSON report; any failure exits 1 and writes no output file):

- `verify`        checks the table, defaults and trust files without any secret (verify job)
- `check-update`  the required PR check: a changed table moves serial, published, expires;
                  a renewal PR changes only those three lines
- `renew`         rewrites the three fields when the table expires within 30 days
- `fingerprint`   prints the workflow and signer fingerprints the maintainer stores as
                  GitHub Environment variables
- `sign`          the signing gate plus signature (sign job); signs only when every check passes
- `verify-package` the reference verifier for published bytes (post-publish check)
- `keygen`, `trust-sign`  offline maintainer tools for keys and the trust document

Trust model: the offline recovery key signs only `trust.json` (trust epoch, signing keys,
revoked keys, minimum serial, expiry). A signing key signs only `manifest.json`. A trust document
signed by a signing key is rejected, so a leaked signing key cannot revoke the standby key or
change the trust epoch. Order is the pair (trust_epoch, serial).

No provider API, no credentials other than the signing key read from the environment of the
sign step, and no network access.
"""

from __future__ import annotations

import argparse
import base64
import datetime as dt
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(Path(__file__).resolve().parent))
import model_table_ed25519 as ed25519  # noqa: E402

_SYNC_SPEC = importlib.util.spec_from_file_location("sync_role_models", Path(__file__).resolve().parent / "sync-role-models.py")
assert _SYNC_SPEC is not None and _SYNC_SPEC.loader is not None
SYNC = importlib.util.module_from_spec(_SYNC_SPEC)
sys.modules.setdefault("sync_role_models", SYNC)
_SYNC_SPEC.loader.exec_module(SYNC)

TABLE_REPO_PATH = "harness/roles/model-tiers.toml"
DEFAULTS_REPO_PATH = "harness/roles/defaults.toml"
TRUST_DIR_REPO_PATH = "harness/model-table"
WORKFLOW_REPO_PATH = ".github/workflows/model-table-publish.yml"
# Files whose code runs while the signing key is present. Their combined fingerprint must equal
# the maintainer's Environment variable before the sign step reads the key.
SIGNER_REPO_PATHS = (
    "scripts/model_table_publish.py",
    "scripts/model_table_ed25519.py",
    "scripts/sync-role-models.py",
)
PACKAGE_NAME = "aigent-hive-model-table"
MANIFEST_SCHEMA = "hive.model-table.manifest/v1"
TRUST_SCHEMA = "hive.model-table.trust/v1"
RECOVERY_SCHEMA = "hive.model-table.recovery-key/v1"
PUBLISHERS_SCHEMA = "hive.model-table.publishers/v1"
RENEWAL_BRANCH = "chore/model-table-renew"
RELEASE_FIELDS = ("serial", "published", "expires")
RENEW_WINDOW_DAYS = 30
MAX_FILE_BYTES = 256 * 1024
PACKAGE_FILES = ("package.json", "model-tiers.toml", "manifest.json", "manifest.json.sig", "trust.json", "trust.json.sig")
KEY_ID_RE = re.compile(r"[a-z0-9][a-z0-9-]{1,62}")
SHA_RE = re.compile(r"[0-9a-f]{40}")
LOGIN_RE = re.compile(r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})")


class PublishError(Exception):
    """A check failed: exit 1, no signature, no output file."""


# ---------------------------------------------------------------- small helpers


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def b64decode_exact(value: object, size: int, where: str) -> bytes:
    if not isinstance(value, str):
        raise PublishError(f"{where} must be base64 text")
    try:
        raw = base64.b64decode(value.strip(), validate=True)
    except ValueError as exc:
        raise PublishError(f"{where} is not valid base64") from exc
    if len(raw) != size:
        raise PublishError(f"{where} must decode to {size} bytes, got {len(raw)}")
    return raw


def read_limited(path: Path) -> bytes:
    try:
        size = path.stat().st_size
    except OSError as exc:
        raise PublishError(f"missing file: {path}") from exc
    if size > MAX_FILE_BYTES:
        raise PublishError(f"{path.name} is larger than {MAX_FILE_BYTES} bytes")
    return path.read_bytes()


def parse_json_bytes(data: bytes, where: str) -> dict:
    try:
        value = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise PublishError(f"{where} is not UTF-8 JSON") from exc
    if not isinstance(value, dict):
        raise PublishError(f"{where} must be a JSON object")
    return value


def parse_date(value: object, where: str) -> dt.date:
    if not isinstance(value, str):
        raise PublishError(f"{where} must be a YYYY-MM-DD string")
    try:
        return dt.date.fromisoformat(value)
    except ValueError as exc:
        raise PublishError(f"{where} must be a YYYY-MM-DD string") from exc


def positive_int(value: object, where: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or value < 1:
        raise PublishError(f"{where} must be a positive integer")
    return value


def package_version(trust_epoch: int, serial: int) -> str:
    """`<trust_epoch>.0.<serial>`: `1.0.<serial>` in the first epoch, and a reset serial in a
    new epoch never reuses an already published npm version."""
    return f"{trust_epoch}.0.{serial}"


def canonical_json(value: dict) -> bytes:
    return (json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2) + "\n").encode("utf-8")


def load_table_bytes(data: bytes, *, base: bool = False) -> dict:
    """Parse and check a table. `base` reads the previous table, which may predate the GPT-6.2
    ban; a table that is checked, signed or published never names that family."""
    try:
        table = tomllib.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        raise PublishError(f"model-tiers.toml is not valid UTF-8 TOML: {exc}") from exc
    try:
        SYNC.validate_table(table, allow_prohibited=base)
    except ValueError as exc:
        raise PublishError(str(exc)) from exc
    return table


def table_dates(table: dict) -> tuple[dt.date, dt.date]:
    return SYNC._date(table["published"], "published"), SYNC._date(table["expires"], "expires")


# ---------------------------------------------------------------- trust documents


def load_recovery_key(data: bytes) -> tuple[str, bytes]:
    doc = parse_json_bytes(data, "recovery-key.json")
    if doc.get("schema") != RECOVERY_SCHEMA:
        raise PublishError(f"recovery-key.json schema must be {RECOVERY_SCHEMA}")
    key_id = doc.get("key_id")
    if not isinstance(key_id, str) or not KEY_ID_RE.fullmatch(key_id):
        raise PublishError("recovery-key.json key_id is invalid")
    return key_id, b64decode_exact(doc.get("public_key"), 32, "recovery public_key")


def parse_trust(data: bytes) -> dict:
    """Parse and shape-check a trust document; the signature is checked separately."""
    doc = parse_json_bytes(data, "trust.json")
    if doc.get("schema") != TRUST_SCHEMA:
        raise PublishError(f"trust.json schema must be {TRUST_SCHEMA}")
    positive_int(doc.get("trust_epoch"), "trust_epoch")
    positive_int(doc.get("min_serial"), "min_serial")
    issued = parse_date(doc.get("issued"), "trust issued")
    expires = parse_date(doc.get("expires"), "trust expires")
    if expires <= issued:
        raise PublishError("trust.json expires must be after issued")
    if not isinstance(doc.get("recovery_key_id"), str):
        raise PublishError("trust.json recovery_key_id must be a string")
    keys = doc.get("signing_keys")
    if not isinstance(keys, list) or not keys:
        raise PublishError("trust.json signing_keys must be a non-empty list")
    revoked = doc.get("revoked_key_ids")
    if not isinstance(revoked, list) or not all(isinstance(k, str) for k in revoked):
        raise PublishError("trust.json revoked_key_ids must be a list of key IDs")
    seen: set[str] = set()
    for index, key in enumerate(keys):
        if not isinstance(key, dict):
            raise PublishError(f"trust.json signing_keys[{index}] must be an object")
        key_id = key.get("key_id")
        if not isinstance(key_id, str) or not KEY_ID_RE.fullmatch(key_id) or key_id in seen:
            raise PublishError(f"trust.json signing_keys[{index}] key_id is invalid or repeated")
        seen.add(key_id)
        if key.get("status") not in {"active", "standby"}:
            raise PublishError(f"trust.json key {key_id} status must be active or standby")
        if key_id in revoked:
            raise PublishError(f"trust.json lists revoked key {key_id} as a signing key")
        b64decode_exact(key.get("public_key"), 32, f"trust key {key_id} public_key")
    return doc


def verify_trust(trust_bytes: bytes, sig_text: bytes, recovery: tuple[str, bytes]) -> dict:
    """Accept a trust document only when the recovery key signed these exact bytes."""
    recovery_id, recovery_public = recovery
    signature = b64decode_exact(sig_text.decode("ascii", "replace"), 64, "trust.json.sig")
    if not ed25519.verify(recovery_public, trust_bytes, signature):
        raise PublishError("trust.json signature is not by the recovery key; signing keys cannot change trust")
    doc = parse_trust(trust_bytes)
    if doc["recovery_key_id"] != recovery_id:
        raise PublishError("trust.json names a different recovery key")
    return doc


def accept_trust_update(current: dict | None, current_bytes: bytes | None, new_bytes: bytes, new_sig: bytes, recovery: tuple[str, bytes]) -> dict:
    """A newer trust generation replaces the current one; a lower epoch never does."""
    new = verify_trust(new_bytes, new_sig, recovery)
    if current is None:
        return new
    if new["trust_epoch"] < current["trust_epoch"]:
        raise PublishError("trust.json has a lower trust epoch than the accepted one")
    if new["trust_epoch"] == current["trust_epoch"] and new_bytes != current_bytes:
        raise PublishError("a different trust.json with the same trust epoch is rejected")
    return new


def trusted_signing_key(trust: dict, key_id: str) -> bytes:
    if key_id in trust["revoked_key_ids"]:
        raise PublishError(f"signing key {key_id} is revoked in trust epoch {trust['trust_epoch']}")
    for key in trust["signing_keys"]:
        if key["key_id"] == key_id:
            return base64.b64decode(key["public_key"])
    raise PublishError(f"signing key {key_id} is not listed in trust epoch {trust['trust_epoch']}")


def check_trust_current(trust: dict, today: dt.date) -> None:
    if parse_date(trust["expires"], "trust expires") < today:
        raise PublishError("trust.json has expired; the recovery key must sign a new one")


# ---------------------------------------------------------------- update PR rule


def changed_lines(base: str, head: str) -> list[tuple[str, str]]:
    base_lines = base.splitlines()
    head_lines = head.splitlines()
    if len(base_lines) != len(head_lines):
        return [("<line count>", f"{len(base_lines)} -> {len(head_lines)}")]
    return [(b, h) for b, h in zip(base_lines, head_lines) if b != h]


def model_families(table: dict) -> set[tuple[str, str, str]]:
    families: set[tuple[str, str, str]] = set()
    for provider, host in (table.get("hosts") or {}).items():
        for model in host.get("models") or []:
            parsed = SYNC.parse_family(model.get("model", ""))
            if parsed is not None:
                families.add((provider, parsed[0].prefix, parsed[0].suffix))
    return families


def check_update(base_text: str | None, head_text: str, head_ref: str = "") -> dict:
    """The required PR check for `harness/roles/model-tiers.toml`.

    - unchanged table: passes
    - new table (no base): serial 1 is not required; dates must hold the lifetime rule
    - changed table: serial = base + 1, published not before base, expires = published + 120 days
    - renewal branch: the three release lines are the only changed lines
    Returns the report with `new_families` that need the maintainer as merger.
    """
    report: dict = {"changed": base_text != head_text, "new_families": [], "renewal": head_ref == RENEWAL_BRANCH}
    head = load_table_bytes(head_text.encode("utf-8"))
    if base_text == head_text:
        return report
    published, expires = table_dates(head)
    if (expires - published).days != SYNC.TABLE_LIFETIME_DAYS:
        raise PublishError(f"expires must be published + {SYNC.TABLE_LIFETIME_DAYS} days")
    if base_text is None:
        return report
    base = load_table_bytes(base_text.encode("utf-8"), base=True)
    if head["serial"] != base["serial"] + 1:
        raise PublishError(f"serial must be {base['serial'] + 1} (base {base['serial']} + 1), got {head['serial']}")
    base_published, _ = table_dates(base)
    if published < base_published:
        raise PublishError("published must not move backwards")
    if report["renewal"]:
        pattern = re.compile(r"^(serial|published|expires)\s*=")
        others = [pair for pair in changed_lines(base_text, head_text) if not (pattern.match(pair[0]) and pattern.match(pair[1]))]
        if others:
            raise PublishError(f"a renewal PR may change only serial, published and expires; other changes: {others[:5]}")
    report["new_families"] = sorted("/".join(f) for f in model_families(head) - model_families(base))
    return report


def renew(text: str, today: dt.date, window_days: int = RENEW_WINDOW_DAYS) -> tuple[str, bool]:
    table = load_table_bytes(text.encode("utf-8"))
    _, expires = table_dates(table)
    if (expires - today).days > window_days:
        return text, False
    return SYNC.bump_release_fields(text, today), True


# ---------------------------------------------------------------- git and merge facts


def git(root: Path, *args: str, binary: bool = False) -> bytes | str:
    result = subprocess.run(["git", "-C", str(root), *args], capture_output=True, check=False)
    if result.returncode != 0:
        raise PublishError(f"git {' '.join(args)} failed: {result.stderr.decode('utf-8', 'replace').strip()}")
    return result.stdout if binary else result.stdout.decode("utf-8").strip()


def signer_fingerprint(blobs: dict[str, bytes]) -> str:
    lines = "".join(f"{path}\0{sha256_hex(blobs[path])}\n" for path in SIGNER_REPO_PATHS)
    return sha256_hex(lines.encode("utf-8"))


def merge_facts(pull: dict, reviews: list, source_commit: str) -> dict:
    """Reduce the GitHub API answers for the merged PR to the facts the gate needs."""
    if not isinstance(pull, dict) or not isinstance(reviews, list):
        raise PublishError("pull request facts must be a JSON object and a review list")
    latest: dict[str, str] = {}
    for review in reviews:
        if not isinstance(review, dict):
            continue
        login = ((review.get("user") or {}).get("login")) or ""
        state = review.get("state")
        if state in {"APPROVED", "CHANGES_REQUESTED", "DISMISSED"} and review.get("commit_id"):
            latest[login] = state
    return {
        "number": pull.get("number"),
        "merged": bool(pull.get("merged")) and bool(pull.get("merged_at")),
        "merge_commit_sha": pull.get("merge_commit_sha"),
        "base_ref": (pull.get("base") or {}).get("ref"),
        "head_ref": (pull.get("head") or {}).get("ref"),
        "author": (pull.get("user") or {}).get("login"),
        "merged_by": (pull.get("merged_by") or {}).get("login"),
        "approved_by": sorted(login for login, state in latest.items() if state == "APPROVED"),
        "source_commit": source_commit,
    }


def load_publishers(data: bytes) -> dict:
    doc = parse_json_bytes(data, "publishers.json")
    if doc.get("schema") != PUBLISHERS_SCHEMA:
        raise PublishError(f"publishers.json schema must be {PUBLISHERS_SCHEMA}")
    for field in ("maintainers", "publishers"):
        values = doc.get(field)
        if not isinstance(values, list) or not values or not all(isinstance(v, str) and LOGIN_RE.fullmatch(v) for v in values):
            raise PublishError(f"publishers.json {field} must be a non-empty list of GitHub logins")
    if not set(doc["maintainers"]) <= set(doc["publishers"]):
        raise PublishError("publishers.json maintainers must also be publishers")
    if not isinstance(doc.get("require_approval"), bool):
        raise PublishError("publishers.json require_approval must be true or false")
    return doc


def check_merge(facts: dict, publishers: dict, new_families: list[str]) -> None:
    if not facts["merged"]:
        raise PublishError("the source commit's pull request is not merged")
    if facts["merge_commit_sha"] != facts["source_commit"]:
        raise PublishError("the pull request's merge commit is not the source commit")
    if facts["base_ref"] != "develop":
        raise PublishError("the pull request did not merge into develop")
    allowed = {login.lower() for login in publishers["publishers"]}
    maintainers = {login.lower() for login in publishers["maintainers"]}
    merged_by = (facts["merged_by"] or "").lower()
    if merged_by not in allowed:
        raise PublishError(f"merged by {facts['merged_by']!r}, who is not in the publisher allowlist")
    if publishers["require_approval"]:
        author = (facts["author"] or "").lower()
        approvers = {login.lower() for login in facts["approved_by"]} & allowed
        if not approvers - {author}:
            raise PublishError("the pull request has no approving review from an allowlisted reviewer other than its author")
    if new_families and merged_by not in maintainers:
        raise PublishError(f"new model families {new_families} need a maintainer as merger")


# ---------------------------------------------------------------- manifest and package


def build_manifest(table: dict, table_bytes: bytes, trust_epoch: int, key_id: str, source_commit: str, workflow_sha256: str) -> dict:
    return {
        "schema": MANIFEST_SCHEMA,
        "package": PACKAGE_NAME,
        "version": package_version(trust_epoch, table["serial"]),
        "trust_epoch": trust_epoch,
        "serial": table["serial"],
        "published": str(table["published"]),
        "expires": str(table["expires"]),
        "key_id": key_id,
        "table_sha256": sha256_hex(table_bytes),
        "source_commit": source_commit,
        "workflow_sha256": workflow_sha256,
    }


def package_json(version: str) -> bytes:
    # Data-only package: no `scripts`, no `bin`, no dependencies, explicit file list.
    return canonical_json(
        {
            "name": PACKAGE_NAME,
            "version": version,
            "description": "Signed Aigent Hive model table (data only)",
            "license": "MIT",
            "repository": {"type": "git", "url": "git+https://github.com/gvm1229/aigent-hive.git"},
            "files": [name for name in PACKAGE_FILES if name != "package.json"],
        }
    )


def compare_order(state: tuple[int, int] | None, candidate: tuple[int, int]) -> str:
    """Order by (trust_epoch, serial): `newer`, `same` or `older`."""
    if state is None or candidate > state:
        return "newer"
    return "same" if candidate == state else "older"


def verify_package(
    files: dict[str, bytes],
    recovery: tuple[str, bytes],
    expected_version: str | None = None,
    state: dict | None = None,
    today: dt.date | None = None,
) -> dict:
    """Reference check of published bytes; the receiving Hive (OV170-156) follows the same rules.

    `files` holds the exact downloaded bytes. Nothing is parsed before its signature passes.
    `state` is the accepted `{trust_epoch, serial, table_sha256, trust: <bytes>}` if any.
    """
    for name in PACKAGE_FILES[1:]:
        if name not in files:
            raise PublishError(f"package is missing {name}")
        if len(files[name]) > MAX_FILE_BYTES:
            raise PublishError(f"{name} is larger than {MAX_FILE_BYTES} bytes")
    current_trust = None
    current_trust_bytes = None
    if state is not None and state.get("trust") is not None:
        current_trust_bytes = state["trust"]
        current_trust = parse_trust(current_trust_bytes)
    trust = accept_trust_update(current_trust, current_trust_bytes, files["trust.json"], files["trust.json.sig"], recovery)
    manifest_bytes = files["manifest.json"]
    head = parse_json_bytes(manifest_bytes, "manifest.json")  # read key_id only to pick the key
    key_id = head.get("key_id")
    if not isinstance(key_id, str):
        raise PublishError("manifest.json key_id is missing")
    public = trusted_signing_key(trust, key_id)
    signature = b64decode_exact(files["manifest.json.sig"].decode("ascii", "replace"), 64, "manifest.json.sig")
    if not ed25519.verify(public, manifest_bytes, signature):
        raise PublishError("manifest.json signature does not match these exact bytes")
    manifest = head
    if manifest.get("schema") != MANIFEST_SCHEMA:
        raise PublishError("manifest.json schema is not supported")
    if manifest.get("package") != PACKAGE_NAME:
        raise PublishError("manifest.json package name does not match")
    epoch = positive_int(manifest.get("trust_epoch"), "manifest trust_epoch")
    serial = positive_int(manifest.get("serial"), "manifest serial")
    if epoch != trust["trust_epoch"]:
        raise PublishError("manifest.json trust epoch differs from the trust document")
    if serial < trust["min_serial"]:
        raise PublishError("manifest.json serial is below the trust document's minimum serial")
    if manifest.get("version") != package_version(epoch, serial):
        raise PublishError("manifest.json version is not <trust_epoch>.0.<serial>")
    if expected_version is not None and manifest["version"] != expected_version:
        raise PublishError("manifest.json version differs from the requested version")
    if manifest.get("table_sha256") != sha256_hex(files["model-tiers.toml"]):
        raise PublishError("model-tiers.toml fingerprint differs from manifest.json")
    table = load_table_bytes(files["model-tiers.toml"])
    if table["serial"] != serial or str(table["published"]) != manifest.get("published") or str(table["expires"]) != manifest.get("expires"):
        raise PublishError("model-tiers.toml release fields differ from manifest.json")
    if table["key_id"] != key_id:
        raise PublishError("model-tiers.toml key_id differs from manifest.json")
    if not SHA_RE.fullmatch(str(manifest.get("source_commit", ""))):
        raise PublishError("manifest.json source_commit is not a commit SHA")
    if today is not None:
        check_trust_current(trust, today)
    if state is not None and state.get("serial") is not None:
        order = compare_order((state["trust_epoch"], state["serial"]), (epoch, serial))
        if order == "older":
            raise PublishError("package is older than the accepted (trust_epoch, serial)")
        if order == "same" and state.get("table_sha256") != manifest["table_sha256"]:
            raise PublishError("same (trust_epoch, serial) with a different table fingerprint")
    return {"manifest": manifest, "trust_epoch": epoch, "serial": serial, "manifest_sha256": sha256_hex(manifest_bytes)}


def read_trust_dir(trust_dir: Path) -> tuple[tuple[str, bytes], bytes, bytes, dict]:
    recovery = load_recovery_key(read_limited(trust_dir / "recovery-key.json"))
    trust_bytes = read_limited(trust_dir / "trust.json")
    trust_sig = read_limited(trust_dir / "trust.json.sig")
    trust = verify_trust(trust_bytes, trust_sig, recovery)
    return recovery, trust_bytes, trust_sig, trust


def sign_package(
    root: Path,
    source_commit: str,
    expected_table_sha256: str,
    expected_workflow_sha256: str,
    expected_signer_sha256: str,
    pull: dict,
    reviews: list,
    key_id: str,
    seed: bytes,
    out_dir: Path,
    today: dt.date,
    first_parent_text: str | None = None,
) -> dict:
    """Run every gate, then sign. Any failure raises before the key is used or a file is written."""
    if not SHA_RE.fullmatch(source_commit):
        raise PublishError("source commit must be a full lowercase SHA")
    head = git(root, "rev-parse", "HEAD")
    if head != source_commit:
        raise PublishError(f"checked-out commit {head} is not the source commit {source_commit}")
    git(root, "merge-base", "--is-ancestor", source_commit, "origin/develop")
    if out_dir.exists():
        raise PublishError(f"output directory already exists: {out_dir}")

    table_bytes = (root / TABLE_REPO_PATH).read_bytes()
    committed_table = git(root, "show", f"{source_commit}:{TABLE_REPO_PATH}", binary=True)
    table_sha = sha256_hex(table_bytes)
    if not (table_sha == sha256_hex(committed_table) == expected_table_sha256):
        raise PublishError("table fingerprint differs between checkout, merge commit and verify job")

    workflow_sha = sha256_hex(git(root, "show", f"{source_commit}:{WORKFLOW_REPO_PATH}", binary=True))
    if workflow_sha != expected_workflow_sha256:
        raise PublishError("running workflow fingerprint differs from the maintainer's Environment value")
    blobs = {path: git(root, "show", f"{source_commit}:{path}", binary=True) for path in SIGNER_REPO_PATHS}
    for path, blob in blobs.items():
        if (root / path).read_bytes() != blob:
            raise PublishError(f"{path} in the checkout differs from the merge commit")
    if signer_fingerprint(blobs) != expected_signer_sha256:
        raise PublishError("signer files fingerprint differs from the maintainer's Environment value")

    table = load_table_bytes(table_bytes)
    try:
        SYNC.validate_defaults(tomllib.loads((root / DEFAULTS_REPO_PATH).read_text(encoding="utf-8")), table)
    except ValueError as exc:
        raise PublishError(str(exc)) from exc
    published, expires = table_dates(table)
    if expires <= today:
        raise PublishError("the table has already expired; renew serial, published and expires first")

    facts = merge_facts(pull, reviews, source_commit)
    if first_parent_text is None:
        try:
            first_parent_text = git(root, "show", f"{source_commit}^1:{TABLE_REPO_PATH}", binary=True).decode("utf-8")
        except PublishError:
            first_parent_text = None
    update = check_update(first_parent_text, table_bytes.decode("utf-8"), facts["head_ref"] or "")
    if not update["changed"]:
        raise PublishError("the merge commit did not change the table; nothing to sign")
    publishers = load_publishers(git(root, "show", f"{source_commit}:{TRUST_DIR_REPO_PATH}/publishers.json", binary=True))
    check_merge(facts, publishers, update["new_families"])

    trust_files = {
        name: git(root, "show", f"{source_commit}:{TRUST_DIR_REPO_PATH}/{name}", binary=True)
        for name in ("recovery-key.json", "trust.json", "trust.json.sig")
    }
    recovery = load_recovery_key(trust_files["recovery-key.json"])
    trust_bytes, trust_sig = trust_files["trust.json"], trust_files["trust.json.sig"]
    trust = verify_trust(trust_bytes, trust_sig, recovery)
    check_trust_current(trust, today)
    if key_id != table["key_id"]:
        raise PublishError("the Environment key ID differs from the table's key_id")
    public = trusted_signing_key(trust, key_id)
    if table["serial"] < trust["min_serial"]:
        raise PublishError("table serial is below the trust document's minimum serial")
    if ed25519.public_key(seed) != public:
        raise PublishError("the signing secret does not match the trusted public key for this key ID")

    manifest = build_manifest(table, table_bytes, trust["trust_epoch"], key_id, source_commit, workflow_sha)
    manifest_bytes = canonical_json(manifest)
    signature = ed25519.sign(seed, manifest_bytes)
    files = {
        "package.json": package_json(manifest["version"]),
        "model-tiers.toml": table_bytes,
        "manifest.json": manifest_bytes,
        "manifest.json.sig": base64.b64encode(signature) + b"\n",
        "trust.json": trust_bytes,
        "trust.json.sig": trust_sig,
    }
    checked = verify_package(files, recovery, expected_version=manifest["version"], today=today)
    staging = Path(tempfile.mkdtemp(prefix=".model-table-", dir=out_dir.parent))
    try:
        for name, data in files.items():
            (staging / name).write_bytes(data)
        os.replace(staging, out_dir)
    except BaseException:
        shutil.rmtree(staging, ignore_errors=True)
        raise
    return {
        "version": manifest["version"],
        "trust_epoch": manifest["trust_epoch"],
        "serial": manifest["serial"],
        "manifest_sha256": checked["manifest_sha256"],
        "table_sha256": manifest["table_sha256"],
        "published": str(published),
        "files": {name: sha256_hex(data) for name, data in files.items()},
    }


# ---------------------------------------------------------------- CLI


def _today(value: str | None) -> dt.date:
    return dt.date.fromisoformat(value) if value else dt.datetime.now(dt.timezone.utc).date()


def cmd_verify(args: argparse.Namespace) -> dict:
    root = args.root
    table_bytes = read_limited(root / TABLE_REPO_PATH)
    table = load_table_bytes(table_bytes)
    try:
        SYNC.validate_defaults(tomllib.loads((root / DEFAULTS_REPO_PATH).read_text(encoding="utf-8")), table)
    except ValueError as exc:
        raise PublishError(str(exc)) from exc
    _, trust_bytes, _, trust = read_trust_dir(root / TRUST_DIR_REPO_PATH)
    today = _today(args.today)
    check_trust_current(trust, today)
    trusted_signing_key(trust, table["key_id"])
    if table["serial"] < trust["min_serial"]:
        raise PublishError("table serial is below the trust document's minimum serial")
    _, expires = table_dates(table)
    if expires <= today:
        raise PublishError("the table has already expired; renew serial, published and expires first")
    load_publishers(read_limited(root / TRUST_DIR_REPO_PATH / "publishers.json"))
    return {
        "table_sha256": sha256_hex(table_bytes),
        "serial": table["serial"],
        "key_id": table["key_id"],
        "trust_epoch": trust["trust_epoch"],
        "version": package_version(trust["trust_epoch"], table["serial"]),
        "trust_sha256": sha256_hex(trust_bytes),
    }


def cmd_check_update(args: argparse.Namespace) -> dict:
    base = args.base.read_text(encoding="utf-8") if args.base and args.base.exists() else None
    head = args.head.read_text(encoding="utf-8")
    return check_update(base, head, args.head_ref or "")


def cmd_renew(args: argparse.Namespace) -> dict:
    text = args.table.read_text(encoding="utf-8")
    new_text, changed = renew(text, _today(args.today))
    if changed and args.apply:
        SYNC.write_atomically(args.table, new_text)
    return {"changed": changed, "applied": bool(changed and args.apply)}


def cmd_fingerprint(args: argparse.Namespace) -> dict:
    root = args.root
    blobs = {path: (root / path).read_bytes() for path in SIGNER_REPO_PATHS}
    return {
        "MODEL_TABLE_WORKFLOW_SHA256": sha256_hex((root / WORKFLOW_REPO_PATH).read_bytes()),
        "MODEL_TABLE_SIGNER_SHA256": signer_fingerprint(blobs),
    }


def cmd_sign(args: argparse.Namespace) -> dict:
    seed_text = os.environ.get("MODEL_TABLE_SIGNING_KEY", "")
    key_id = os.environ.get("MODEL_TABLE_KEY_ID", "")
    if not seed_text or not key_id:
        raise PublishError("MODEL_TABLE_SIGNING_KEY and MODEL_TABLE_KEY_ID must be set in the sign step")
    seed = b64decode_exact(seed_text, 32, "MODEL_TABLE_SIGNING_KEY")
    pull = json.loads(args.pull.read_text(encoding="utf-8"))
    reviews = json.loads(args.reviews.read_text(encoding="utf-8"))
    return sign_package(
        args.root,
        args.source_commit,
        args.expected_table_sha256,
        os.environ.get("MODEL_TABLE_WORKFLOW_SHA256", ""),
        os.environ.get("MODEL_TABLE_SIGNER_SHA256", ""),
        pull,
        reviews,
        key_id,
        seed,
        args.out_dir,
        _today(args.today),
    )


def cmd_verify_package(args: argparse.Namespace) -> dict:
    recovery = load_recovery_key(read_limited(args.recovery_key))
    files = {name: read_limited(args.dir / name) for name in PACKAGE_FILES[1:]}
    result = verify_package(files, recovery, expected_version=args.version, today=_today(args.today))
    if args.expect_manifest_sha256 and result["manifest_sha256"] != args.expect_manifest_sha256:
        raise PublishError("downloaded manifest.json fingerprint differs from the signed one")
    return {"version": result["manifest"]["version"], "manifest_sha256": result["manifest_sha256"]}


def cmd_keygen(args: argparse.Namespace) -> dict:
    if args.out.exists():
        raise PublishError(f"refusing to overwrite {args.out}")
    seed = os.urandom(32)
    fd = os.open(args.out, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="ascii") as stream:
        stream.write(base64.b64encode(seed).decode("ascii") + "\n")
    return {"key_id": args.key_id, "public_key": base64.b64encode(ed25519.public_key(seed)).decode("ascii"), "private_key_file": str(args.out)}


def cmd_trust_sign(args: argparse.Namespace) -> dict:
    seed = b64decode_exact(args.key_file.read_text(encoding="ascii"), 32, "recovery key file")
    trust_bytes = read_limited(args.trust)
    doc = parse_trust(trust_bytes)
    signature = base64.b64encode(ed25519.sign(seed, trust_bytes)) + b"\n"
    out = args.trust.with_name(args.trust.name + ".sig")
    out.write_bytes(signature)
    return {"trust_epoch": doc["trust_epoch"], "signature_file": str(out), "recovery_public_key": base64.b64encode(ed25519.public_key(seed)).decode("ascii")}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("verify")
    p.add_argument("--root", type=Path, default=ROOT)
    p.add_argument("--today")
    p.set_defaults(func=cmd_verify)

    p = sub.add_parser("check-update")
    p.add_argument("--base", type=Path, help="Base branch copy of the table; missing file means a new table")
    p.add_argument("--head", type=Path, required=True)
    p.add_argument("--head-ref", default="")
    p.set_defaults(func=cmd_check_update)

    p = sub.add_parser("renew")
    p.add_argument("--table", type=Path, default=ROOT / TABLE_REPO_PATH)
    p.add_argument("--today")
    p.add_argument("--apply", action="store_true")
    p.set_defaults(func=cmd_renew)

    p = sub.add_parser("fingerprint")
    p.add_argument("--root", type=Path, default=ROOT)
    p.set_defaults(func=cmd_fingerprint)

    p = sub.add_parser("sign")
    p.add_argument("--root", type=Path, default=ROOT)
    p.add_argument("--source-commit", required=True)
    p.add_argument("--expected-table-sha256", required=True)
    p.add_argument("--pull", type=Path, required=True)
    p.add_argument("--reviews", type=Path, required=True)
    p.add_argument("--out-dir", type=Path, required=True)
    p.add_argument("--today")
    p.set_defaults(func=cmd_sign)

    p = sub.add_parser("verify-package")
    p.add_argument("--dir", type=Path, required=True)
    p.add_argument("--recovery-key", type=Path, default=ROOT / TRUST_DIR_REPO_PATH / "recovery-key.json")
    p.add_argument("--version", required=True)
    p.add_argument("--expect-manifest-sha256", default="")
    p.add_argument("--today")
    p.set_defaults(func=cmd_verify_package)

    p = sub.add_parser("keygen", help="Offline: create a private key file and print its public key")
    p.add_argument("--key-id", required=True)
    p.add_argument("--out", type=Path, required=True)
    p.set_defaults(func=cmd_keygen)

    p = sub.add_parser("trust-sign", help="Offline: sign trust.json with the recovery key")
    p.add_argument("--trust", type=Path, required=True)
    p.add_argument("--key-file", type=Path, required=True)
    p.set_defaults(func=cmd_trust_sign)

    args = parser.parse_args(argv)
    try:
        report = args.func(args)
    except (PublishError, OSError, ValueError, json.JSONDecodeError) as exc:
        print(json.dumps({"ok": False, "command": args.command, "failure": str(exc)}, ensure_ascii=False, indent=2))
        print(f"model-table {args.command}: failed: {exc}", file=sys.stderr)
        return 1
    print(json.dumps({"ok": True, "command": args.command, **report}, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
