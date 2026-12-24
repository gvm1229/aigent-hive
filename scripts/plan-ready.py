#!/usr/bin/env python3
"""List which open plan items can start now, and what each other open item waits for.

Read-only. Exit codes: 0 result printed, 1 invalid plan, 2 usage error.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from scripts.plan_state import PlanError, load_plan

GROUPS = {
    "ready": "지금 시작 가능",
    "waiting_items": "다른 항목 대기",
    "waiting_evidence": "외부 확인 대기",
    "user": "사용자 몫",
    "in_ledger": "작업자 자리 기록에 이미 있음(새로 시작 금지)",
}
STATE_GROUPS = {"awaiting-external-evidence": "waiting_evidence", "blocked": "waiting_evidence",
                "awaiting-user-authority": "user"}


class LedgerError(RuntimeError):
    """The slot ledger gave no usable answer."""


def hive_command():
    # npm also installs an extensionless shell script that Windows cannot start.
    names = ("hive.exe", "hive.cmd") if os.name == "nt" else ("hive",)
    return next((found for found in map(shutil.which, names) if found), None)


def slot_status(root, task):
    """One `hive session slot status` answer; `task` also finds finished tasks."""
    hive = hive_command()
    if hive is None:
        raise LedgerError("hive command not found")
    try:
        result = subprocess.run(
            [hive, "session", "slot", "status", "--target", str(root), "--task", task, "--output", "json"],
            capture_output=True, encoding="utf-8", errors="replace", timeout=30, check=False)
        answer = json.loads(result.stdout)
        record = answer["data"]["task"]
        if result.returncode or not isinstance(record["record"], str):
            raise LedgerError(f"slot status exit {result.returncode}: {answer.get('code')}")
        return record
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as error:
        raise LedgerError(f"slot status failed: {type(error).__name__}") from error


def read_ledger(root, idents, status=slot_status):
    """Ledger record per task ID. All or nothing: a partial answer could hide a running task."""
    with ThreadPoolExecutor(max_workers=8) as pool:
        return dict(zip(idents, pool.map(lambda ident: status(root, ident), idents)))


def workable(item):
    """Open items whose next step belongs to an agent."""
    return item.state != "complete" and item.state not in STATE_GROUPS


def classify(plan, ledger):
    """Put every open item in exactly one group, in plan order, each with its reason."""
    groups = {name: [] for name in GROUPS}

    def still_open(idents):
        return [{"id": ident, "state": plan.criteria[ident].state} for ident in idents
                if plan.criteria[ident].state != "complete"]

    for item in plan.criteria.values():
        if item.state == "complete":
            continue
        start, finish = still_open(item.dependencies), still_open(item.completes_after)
        record = ledger.get(item.id, {})
        outcome = record.get("outcome")
        if not workable(item):
            group, reason = STATE_GROUPS[item.state], item.reason
        elif record.get("record") == "reserved":
            group, reason = "in_ledger", f"작업자 상태 {outcome}"
        elif record.get("record") in ("done", "trimmed") and outcome == "done":
            group = "in_ledger"
            reason = "작업자 종료. 계획의 상태 줄을 확인 대기나 완료로 갱신 필요"
        elif start:
            group, reason = "waiting_items", "시작 전 조건 미완료"
        else:
            group, reason = "ready", "시작 전 조건 모두 완료"
            if outcome in ("failed", "cancelled"):
                reason += f". 직전 작업자 결과 {outcome}"
        groups[group].append({
            "id": item.id, "title": item.title, "state": item.state, "fragment": item.fragment,
            "owner": item.owner, "reason": reason, "waits_for": start, "completes_after": finish})
    return groups


def text(plan, groups, ledger):
    def names(entries):
        return ", ".join(f"{entry['id']}({entry['state']})" for entry in entries)

    lines = [f"계획 {plan.version}: 열린 항목 {sum(map(len, groups.values()))}개"]
    if ledger["status"] != "read":
        lines.append(f"주의: 작업자 자리 기록 미확인({ledger['reason']}). 이미 실행 중인 항목이 섞일 수 있음")
    for name, label in GROUPS.items():
        lines += ["", f"{label}: {len(groups[name])}개"]
        for entry in groups[name]:
            lines.append(f"- {entry['id']} {entry['title']}")
            lines.append(f"  이유: {entry['reason']}")
            if entry["owner"]:
                lines.append(f"  담당: {entry['owner']}")
            if entry["waits_for"]:
                lines.append(f"  먼저 완료: {names(entry['waits_for'])}")
            if entry["completes_after"]:
                lines.append(f"  완료 표시 전 필요: {names(entry['completes_after'])}")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--output", choices=("text", "json"), default="text")
    parser.add_argument("--no-ledger", action="store_true", help="do not read the worker slot ledger")
    args = parser.parse_args()
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    try:
        plan = load_plan(args.root)
    except (PlanError, OSError) as error:
        print(json.dumps({"status": "invalid", "message": str(error)}, ensure_ascii=False))
        return 1
    records, ledger = {}, {"status": "skipped", "reason": "--no-ledger"}
    if not args.no_ledger:
        try:
            records = read_ledger(plan.root, [item.id for item in plan.criteria.values() if workable(item)])
            ledger = {"status": "read", "reason": None}
        except LedgerError as error:
            ledger = {"status": "unavailable", "reason": str(error)}
    groups = classify(plan, records)
    if args.output == "json":
        print(json.dumps({"status": "ok", "version": plan.version, "ledger": ledger,
                          "counts": {name: len(items) for name, items in groups.items()},
                          "groups": groups, "warnings": plan.warnings}, ensure_ascii=False))
    else:
        print(text(plan, groups, ledger))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
