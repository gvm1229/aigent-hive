#!/usr/bin/env python3
"""Collect update-matrix receipts into one table and one verdict.

The verdict passes only when every planned job left a receipt and every run is `pass` or
`not-applicable`. `unprovable`, `arrange-failed`, `fail`, and a missing receipt all fail.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter
from pathlib import Path

PASSING = {"pass", "not-applicable"}


def load(receipts: Path) -> list[dict]:
    return [json.loads(p.read_text(encoding="utf-8")) for p in sorted(receipts.rglob("*.json"))
            if p.name.startswith("receipt-")]


def summarize(planned: list[dict], receipts: list[dict]) -> tuple[bool, str]:
    by_job = {(r["os"], r["version"]): r for r in receipts}
    counts: Counter[str] = Counter()
    rows, failures = [], []
    for job in planned:
        receipt = by_job.get((job["os"], job["version"]))
        if receipt is None:
            counts["missing"] += job["runs"]
            rows.append(f"| {job['os']} | {job['version']} | {job['bundle']} | 영수증 없음 | - |")
            failures.append(f"- {job['os']} {job['version']}: 영수증 없음(작업 실패 또는 취소)")
            continue
        statuses = Counter(run["status"] for run in receipt["runs"])
        counts.update(statuses)
        if len(receipt["runs"]) != job["runs"]:
            counts["missing"] += abs(job["runs"] - len(receipt["runs"]))
            failures.append(f"- {job['os']} {job['version']}: 실행 {len(receipt['runs'])}개, 계획 {job['runs']}개")
        cells = ", ".join(f"{status} {count}" for status, count in sorted(statuses.items()))
        rows.append(f"| {job['os']} | {job['version']} | {job['bundle']} | {cells} | {receipt['verdict']} |")
        for run in receipt["runs"]:
            if run["status"] not in PASSING:
                detail = run.get("reason") or "; ".join(run.get("violations", [])[:4])
                failures.append(f"- {job['os']} {job['version']} `{run['id']}`: {run['status']} — {detail}")
    passed = not failures and bool(planned)
    lines = ["## 갱신 행렬 결과", "",
             f"- 판정: {'통과' if passed else '실패'}",
             "- 실행 수: " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items())), "",
             "| 운영체제 | 옛 버전 | 묶음 | 실행 결과 | 작업 판정 |", "| --- | --- | --- | --- | --- |", *rows]
    if failures:
        lines += ["", "### 통과하지 못한 실행", "", *failures[:200]]
    return passed, "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plan", type=Path, required=True, help="matrix.py plan output")
    parser.add_argument("--receipts", type=Path, required=True)
    parser.add_argument("--summary", type=Path)
    args = parser.parse_args(argv)
    planned = json.loads(args.plan.read_text(encoding="utf-8"))["include"]
    passed, text = summarize(planned, load(args.receipts))
    print(text)
    if args.summary:
        with args.summary.open("a", encoding="utf-8") as summary:
            summary.write(text)
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
