#!/usr/bin/env python3
"""Tell the maintainer, through one GitHub issue per weekly job, that a pull request is needed.

GitHub Actions may not create pull requests in this repository
(docs/decisions/actions-pr-permission-off.md). A weekly job therefore pushes a branch and this
script keeps one labelled issue per job: open means "a pull request or a repair is needed",
no open issue means nothing to do. The script never creates, approves or merges a pull request.

  open-pr    print the number of the open pull request for the job's branch, or nothing
  changed    open the job's issue, or refresh it and add a reminder comment
  unchanged  close the job's issue, because develop already has the result
  failed     open the job's issue, or comment on it, with a link to the failed run
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

LABEL = "sync-pr-needed"
LABEL_TEXT = "예약 작업의 변경이나 실패가 처리를 기다림"
BASE = "develop"
MAX_BODY = 60_000
JOBS = {
    "upstream-sync": ("build/upstream-sync", "상류 원본 주간 동기화"),
    "role-models-sync": ("build/role-models-sync", "역할 기본 모델 표 주간 동기화"),
    "model-table-renew": ("build/model-table-renew", "모델 표 만료 전 갱신"),
}


def gh(*arguments: str, text: str | None = None) -> str:
    result = subprocess.run(["gh", *arguments], input=text, capture_output=True, text=True,
                            encoding="utf-8", timeout=120)
    if result.returncode:
        raise RuntimeError(f"gh {' '.join(arguments[:2])} failed: {result.stderr.strip()}")
    return result.stdout.strip()


def repository() -> str:
    return os.environ["GITHUB_REPOSITORY"]


def run_url() -> str:
    server = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
    return f"{server}/{repository()}/actions/runs/{os.environ['GITHUB_RUN_ID']}"


def issue_title(job: str) -> str:
    return f"[예약 작업] {JOBS[job][1]}: 처리 필요"


def open_issue(job: str) -> int | None:
    """Find this job's open issue. Outsiders can copy a title but cannot set the label."""
    found = json.loads(gh("issue", "list", "--repo", repository(), "--state", "open", "--label", LABEL,
                          "--limit", "100", "--json", "number,title") or "[]")
    numbers = [item["number"] for item in found if item["title"] == issue_title(job)]
    return min(numbers) if numbers else None


def open_pull_request(job: str) -> int | None:
    # `--head` also matches a fork's branch of the same name, so forks are dropped.
    found = json.loads(gh("pr", "list", "--repo", repository(), "--state", "open", "--base", BASE,
                          "--head", JOBS[job][0], "--json", "number,isCrossRepository") or "[]")
    numbers = [item["number"] for item in found if not item["isCrossRepository"]]
    return min(numbers) if numbers else None


def create_issue(job: str, body: str) -> None:
    gh("label", "create", LABEL, "--repo", repository(), "--force", "--color", "D93F0B",
       "--description", LABEL_TEXT)
    gh("issue", "create", "--repo", repository(), "--title", issue_title(job), "--label", LABEL,
       "--assignee", repository().split("/")[0], "--body-file", "-", text=body)


def changed_body(job: str, summary: str, pull_request: int | None) -> str:
    branch, _ = JOBS[job]
    if pull_request:
        action = (f"PR #{pull_request} 검토와 `{BASE}` 병합 필요. 열린 PR의 작업을 지우지 않도록 "
                  f"`{branch}` 브랜치는 그대로 둠. 이후 변경은 병합 뒤 다음 실행에서 반영")
    else:
        action = (f"`{branch}` 브랜치로 `{BASE}` 대상 PR 생성 필요: "
                  f"[PR 만들기](https://github.com/{repository()}/compare/{BASE}...{branch}?expand=1)")
    body = (f"## 할 일\n\n{action}\n\n- 실행 기록: {run_url()}\n"
            f"- 병합 뒤 다음 실행이 이 이슈를 자동으로 닫음\n\n## 바뀐 내용\n\n{summary.strip()}\n")
    return body if len(body) <= MAX_BODY else body[:MAX_BODY] + "\n\n(길어서 줄임. 전체 내용은 실행 기록)\n"


def changed(job: str, summary: str) -> str:
    pull_request = open_pull_request(job)
    body = changed_body(job, summary, pull_request)
    number = open_issue(job)
    if number is None:
        create_issue(job, body)
        return "issue-created"
    gh("issue", "edit", str(number), "--repo", repository(), "--body-file", "-", text=body)
    # GitHub sends no notification for an edited body, so a comment is the weekly reminder.
    waiting = f"PR #{pull_request} 병합" if pull_request else "PR 생성"
    gh("issue", "comment", str(number), "--repo", repository(), "--body-file", "-",
       text=f"아직 {waiting} 대기 중. 최신 내용은 본문 참고. 실행 기록: {run_url()}")
    return "issue-refreshed"


def unchanged(job: str) -> str:
    number = open_issue(job)
    if number is None:
        return "nothing-to-do"
    gh("issue", "close", str(number), "--repo", repository(), "--comment",
       f"`{BASE}`에 반영할 변경 없음. 실행 기록: {run_url()}")
    return "issue-closed"


def failed(job: str) -> str:
    text = f"예약 작업 실패. 원인 확인과 수정 필요. 실행 기록: {run_url()}"
    number = open_issue(job)
    if number is None:
        create_issue(job, f"## 할 일\n\n{text}\n\n- 다음 실행이 성공하고 변경이 없으면 자동으로 닫음\n")
        return "issue-created"
    gh("issue", "comment", str(number), "--repo", repository(), "--body-file", "-", text=text)
    return "issue-commented"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=("open-pr", "changed", "unchanged", "failed"))
    parser.add_argument("--job", required=True, choices=sorted(JOBS))
    parser.add_argument("--body-file", type=Path, help="summary of the change (action changed)")
    args = parser.parse_args(argv)
    if (args.action == "changed") != (args.body_file is not None):
        parser.error("--body-file belongs to, and is required by, the action changed")
    try:
        if args.action == "open-pr":
            print(open_pull_request(args.job) or "")
        elif args.action == "changed":
            print(changed(args.job, args.body_file.read_text(encoding="utf-8")))
        elif args.action == "unchanged":
            print(unchanged(args.job))
        else:
            print(failed(args.job))
    except (RuntimeError, OSError, subprocess.TimeoutExpired, KeyError) as error:
        print(f"sync-notice: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
