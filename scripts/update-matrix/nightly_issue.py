#!/usr/bin/env python3
"""Open or update the one GitHub issue for a failed nightly update matrix.

The workflow's `report` job runs this only for a nightly run whose plan or verdict failed or
was cancelled. It reads the verdict record from `aggregate.py --failures-json` (absent when no
verdict ran) and writes one issue labelled `update-matrix`: a new issue when none is open, else
the open issue's body is replaced and a comment links the new run.

The repository is public. The issue carries only the candidate version, run link, run counts
and the failing cells. Absolute paths become `<path>`, token-shaped strings become
`<redacted>`, and the list sits in a code block so no mention or link is live.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

LABEL = "update-matrix"
TITLE = "갱신 행렬 밤 실행 실패"
MAX_LINES = 50
MAX_CHARS = 300
DOC = "docs/architecture/update-matrix.md"

TOKEN = re.compile(
    r"gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|npm_[A-Za-z0-9]{20,}"
    r"|xox[abprs]-[A-Za-z0-9-]{10,}|sk-[A-Za-z0-9_-]{20,}"
    r"|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]+"
    r"|(?i:(?:token|password|secret|authorization|bearer)[\"']?\s*[:=]\s*[\"']?)[^\s\"',;]+"
)
WINDOWS_PATH = re.compile(r"(?<![\w])[A-Za-z]:[\\/][^\s`'\"<>|]*")
POSIX_PATH = re.compile(r"(?<![\w.:/~<])/(?:[\w.@+-]+/)+[\w.@+-]*")


def sanitize(text: str) -> str:
    """One line with no secret-shaped value, no absolute path and no code fence."""
    text = TOKEN.sub("<redacted>", text)
    text = WINDOWS_PATH.sub("<path>", text)
    text = POSIX_PATH.sub("<path>", text)
    text = " ".join(text.split()).replace("```", "'''")
    return text if len(text) <= MAX_CHARS else text[: MAX_CHARS - 1] + "…"


def body(record: dict | None, run_url: str, run_id: str, package_version: str, doc_url: str) -> str:
    version = (record or {}).get("package_version") or package_version or "알 수 없음"
    lines = [f"<!-- {LABEL}-nightly -->", f"## {TITLE}", "",
             f"- 후보: `{sanitize(version)}`", f"- 실행: {run_url}"]
    if record is None:
        lines += ["- 판정: 없음(계획 단계 실패 또는 취소, 칸 실행 없음)"]
    else:
        counts = ", ".join(f"{sanitize(str(k))} {int(v)}" for k, v in (record.get("counts") or {}).items())
        failures = [sanitize(str(line)) for line in record.get("failures") or []]
        lines += ["- 판정: 실패", f"- 실행 수: {counts or '-'}", "", "### 통과하지 못한 칸", "", "```text",
                  *failures[:MAX_LINES], "```"]
        if len(failures) > MAX_LINES:
            lines.append(f"- 나머지 {len(failures) - MAX_LINES}줄: 실행 요약 참조")
    lines += ["", "### 다음 할 일", "",
              f"- 일시적 실패(실행기 부족·취소): `gh run rerun {run_id} --failed`",
              "- 실제 실패: 칸별 영수증(`update-matrix-receipt-*` 묶음) 확인 뒤 수정",
              "- 다음 통과 확인 뒤 이 글 닫기. 같은 시험판의 밤 재실행은 판정 한 번 뒤 중단",
              "", f"[갱신 행렬 문서]({doc_url})"]
    return "\n".join(lines) + "\n"


def gh(args: list[str], payload: dict | None = None, runner=subprocess.run) -> subprocess.CompletedProcess:
    command = ["gh", "api", *args]
    if payload is not None:
        command += ["--input", "-"]
    return runner(command, input=json.dumps(payload) if payload is not None else None,
                  capture_output=True, text=True, check=False)


def publish(repository: str, text: str, run_url: str, runner=subprocess.run) -> str:
    """Create or update the open labelled issue; return what was done."""
    # The label may already exist (422); a missing label only fails the create below.
    gh([f"repos/{repository}/labels"], {"name": LABEL, "color": "d73a4a",
                                       "description": "Nightly update matrix failure"}, runner)
    found = gh(["-X", "GET", f"repos/{repository}/issues", "-f", f"labels={LABEL}", "-f", "state=open",
                "-f", "per_page=100"], runner=runner)
    if found.returncode != 0:
        raise SystemExit(f"cannot list issues: {found.stderr.strip()[:300]}")
    issues = sorted((i for i in json.loads(found.stdout) if "pull_request" not in i), key=lambda i: i["number"])
    if issues:
        number = issues[0]["number"]
        for args, payload in (([f"repos/{repository}/issues/{number}", "-X", "PATCH"], {"body": text}),
                              ([f"repos/{repository}/issues/{number}/comments"], {"body": f"새 실패: {run_url}"})):
            done = gh(args, payload, runner)
            if done.returncode != 0:
                raise SystemExit(f"cannot update issue #{number}: {done.stderr.strip()[:300]}")
        return f"updated #{number}"
    made = gh([f"repos/{repository}/issues"], {"title": TITLE, "body": text, "labels": [LABEL]}, runner)
    if made.returncode != 0:
        raise SystemExit(f"cannot create issue: {made.stderr.strip()[:300]}")
    return f"created #{json.loads(made.stdout)['number']}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--result", type=Path, help="aggregate.py --failures-json output; absent when no verdict ran")
    parser.add_argument("--repository", required=True, help="owner/name")
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--server-url", default="https://github.com")
    parser.add_argument("--package-version", default="")
    parser.add_argument("--dry-run", action="store_true", help="print the issue body only")
    args = parser.parse_args(argv)
    record = None
    if args.result and args.result.is_file():
        record = json.loads(args.result.read_text(encoding="utf-8"))
        if record.get("passed"):
            print("verdict passed; no issue")
            return 0
    site = f"{args.server_url}/{args.repository}"
    run_url = f"{site}/actions/runs/{args.run_id}"
    text = body(record, run_url, args.run_id, args.package_version, f"{site}/blob/develop/{DOC}")
    if args.dry_run:
        print(text)
        return 0
    print(publish(args.repository, text, run_url))
    return 0


if __name__ == "__main__":
    sys.exit(main())
