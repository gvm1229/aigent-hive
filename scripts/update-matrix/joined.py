#!/usr/bin/env python3
"""Join a GitHub run of the update matrix with cells of a local virtual machine (OV170-442).

    python scripts/update-matrix/joined.py compare --run-id 52126482772 --local <folder> --out <new folder>
    python scripts/update-matrix/joined.py verdict --run-id <id> --local <folder> --out <new folder> \\
        --expected-integrity <sha512 SRI>

`compare` proves that the virtual machine gives the same result as GitHub for the same cells; with
`--record` it saves that in local-vm.json. `verdict` refuses local receipts until it is saved.

`verdict` keeps every rule of aggregate.py and allows a local receipt only for a macOS cell that
GitHub never started for lack of a runner, in every attempt of the run. A cell that ran on GitHub
once, passed or failed, cannot be replaced. The rule in words: docs/architecture/update-matrix.md.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import aggregate  # noqa: E402
import matrix  # noqa: E402
import place  # noqa: E402

REPOSITORY = "gvm1229/aigent-hive"
WORKFLOW = ".github/workflows/update-matrix.yml"
NO_RUNNER = "The job was not acquired by Runner of type hosted even after multiple attempts"


def gh(*args: str) -> str:
    result = subprocess.run(["gh", *args], capture_output=True, text=True, encoding="utf-8", check=False)
    if result.returncode != 0:
        raise SystemExit(f"gh {' '.join(args[:3])} failed: {result.stderr.strip()[-400:]}")
    return result.stdout


def fetch(run_id: str, out: Path, repository: str = REPOSITORY, call=gh) -> dict:
    """Download plan and receipts of the run into `out/github`, and list its jobs of every attempt."""
    run = json.loads(call("api", f"repos/{repository}/actions/runs/{run_id}"))
    jobs = []
    for attempt in range(1, run["run_attempt"] + 1):
        page = json.loads(call("api", f"repos/{repository}/actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100"))
        if page["total_count"] != len(page["jobs"]):
            raise SystemExit(f"attempt {attempt} of run {run_id} has more jobs than one page")
        for job in page["jobs"]:
            messages = []
            if job["conclusion"] == "cancelled":
                notes = json.loads(call("api", f"repos/{repository}/check-runs/{job['id']}/annotations"))
                messages = [note["message"] for note in notes]
            jobs.append({"attempt": attempt, "id": job["id"], "name": job["name"], "conclusion": job["conclusion"],
                         "runner_id": job["runner_id"], "runner_name": job["runner_name"], "steps": len(job["steps"]),
                         "messages": messages})
    evidence = {"run_id": str(run["id"]), "path": run["path"], "status": run["status"], "head_sha": run["head_sha"],
                "attempts": run["run_attempt"], "url": run["html_url"], "jobs": jobs}
    out.mkdir(parents=True)
    (out / "github-jobs.json").write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")
    call("run", "download", str(run_id), "-R", repository, "-D", str(out / "github"),
         "-p", "update-matrix-plan", "-p", "update-matrix-receipt-*")
    return evidence


def load_plan(github: Path) -> list[dict]:
    return json.loads((github / "update-matrix-plan/update-matrix-plan.json").read_text(encoding="utf-8"))["include"]


def load_local(folder: Path) -> list[dict]:
    """Every local receipt. Two receipts of one cell are an error, never a choice."""
    found = [json.loads(path.read_text(encoding="utf-8")) for path in sorted(folder.rglob("receipt-*.json"))]
    if not found:
        raise SystemExit(f"no local receipt in {folder}")
    twice = [cell for cell, count in Counter((r["os"], r["version"]) for r in found).items() if count > 1]
    if twice:
        raise SystemExit("more than one local receipt for " + ", ".join(" ".join(cell) for cell in twice))
    return found


def job_name(job: dict) -> str:
    return f"{job['os']} {job['version']} ({job['bundle']}, {job['runs']} runs)"


def started_problem(job: dict, evidence: dict) -> str | None:
    """None only when no attempt of the run ever gave this cell a runner."""
    for attempt in range(1, evidence["attempts"] + 1):
        entries = [entry for entry in evidence["jobs"] if entry["attempt"] == attempt and entry["name"] == job_name(job)]
        if len(entries) != 1:
            return f"시도 {attempt}에 이 칸의 기록 {len(entries)}개"
        entry = entries[0]
        if entry["conclusion"] != "cancelled" or entry["runner_id"] or entry["runner_name"] or entry["steps"]:
            return f"시도 {attempt}에서 GitHub이 이 칸을 시작함(결과 {entry['conclusion']})"
        if NO_RUNNER not in entry["messages"]:
            return f"시도 {attempt}의 취소 이유가 실행기 부족이 아님"
    return None


def run_ids(receipt: dict) -> list[str]:
    return [run["id"] for run in receipt.get("runs", [])]


def local_problems(receipt: dict, settings: dict) -> list[str]:
    """Why one local receipt is not a full, proven pass of its cell."""
    where = receipt.get("place") or {}
    if where.get("kind") != place.LOCAL_VM:
        return ["로컬 VM 영수증이 아님"]
    problems = place.receipt_problems(where, settings)
    if receipt.get("os") != "macos":
        problems.append("macOS 칸이 아님")
    else:
        planned = matrix.runs_for(receipt["scope"], receipt["os"], receipt["version"], receipt["registry"])
        if run_ids(receipt) != [run.id for run in planned]:
            problems.append("실행 목록이 계획과 다름")
    if receipt.get("verdict") != "pass" or receipt.get("problems"):
        problems.append("통과한 영수증이 아님")
    return problems


def comparison_problem(settings: dict) -> str | None:
    """The virtual machine must have repeated a test-to-test cell and an old stable cell of GitHub."""
    problem = place.settings_problem(settings)
    if problem:
        return problem
    saved = settings.get("comparison")
    if not saved:
        return "GitHub과의 비교 결과가 local-vm.json에 없음"
    bundles = {matrix.bundle(version) for version in saved.get("cells", [])}
    if "T" not in bundles or len(bundles) < 2:
        return "비교 결과에 시험판 칸과 옛 정식판 칸이 모두 있어야 함"
    return None


def join_problems(planned: list[dict], github: list[dict], local: list[dict], evidence: dict, settings: dict,
                  digest: str) -> list[str]:
    """Why these receipts must not be joined. The rules for runs and bytes stay in aggregate.judge."""
    problem = comparison_problem(settings)
    found = [problem] if problem else []
    if (evidence["path"].split("@")[0], evidence["status"]) != (WORKFLOW, "completed"):
        found.append("끝난 갱신 행렬 실행이 아님")
    jobs = {(job["os"], job["version"]): job for job in planned}
    ran = {(receipt["os"], receipt["version"]) for receipt in github}
    for receipt in local:
        cell = (receipt["os"], receipt["version"])
        reasons = local_problems(receipt, settings)
        if cell not in jobs:
            reasons.append("계획에 없는 칸")
        else:
            started = started_problem(jobs[cell], evidence)
            reasons += [started] if started else []
        if cell in ran:
            reasons.append("GitHub 영수증이 이미 있는 칸")
        found += [f"{' '.join(cell)}: {reason}" for reason in reasons]
    for receipt in github:
        where = receipt.get("place") or {}
        if where.get("kind") != place.GITHUB or where.get("run_id") != evidence["run_id"]:
            found.append(f"{receipt['os']} {receipt['version']}: 이 GitHub 실행의 영수증이 아님")
    nonces = [(receipt.get("place") or {}).get("nonce_sha256") for receipt in local]
    if len(set(nonces)) != len(nonces):
        found.append("한 복제본에서 나온 영수증이 둘 이상")
    everything = github + local
    for label, wanted, values in (
            ("커밋이", {evidence["head_sha"]}, {(r.get("place") or {}).get("commit") for r in everything}),
            ("행렬 도구가", {digest}, {(r.get("place") or {}).get("scripts_sha256") for r in everything})):
        if values != wanted:
            found.append(f"{label} 서로 다름: {sorted(map(str, wanted | values))}")
    if len({(r["scope"], r["registry"]) for r in everything}) != 1:
        found.append("범위나 저장소 방식이 서로 다름")
    platforms: dict[str, set] = {}
    for receipt in everything:
        candidate = receipt.get("candidate") or {}
        platforms.setdefault(receipt["platform_package"], set()).add(
            (candidate.get("platform_integrity"), candidate.get("binary_sha256")))
    found += [f"{name} 묶음의 바이트가 서로 다름" for name, values in sorted(platforms.items()) if len(values) != 1]
    return [f"- {problem}" for problem in found]


def verdict(planned: list[dict], github: list[dict], local: list[dict], evidence: dict, settings: dict, digest: str,
            expected: str | None) -> tuple[bool, str]:
    """(passed, summary). The stable scope needs the integrity of the release, as on GitHub."""
    problems = join_problems(planned, github, local, evidence, settings, digest)
    stable = any(receipt["scope"] == "stable-full" for receipt in github + local)
    allowed = frozenset() if problems else frozenset((r["os"], r["version"]) for r in local)
    passed, text = aggregate.summarize(planned, github + local, expected, stable, local=allowed)
    passed = passed and not problems
    lines = ["# 합친 판정: " + ("통과" if passed else "실패"), "",
             f"- GitHub 실행: {evidence['url']} (시도 {evidence['attempts']}회, 커밋 {evidence['head_sha']})",
             "- 로컬 VM 칸: " + ", ".join(f"{r['os']} {r['version']}" for r in local),
             "- 로컬 VM 영수증이 증명하지 않는 것: GitHub이 보증하는 실행 출처"]
    for job in planned:
        if (job["os"], job["version"]) in allowed:
            links = [f"{evidence['url']}/job/{e['id']}" for e in evidence["jobs"] if e["name"] == job_name(job)]
            lines.append(f"- 실행기 부족으로 취소된 {job['os']} {job['version']}: " + ", ".join(links))
    if problems:
        lines += ["", "## 합칠 수 없는 이유", "", *problems]
    return passed, "\n".join(lines) + "\n\n" + text


def compare(github: list[dict], local: list[dict], settings: dict) -> list[str]:
    """Every difference between the local and the GitHub result of the same cells."""
    problem = place.settings_problem(settings)
    found = [problem] if problem else []
    by_cell = {(r["os"], r["version"]): r for r in github}
    for mine in local:
        label = f"{mine['os']} {mine['version']}"
        found += [f"{label}: {reason}" for reason in local_problems(mine, settings)]
        other = by_cell.get((mine["os"], mine["version"]))
        if other is None:
            found.append(f"{label}: GitHub 영수증 없음")
            continue
        if other["verdict"] != "pass":
            found.append(f"{label}: GitHub에서 통과하지 못한 칸")
        for key in ("scope", "registry", "platform_package"):
            if mine[key] != other[key]:
                found.append(f"{label}: {key} {mine[key]} ≠ {other[key]}")
        for key in ("package_version", "umbrella_integrity", "platform_integrity", "binary_sha256"):
            values = [(receipt.get("candidate") or {}).get(key) for receipt in (mine, other)]
            if None in values or values[0] != values[1]:
                found.append(f"{label}: 후보의 {key}가 다름")
        if run_ids(mine) != run_ids(other):
            found.append(f"{label}: 실행 목록이 다름")
        theirs = {run["id"]: run for run in other["runs"]}
        for run in mine["runs"]:
            before = theirs.get(run["id"], {})
            if (run["status"], run.get("reason")) != (before.get("status"), before.get("reason")):
                found.append(f"{label} {run['id']}: 로컬 {run['status']} {run.get('reason') or ''}, "
                             f"GitHub {before.get('status')} {before.get('reason') or ''}")
    return found


def main(argv=None, call=gh) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("compare", "verdict"):
        each = sub.add_parser(name)
        each.add_argument("--run-id", required=True, help="finished GitHub run of the update matrix")
        each.add_argument("--local", type=Path, required=True, help="output folder of local_vm.py")
        each.add_argument("--out", type=Path, required=True, help="folder that does not exist yet")
        each.add_argument("--repository", default=REPOSITORY)
        if name == "compare":
            each.add_argument("--record", action="store_true", help="save an equal result in local-vm.json")
        else:
            each.add_argument("--expected-integrity")
            each.add_argument("--release-tarball", type=Path)
    args = parser.parse_args(argv)
    if not re.fullmatch(r"[1-9][0-9]*", args.run_id) or args.out.exists():
        parser.error("--run-id needs a run number and --out must not exist yet")
    local, settings = load_local(args.local), place.load_settings()
    evidence = fetch(args.run_id, args.out, args.repository, call)
    github = aggregate.load(args.out / "github")
    if args.command == "verdict":
        expected = aggregate.expected_integrity(args.expected_integrity, args.release_tarball)
        passed, text = verdict(load_plan(args.out / "github"), github, local, evidence, settings,
                               place.scripts_digest(), expected)
        (args.out / "joined-verdict.md").write_text(text, encoding="utf-8")
        print(text)
        return 0 if passed else 1
    differences = compare(github, local, settings)
    print("\n".join(differences) if differences else f"같음: {', '.join(r['version'] for r in local)}")
    if not differences and args.record:
        candidate = local[0]["candidate"]
        settings["comparison"] = {"github_run": evidence["run_id"], "package_version": candidate["package_version"],
                                  "integrity": candidate["umbrella_integrity"], "cells": [r["version"] for r in local]}
        problem = comparison_problem(settings)
        if problem:
            raise SystemExit(problem)
        place.SETTINGS.write_text(json.dumps(settings, indent=2) + "\n", encoding="utf-8", newline="\n")
    return 1 if differences else 0


if __name__ == "__main__":
    sys.exit(main())
