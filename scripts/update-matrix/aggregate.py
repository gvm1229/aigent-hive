#!/usr/bin/env python3
"""Collect update-matrix receipts into one table and one verdict.

The verdict passes only when every planned job left a receipt and every run is `pass` or
`not-applicable`. `unprovable`, `arrange-failed`, `fail`, and a missing receipt all fail.

Byte gate: every receipt must name the same candidate package version and npm integrity
(sha512 of the umbrella tarball), every run must have installed exactly those bytes, and,
when an expected integrity is given (or required for the stable gate), it must equal the
release receipt's tarball integrity. A moved `test` tag therefore cannot let a matrix of other
bytes pass.

Place gate: a receipt of a local virtual machine fails here. Only joined.py, which checks that
GitHub never started that cell, may allow it.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import re
import sys
from collections import Counter
from pathlib import Path

PASSING = {"pass", "not-applicable"}
SRI = re.compile(r"^sha512-[A-Za-z0-9+/]{86}==$")


ATTEMPT = re.compile(r"-attempt-([1-9][0-9]*)$")


def load(receipts: Path) -> list[dict]:
    """One receipt per job: the one from the newest run attempt.

    A rerun of failed jobs uploads a new artifact per attempt, and the verdict downloads the
    artifacts of every attempt of the run, so an earlier passing job keeps its receipt.
    """
    newest: dict[tuple[str, str], tuple[int, dict]] = {}
    for path in sorted(receipts.rglob("receipt-*.json")):
        match = ATTEMPT.search(path.parent.name)
        attempt = int(match.group(1)) if match else 0
        data = json.loads(path.read_text(encoding="utf-8"))
        data["run_attempt"] = attempt
        key = (data["os"], data["version"])
        if key not in newest or attempt > newest[key][0]:
            newest[key] = (attempt, data)
    return [data for _, data in sorted(newest.values(), key=lambda item: (item[1]["os"], item[1]["version"]))]


def tarball_integrity(path: Path) -> str:
    return "sha512-" + base64.b64encode(hashlib.sha512(path.read_bytes()).digest()).decode()


def expected_integrity(value: str | None = None, tarball: Path | None = None, receipt: Path | None = None) -> str | None:
    """One expected integrity from every given source; sources that disagree are an error."""
    found = []
    if value:
        found.append(value.strip())
    if tarball:
        found.append(tarball_integrity(tarball))
    if receipt:
        data = json.loads(receipt.read_text(encoding="utf-8"))
        found.append(data.get("integrity") or (data.get("candidate") or {}).get("umbrella_integrity"))
    if not found:
        return None
    if any(not isinstance(item, str) or not SRI.match(item) for item in found):
        raise SystemExit(f"expected integrity is not a sha512 SRI value: {found}")
    if len(set(found)) != 1:
        raise SystemExit(f"expected integrity sources disagree: {found}")
    return found[0]


def integrity_gate(receipts: list[dict], expected: str | None, *, require_expected: bool) -> tuple[list[str], dict]:
    """Errors when the receipts do not all prove the same, expected candidate bytes."""
    errors: list[str] = []
    candidates = {}
    for receipt in receipts:
        label = f"{receipt['os']} {receipt['version']}"
        candidate = receipt.get("candidate") or {}
        if not candidate.get("umbrella_integrity") or not candidate.get("package_version"):
            errors.append(f"- {label}: 영수증에 후보 버전·integrity 없음")
            continue
        candidates[label] = (candidate["package_version"], candidate["umbrella_integrity"])
        for problem in receipt.get("problems", []):
            errors.append(f"- {label}: {problem}")
        for run in receipt.get("runs", []):
            if run.get("installed_integrity") not in (None, candidate["umbrella_integrity"]):
                errors.append(f"- {label} `{run['id']}`: 설치된 integrity {run['installed_integrity']} ≠ 후보")
            if "installed_tree_sha256" in run and run["installed_tree_sha256"] != candidate.get("umbrella_tree_sha256"):
                errors.append(f"- {label} `{run['id']}`: 설치된 npm 패키지 파일이 후보 묶음과 다름")
            if "installed_binary_sha256" in run and run["installed_binary_sha256"] != candidate.get("binary_sha256"):
                errors.append(f"- {label} `{run['id']}`: 설치된 실행 파일이 후보 실행 파일과 다름")
    distinct = set(candidates.values())
    if len(distinct) > 1:
        errors.append("- 작업마다 다른 후보 바이트: " + "; ".join(f"{k} {v[0]} {v[1]}" for k, v in sorted(candidates.items())))
    if require_expected and expected is None:
        errors.append("- 정식판 관문에는 출시 영수증의 기대 integrity 필요(--expected-integrity, --release-tarball, --release-receipt)")
    if expected is not None and any(integrity != expected for _, integrity in distinct):
        errors.append(f"- 설치된 후보 integrity가 출시 영수증 {expected}와 다름")
    version, integrity = next(iter(distinct)) if len(distinct) == 1 else (None, None)
    return errors, {"package_version": version, "integrity": integrity, "expected_integrity": expected}


def judge(planned: list[dict], receipts: list[dict], expected: str | None = None,
          require_expected: bool = False, local: frozenset = frozenset()) -> dict:
    """Verdict, counts, table rows and failure lines for every planned job.

    `local` names the (os, version) jobs that joined.py allows from a local virtual machine."""
    by_job = {(r["os"], r["version"]): r for r in receipts}
    counts: Counter[str] = Counter()
    rows, failures = [], []
    for receipt in receipts:
        kind = (receipt.get("place") or {}).get("kind", "github-hosted")
        if kind != "github-hosted" and (receipt["os"], receipt["version"]) not in local:
            failures.append(f"- {receipt['os']} {receipt['version']}: {kind} 영수증. 합친 판정(joined.py)에서만 허용")
    for job in planned:
        receipt = by_job.get((job["os"], job["version"]))
        if receipt is None:
            counts["missing"] += job["runs"]
            rows.append(f"| {job['os']} | {job['version']} | {job['bundle']} | 영수증 없음 | - | - |")
            failures.append(f"- {job['os']} {job['version']}: 영수증 없음(작업 실패 또는 취소)")
            continue
        statuses = Counter(run["status"] for run in receipt["runs"])
        counts.update(statuses)
        if len(receipt["runs"]) != job["runs"]:
            counts["missing"] += abs(job["runs"] - len(receipt["runs"]))
            failures.append(f"- {job['os']} {job['version']}: 실행 {len(receipt['runs'])}개, 계획 {job['runs']}개")
        cells = ", ".join(f"{status} {count}" for status, count in sorted(statuses.items())) or "실행 없음"
        rows.append(f"| {job['os']} | {job['version']} | {job['bundle']} | {cells} | {receipt['verdict']} "
                    f"| {'로컬 VM' if (job['os'], job['version']) in local else receipt.get('run_attempt') or '-'} |")
        for run in receipt["runs"]:
            if run["status"] not in PASSING:
                detail = run.get("reason") or "; ".join(run.get("violations", []))
                failures.append(f"- {job['os']} {job['version']} `{run['id']}`: {run['status']} — {detail}")
    byte_errors, candidate = integrity_gate(receipts, expected, require_expected=require_expected)
    failures += byte_errors
    return {"passed": not failures and bool(planned), "candidate": candidate,
            "counts": dict(sorted(counts.items())), "rows": rows, "failures": failures}


def summarize(planned: list[dict], receipts: list[dict], expected: str | None = None,
              require_expected: bool = False, origin: dict | None = None,
              local: frozenset = frozenset()) -> tuple[bool, str]:
    result = judge(planned, receipts, expected, require_expected, local)
    passed, candidate, failures = result["passed"], result["candidate"], result["failures"]
    lines = ["## 갱신 행렬 결과", "",
             f"- 판정: {'통과' if passed else '실패'}",
             f"- 후보: {candidate['package_version'] or '하나로 정해지지 않음'}, integrity {candidate['integrity'] or '-'}",
             f"- 출시 영수증 기대 integrity: {candidate['expected_integrity'] or '지정 안 함'}",
             *origin_lines(origin),
             "- 실행 수: " + ", ".join(f"{k} {v}" for k, v in result["counts"].items()), "",
             "| 운영체제 | 옛 버전 | 묶음 | 실행 결과 | 작업 판정 | 시도 |", "| --- | --- | --- | --- | --- | --- |",
             *result["rows"]]
    if failures:
        lines += ["", "### 통과하지 못한 항목", "", *failures[:200]]
    return passed, "\n".join(lines) + "\n"


def origin_lines(origin: dict | None) -> list[str]:
    """How the run was started. The byte gate above does not depend on it."""
    if not origin:
        return []
    lines = [f"- 시작: {origin.get('trigger') or '-'}, 요청 커밋 {origin.get('request_commit') or '-'}"]
    if origin.get("request_sha256"):
        lines.append(f"- 요청 파일 sha256: {origin['request_sha256']}")
    if origin.get("run_attempt"):
        lines.append(f"- 실행 시도: {origin['run_attempt']}")
    return lines


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plan", type=Path, required=True, help="matrix.py plan output")
    parser.add_argument("--receipts", type=Path, required=True)
    parser.add_argument("--summary", type=Path)
    parser.add_argument("--expected-integrity", help="sha512 SRI of the released umbrella tarball")
    parser.add_argument("--release-tarball", type=Path, help="umbrella tarball from the release candidate run")
    parser.add_argument("--release-receipt", type=Path, help="JSON with integrity or candidate.umbrella_integrity")
    parser.add_argument("--require-expected", action="store_true", help="stable gate: an expected integrity is mandatory")
    parser.add_argument("--trigger", help="workflow_dispatch or push")
    parser.add_argument("--request-commit", help="commit whose request started the run")
    parser.add_argument("--request-sha256", help="sha256 of the push request file")
    parser.add_argument("--run-attempt", help="GitHub run attempt number")
    parser.add_argument("--failures-json", type=Path,
                        help="write {passed, package_version, counts, failures} for the nightly issue")
    args = parser.parse_args(argv)
    planned = json.loads(args.plan.read_text(encoding="utf-8"))["include"]
    expected = expected_integrity(args.expected_integrity, args.release_tarball, args.release_receipt)
    origin = {"trigger": args.trigger, "request_commit": args.request_commit,
              "request_sha256": args.request_sha256, "run_attempt": args.run_attempt}
    origin = origin if any(origin.values()) else None
    receipts = load(args.receipts)
    passed, text = summarize(planned, receipts, expected, args.require_expected, origin)
    print(text)
    if args.failures_json:
        result = judge(planned, receipts, expected, args.require_expected)
        record = {"passed": result["passed"], "package_version": result["candidate"]["package_version"],
                  "counts": result["counts"], "failures": result["failures"]}
        args.failures_json.write_text(json.dumps(record, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    if args.summary:
        with args.summary.open("a", encoding="utf-8") as summary:
            summary.write(text)
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
