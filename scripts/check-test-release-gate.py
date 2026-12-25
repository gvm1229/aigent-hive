#!/usr/bin/env python3
"""Allow automatic numbered tests only for completed, new product bytes."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from scripts.plan_state import PLAN_ID, PlanError, load_plan

REGISTRY = ROOT / "docs/public-test-product.json"
STABLE_REGISTRY = ROOT / "docs/public-stable-release.json"
INTENT = ROOT / "docs/test-release-intent.json"
STABLE = re.compile(r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")
PRODUCT_PREFIXES = ("crates/", "harness/", "schemas/", "packaging/", "vendor/", "LICENSES/")
PRODUCT_FILES = {
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "copier.yml", "LICENSE", "REUSE.toml",
}
PRODUCT_SCRIPT_PREFIXES = (
    "scripts/install.", "scripts/package-npm.", "scripts/render-installers.",
)
# OV170-068: the real-client receipt is evidence about the product, never part of it, so
# committing it cannot change the digest it records.
LOCAL_CLIENT_RECEIPTS = "docs/releases/local-client/"
REQUIRED_HOSTS = ("claude", "codex", "antigravity")
REQUIRED_PASS_STEPS = ("fresh_install", "update_from_previous")
OPTIONAL_STEPS = ("usage_monitor", "claude_session")
LOCAL_PATH = re.compile(r"(?i)([a-z]:[\\/]+users[\\/]|/home/|/users/)")


class GateError(ValueError):
    pass


def git(*arguments: str) -> str:
    result = subprocess.run(
        ["git", *arguments], cwd=ROOT, check=False, capture_output=True, text=True,
        encoding="utf-8", timeout=30
    )
    if result.returncode != 0:
        raise GateError("required Git evidence is unavailable")
    return result.stdout


def is_product_path(path: str) -> bool:
    if path.startswith(LOCAL_CLIENT_RECEIPTS):
        return False
    return (
        path in PRODUCT_FILES
        or path.startswith(PRODUCT_PREFIXES)
        or path.startswith(PRODUCT_SCRIPT_PREFIXES)
    )


def version_key(value: str) -> tuple[int, int, int]:
    match = STABLE.fullmatch(value)
    if match is None:
        raise GateError("accepted product registry version is invalid")
    return tuple(int(part) for part in match.groups())


def product_entries(ref: str) -> list[str]:
    rows = []
    for line in git("ls-tree", "-r", ref).splitlines():
        metadata, path = line.split("\t", 1)
        if is_product_path(path):
            rows.append(f"{metadata} {path}")
    return sorted(rows)


def product_digest(ref: str) -> str:
    payload = "\n".join(product_entries(ref)).encode("utf-8")
    return "sha256:" + hashlib.sha256(payload).hexdigest()


def changed_product_paths(base: str, head: str) -> list[str]:
    return sorted(
        path
        for path in git("diff", "--name-only", f"{base}..{head}").splitlines()
        if is_product_path(path)
    )


def checked_plan_ids() -> set[str]:
    try:
        return load_plan(ROOT).completed_product_ids()
    except (PlanError, OSError) as error:
        raise GateError(str(error)) from error


def read_registry() -> dict[str, object]:
    try:
        value = json.loads(REGISTRY.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise GateError("accepted public-test product registry is unavailable") from error
    required = {"schema_version", "product_version", "accepted_package_version", "accepted_source_commit", "product_tree_sha256"}
    if set(value) != required or value["schema_version"] != 1:
        raise GateError("accepted public-test product registry has an unsupported shape")
    return value


def read_stable_version() -> str:
    try:
        value = json.loads(STABLE_REGISTRY.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise GateError("public stable registry is unavailable") from error
    version = value.get("stable_version")
    if not isinstance(version, str) or STABLE.fullmatch(version) is None:
        raise GateError("public stable registry version is invalid")
    return version


def read_intent(product_version: str, package_version: str) -> tuple[str, str]:
    try:
        value = json.loads(INTENT.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise GateError("automatic test intent is unavailable") from error
    if set(value) != {"schema_version", "product_version", "package_version", "plan_ids", "product_tree_sha256"} or value["schema_version"] != 1:
        raise GateError("automatic test intent has an unsupported shape")
    if value["product_version"] != product_version or value["package_version"] != package_version:
        raise GateError("automatic test intent belongs to another candidate")
    plan_ids = value["plan_ids"]
    if not isinstance(plan_ids, list) or not all(isinstance(item, str) for item in plan_ids):
        raise GateError("automatic test intent plan_ids must be strings")
    digest = value["product_tree_sha256"]
    if not isinstance(digest, str):
        raise GateError("automatic test intent product digest is invalid")
    return ",".join(plan_ids), digest


def has_reason(entry: object) -> bool:
    return isinstance(entry, dict) and isinstance(entry.get("reason"), str) and bool(entry["reason"].strip())


def verify_local_client_receipt(
    head: str, product_version: str, package_version: str, digest: str
) -> dict[str, object]:
    """Publication order: a real-PC test of this exact candidate comes first (OV170-068).

    This reads the receipt committed in the candidate. Candidate runs that carry the
    `windows-candidate-check` artifact are checked with `verify_candidate_receipt` instead.
    """
    relative = f"{LOCAL_CLIENT_RECEIPTS}{package_version}.json"
    try:
        text = git("show", f"{head}:{relative}")
    except GateError as error:
        raise GateError(
            f"local real-client receipt is missing: run scripts/qualify-real-host-clients.py and commit {relative}"
        ) from error
    return check_receipt_text(text, relative, head, product_version, package_version, digest)[0]


def check_receipt_text(
    text: str, relative: str, head: str, product_version: str, package_version: str, digest: str
) -> tuple[dict[str, object], dict[str, object]]:
    try:
        receipt = json.loads(text)
    except json.JSONDecodeError as error:
        raise GateError("local real-client receipt is not JSON") from error
    if not isinstance(receipt, dict) or receipt.get("schema_version") != 1:
        raise GateError("local real-client receipt has an unsupported shape")
    if receipt.get("package_version") != package_version:
        raise GateError("local real-client receipt belongs to another package version")
    if receipt.get("product_digest") != digest:
        raise GateError("local real-client receipt was made for other product bytes")
    for key in ("os", "date"):
        if not isinstance(receipt.get(key), str) or not receipt[key]:
            raise GateError(f"local real-client receipt lacks {key}")
    if LOCAL_PATH.search(text):
        raise GateError("local real-client receipt contains a local user path")
    for step in REQUIRED_PASS_STEPS:
        entry = receipt.get(step)
        if not isinstance(entry, dict) or entry.get("result") != "pass":
            raise GateError(f"local real-client step did not pass: {step}")
    for step in OPTIONAL_STEPS:
        entry = receipt.get(step)
        if not isinstance(entry, dict) or entry.get("result") not in ("pass", "unverified"):
            raise GateError(f"local real-client step failed or is missing: {step}")
        if entry["result"] == "unverified" and not has_reason(entry):
            raise GateError(f"local real-client step is unverified without a reason: {step}")
    hosts = receipt.get("hosts")
    if not isinstance(hosts, dict) or set(hosts) != set(REQUIRED_HOSTS):
        raise GateError("local real-client receipt must name claude, codex and antigravity")
    unverified = {}
    for host in REQUIRED_HOSTS:
        entry = hosts[host]
        if not isinstance(entry, dict) or entry.get("result") not in ("pass", "unverified"):
            raise GateError(f"local real-client host failed: {host}")
        if entry["result"] == "unverified":
            if not has_reason(entry):
                raise GateError(f"local real-client host is unverified without a reason: {host}")
            unverified[host] = entry["reason"]
    if len(unverified) == len(REQUIRED_HOSTS):
        raise GateError("local real-client receipt has no passing host")
    if unverified:
        notes_path = f"docs/releases/{product_version}.md"
        try:
            notes = git("show", f"{head}:{notes_path}")
        except GateError as error:
            raise GateError(f"release notes must name the unverified hosts: {notes_path} is missing") from error
        missing = sorted(host for host in unverified if host not in notes.lower())
        if missing:
            raise GateError("release notes must name each unverified host and its reason: " + ",".join(missing))
    return {"path": relative, "date": receipt["date"], "os": receipt["os"], "unverified_hosts": unverified}, receipt


def candidate_artifact_names(product_version: str, package_version: str) -> tuple[str, str]:
    return (f"aigent-hive-{product_version}-x86_64-pc-windows-msvc.zip",
            f"aigent-hive-win32-x64-{package_version}.tgz")


def file_digest(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return "sha256:" + digest.hexdigest()


def verify_candidate_receipt(
    path: Path, head: str, product_version: str, package_version: str, digest: str,
    run_id: str, dist: Path,
) -> dict[str, object]:
    """The Windows candidate check of the `Release candidate` run (2026-12-18).

    Same checks as a committed real-PC receipt, plus a binding to the exact candidate run,
    source commit and Windows artifact bytes, so another candidate's receipt cannot pass.
    """
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as error:
        raise GateError("Windows candidate check receipt is missing") from error
    result, receipt = check_receipt_text(
        text, path.name, head, product_version, package_version, digest
    )
    # OV170-252: the runner installs Claude Code itself, so an unverified Claude is a defect.
    if receipt["hosts"]["claude"]["result"] != "pass":
        raise GateError("Windows candidate check did not pass for claude: " + result["unverified_hosts"]["claude"])
    candidate = receipt.get("candidate")
    if not isinstance(candidate, dict):
        raise GateError("Windows candidate check receipt is not bound to a candidate run")
    if candidate.get("run_id") != run_id:
        raise GateError("Windows candidate check receipt belongs to another candidate run")
    if candidate.get("source_commit") != head:
        raise GateError("Windows candidate check receipt was made from another commit")
    artifacts = candidate.get("artifacts")
    if not isinstance(artifacts, dict):
        raise GateError("Windows candidate check receipt names no candidate artifacts")
    for name in candidate_artifact_names(product_version, package_version):
        recorded = artifacts.get(name)
        if not isinstance(recorded, str):
            raise GateError(f"Windows candidate check receipt did not check {name}")
        try:
            actual = file_digest(dist / name)
        except OSError as error:
            raise GateError(f"candidate artifact is missing: {name}") from error
        if recorded != actual:
            raise GateError(f"Windows candidate check receipt was made for other bytes: {name}")
    return {**result, "candidate_run_id": run_id, "source_commit": head}


def verify(product_version: str, package_version: str, plan_ids: str | None, head: str, candidate_build: bool = False) -> dict[str, object]:
    if STABLE.fullmatch(product_version) is None:
        raise GateError("product version must be stable X.Y.Z")
    if re.fullmatch(re.escape(product_version) + r"-test\.[1-9][0-9]*", package_version) is None:
        raise GateError("package version must be a uniquely numbered public test")
    expected_digest = None
    if plan_ids is None:
        plan_ids, expected_digest = read_intent(product_version, package_version)
    requested = [item for item in plan_ids.split(",") if item]
    if not requested or len(requested) != len(set(requested)) or any(PLAN_ID.fullmatch(item) is None for item in requested):
        raise GateError("one or more unique implementation plan IDs are required")
    if any(item.startswith("REL") for item in requested):
        raise GateError("release mechanics cannot authorize product changes")
    registry = read_registry()
    stable_version = read_stable_version()
    if version_key(product_version) <= version_key(stable_version):
        raise GateError("candidate product version must be newer than the public stable version")
    accepted_product_version = registry["product_version"]
    if not isinstance(accepted_product_version, str) or version_key(product_version) < version_key(accepted_product_version):
        raise GateError("candidate product version is older than the accepted public-test baseline")
    try:
        plan = load_plan(ROOT)
    except (PlanError, OSError) as error:
        raise GateError(str(error)) from error
    if plan.version != product_version:
        raise GateError("candidate product version differs from the active plan")
    missing = sorted(set(requested) - plan.completed_product_ids())
    if missing:
        raise GateError("product change plan IDs are absent, incomplete, or source-only: " + ",".join(missing))
    head = git("rev-parse", "--verify", "--end-of-options", f"{head}^{{commit}}").strip()
    for path, payload in plan.inputs.items():
        relative = path.relative_to(ROOT).as_posix()
        # Compare canonical text: Git may normalize checkout line endings.
        if git("show", f"{head}:{relative}").replace("\r\n", "\n") != payload.decode("utf-8").replace("\r\n", "\n"):
            raise GateError(f"plan evidence is not bound to candidate commit: {relative}")
    base = str(registry["accepted_source_commit"])
    prior_digest = product_digest(base)
    if prior_digest != registry["product_tree_sha256"]:
        raise GateError("accepted product registry digest is stale")
    current_digest = product_digest(head)
    paths = changed_product_paths(base, head)
    if not paths or current_digest == prior_digest:
        raise GateError("numbered test refused because shipped product bytes did not change")
    if expected_digest is not None and current_digest != expected_digest:
        raise GateError("automatic test intent does not match the current product tree")
    # A private candidate build comes before the real-PC test that needs its artifacts;
    # publication always checks the receipt (OV170-068).
    local_client = (None if candidate_build else
                    verify_local_client_receipt(head, product_version, package_version, current_digest))
    return {
        "schema_version": 1,
        "status": "authorized",
        "product_version": product_version,
        "package_version": package_version,
        "base_package_version": registry["accepted_package_version"],
        "base_source_commit": base,
        "head": git("rev-parse", head).strip(),
        "prior_product_digest": prior_digest,
        "product_digest": current_digest,
        "product_paths": paths,
        "plan_ids": requested,
        "local_client_receipt": local_client,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--product-version", required=True)
    parser.add_argument("--package-version", required=True)
    parser.add_argument("--plan-ids")
    parser.add_argument("--head", default="HEAD")
    parser.add_argument(
        "--local-client-receipt-only", action="store_true",
        help="only verify the committed real-PC receipt against the HEAD product digest",
    )
    parser.add_argument(
        "--receipt-file", type=Path,
        help="with --local-client-receipt-only: the windows-candidate-check receipt of the candidate run",
    )
    parser.add_argument("--candidate-run-id", help="with --receipt-file: the candidate run id")
    parser.add_argument("--candidate-dist", type=Path, help="with --receipt-file: the candidate artifacts")
    parser.add_argument(
        "--candidate-build", action="store_true",
        help="authorize only the private candidate build; publication still needs the receipt",
    )
    parser.add_argument("--output", choices=("json",), default="json")
    args = parser.parse_args()
    candidate_options = (args.receipt_file, args.candidate_run_id, args.candidate_dist)
    if any(candidate_options) and not (all(candidate_options) and args.local_client_receipt_only):
        parser.error("--receipt-file, --candidate-run-id and --candidate-dist go together "
                     "with --local-client-receipt-only")
    if args.candidate_run_id and re.fullmatch(r"[1-9][0-9]*", args.candidate_run_id) is None:
        parser.error("--candidate-run-id must be a workflow run id")
    try:
        if args.local_client_receipt_only:
            head = git("rev-parse", "--verify", "--end-of-options", f"{args.head}^{{commit}}").strip()
            if args.receipt_file:
                receipt = verify_candidate_receipt(
                    args.receipt_file, head, args.product_version, args.package_version,
                    product_digest(head), args.candidate_run_id, args.candidate_dist,
                )
            else:
                receipt = verify_local_client_receipt(
                    head, args.product_version, args.package_version, product_digest(head)
                )
            print(json.dumps({"schema_version": 1, "status": "authorized", "package_version": args.package_version,
                              "local_client_receipt": receipt}))
            return 0
        result = verify(args.product_version, args.package_version, args.plan_ids, args.head,
                        candidate_build=args.candidate_build)
    except GateError as error:
        print(json.dumps({"schema_version": 1, "status": "refused", "message": str(error)}))
        return 1
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
