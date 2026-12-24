#!/usr/bin/env python3
"""Use the result of the full CI run that every push to `develop` starts.

Pull requests run only the tests related to their files, so the full run after the merge
is the proof that everything passes.

- require: exit 0 only when the full run of exactly this commit passed. release.yml calls
  it before it builds a numbered test.
- report: keep one GitHub issue open while the full run fails. A failure creates or updates
  it; a pass of a commit that contains every reported failing commit closes it.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys

BRANCH = "develop"
WORKFLOW = "ci.yml"
GATE = "Develop push gate"
LABEL = "develop-full-run"
TITLE = "develop 전체 시험 실패: 고치기 전 시험판 게시 금지"
MAX_JOBS = 40
# The two line forms that this script writes for a failing commit.
FAILED_COMMIT = re.compile(r"^(?:- 커밋|새 실패): `([0-9a-f]{40})`", re.MULTILINE)


class ApiError(RuntimeError):
    """GitHub did not answer, so nothing is proved."""


def gh(path: str, method: str = "GET", payload: dict | None = None):
    command = ["gh", "api", "-X", method, path]
    if payload is not None:
        command += ["--input", "-"]
    done = subprocess.run(command, input=json.dumps(payload) if payload is not None else None,
                          capture_output=True, encoding="utf-8", check=False)
    if done.returncode:
        raise ApiError(f"{method} {path}: {done.stderr.strip()[:300]}")
    return json.loads(done.stdout) if done.stdout.strip() else None


def jobs_of(api, repository: str, run_id: int) -> list[dict]:
    jobs: list[dict] = []
    while True:
        page = len(jobs) // 100 + 1
        batch = api(f"repos/{repository}/actions/runs/{run_id}/jobs?filter=latest&per_page=100&page={page}")["jobs"]
        jobs += batch
        if len(batch) < 100:
            return jobs


def judge(sha: str, runs: list[dict], jobs_for) -> tuple[bool, str]:
    """Return (passed, reason) for the newest full run of exactly this commit."""
    runs = [run for run in runs if run.get("head_sha") == sha and run.get("event") == "push"
            and run.get("head_branch") == BRANCH]
    if not runs:
        return False, f"no full run of {sha} on {BRANCH}"
    run = max(runs, key=lambda item: item["id"])
    where = f"{run.get('html_url')} (attempt {run.get('run_attempt')})"
    if run.get("status") != "completed":
        return False, f"the full run has not finished: {where}"
    if run.get("conclusion") != "success":
        return False, f"the full run ended as {run.get('conclusion')}: {where}"
    gate = [job.get("conclusion") for job in jobs_for(run["id"]) if job.get("name") == GATE]
    if gate != ["success"]:
        return False, f"'{GATE}' did not pass: {where}"
    return True, f"the full run passed: {where}"


def require(repository: str, sha: str, api=gh) -> tuple[bool, str]:
    runs = api(f"repos/{repository}/actions/workflows/{WORKFLOW}/runs"
               f"?head_sha={sha}&event=push&branch={BRANCH}&per_page=100")["workflow_runs"]
    return judge(sha, runs, lambda run_id: jobs_of(api, repository, run_id))


def body(sha: str, run_url: str, run_id: int, failed: list[dict]) -> str:
    rows = [f"- [{job['name']}]({job.get('html_url')}): `{job['conclusion']}`" for job in failed[:MAX_JOBS]]
    if len(failed) > MAX_JOBS:
        rows.append(f"- 나머지 {len(failed) - MAX_JOBS}개: 실행 화면 참조")
    return "\n".join([
        f"- 커밋: `{sha}`", f"- 실행: {run_url}", "", "### 통과하지 못한 작업", "",
        *(rows or ["- 작업 목록 없음: 실행 화면 참조"]), "", "### 다음 할 일", "",
        f"- 일시적 실패(실행기 부족·취소): `gh run rerun {run_id} --failed`",
        "- 실제 실패: `develop`에서 새 브랜치로 수정. PR의 관련 시험 선택이 이 실패를 놓쳤다면"
        " `tests/conformance/test-links.json`의 연결도 추가",
        "- 고친 커밋의 전체 실행이 통과하면 이 글은 자동으로 닫힘",
        "", "이 글이 열린 동안 시험판 게시 금지. `release.yml`도 해당 커밋의 전체 통과를 확인", ""])


def failed_commits(api, repository: str, issue: dict) -> set[str]:
    texts, page = [issue.get("body") or ""], 1
    while True:
        batch = api(f"repos/{repository}/issues/{issue['number']}/comments?per_page=100&page={page}")
        texts += [comment.get("body") or "" for comment in batch]
        if len(batch) < 100:
            return set(FAILED_COMMIT.findall("\n".join(texts)))
        page += 1


def contains(api, repository: str, sha: str, older: str) -> bool:
    return api(f"repos/{repository}/compare/{older}...{sha}")["status"] in ("ahead", "identical")


def report(repository: str, sha: str, run_id: int, run_url: str, passed: bool, api=gh) -> str:
    found = api(f"repos/{repository}/issues?labels={LABEL}&state=open&per_page=100")
    issues = sorted((issue for issue in found if "pull_request" not in issue), key=lambda issue: issue["number"])
    numbers = [issue["number"] for issue in issues]
    if passed:
        if not numbers:
            return "the full run passed and no issue is open"
        # Waiting for the newest commit would keep the issue open for as long as merges continue.
        failures = set().union(*(failed_commits(api, repository, issue) for issue in issues))
        if not failures:
            return "the full run passed, but the open issue names no failing commit"
        if not all(contains(api, repository, sha, older) for older in sorted(failures)):
            return "the full run passed, but this commit does not contain every reported failing commit"
        for number in numbers:
            api(f"repos/{repository}/issues/{number}/comments", "POST", {"body": f"전체 통과: `{sha}` {run_url}"})
            api(f"repos/{repository}/issues/{number}", "PATCH", {"state": "closed", "state_reason": "completed"})
        return f"closed issue {numbers[0]}"
    failed = [job for job in jobs_of(api, repository, run_id)
              if job.get("conclusion") not in ("success", "skipped", "neutral", None) and job.get("name") != GATE]
    text = body(sha, run_url, run_id, failed)
    # The next failure replaces the issue text, so a comment keeps each failing commit.
    record = {"body": f"새 실패: `{sha}` {run_url}"}
    if numbers:
        api(f"repos/{repository}/issues/{numbers[0]}", "PATCH", {"body": text})
        api(f"repos/{repository}/issues/{numbers[0]}/comments", "POST", record)
        return f"updated issue {numbers[0]}"
    try:
        api(f"repos/{repository}/labels", "POST", {"name": LABEL, "color": "d73a4a",
                                                  "description": "The full CI run of develop fails"})
    except ApiError:
        pass  # The label exists already. A label that is really missing fails the next call.
    created = api(f"repos/{repository}/issues", "POST", {"title": TITLE, "body": text, "labels": [LABEL]})
    api(f"repos/{repository}/issues/{created['number']}/comments", "POST", record)
    return f"created issue {created['number']}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("require", "report"):
        command = commands.add_parser(name)
        command.add_argument("--repository", default=os.environ.get("GITHUB_REPOSITORY"))
        command.add_argument("--sha", required=True)
    command.add_argument("--run-id", type=int, required=True)
    command.add_argument("--run-url", required=True)
    command.add_argument("--gate-result", required=True)
    args = parser.parse_args(argv)
    try:
        if args.command == "require":
            passed, message = require(args.repository, args.sha)
        else:
            passed, message = True, report(args.repository, args.sha, args.run_id, args.run_url,
                                           args.gate_result == "success")
    except ApiError as error:
        passed, message = False, str(error)
    print(f"develop-full-run: {'PASS' if passed else 'FAIL'} {message}", file=sys.stdout if passed else sys.stderr)
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
