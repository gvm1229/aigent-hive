#!/usr/bin/env python3
"""Re-run a finished CI run whose jobs were lost because no runner picked them up.

GitHub marks a job "cancelled" with the annotation "The job was not acquired by
Runner of type hosted even after multiple attempts" when no hosted runner takes it
(seen on macOS). This script re-runs the failed and cancelled jobs of such a run,
and does nothing when:

- any other job failed or timed out (a real failure must stay red),
- any job was cancelled for another reason (a newer push, a person),
- a newer run exists for the same branch and event (the old run is superseded),
- the run has already been attempted MAX_ATTEMPTS times.

The merge gate job only reports other jobs' results, so its failure is ignored.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.parse
import urllib.request

MAX_ATTEMPTS = 3  # the first attempt and at most two re-runs
RUNNER_LOSS = "was not acquired by Runner"
GATE_JOBS = frozenset({"Protected merge gate", "Develop push gate"})


def decide(run: dict, jobs: list[dict], annotations: dict[int, list[str]], latest_run_id: int | None) -> tuple[bool, str]:
    """Return (rerun, reason). Pure function of the API data, for tests."""
    if run.get("status") != "completed":
        return False, "run is not completed"
    if run.get("conclusion") == "success":
        return False, "run succeeded"
    attempt = int(run.get("run_attempt") or 1)
    if attempt >= MAX_ATTEMPTS:
        return False, f"attempt {attempt} reached the limit of {MAX_ATTEMPTS}"
    if latest_run_id is not None and latest_run_id != run["id"]:
        return False, f"superseded by run {latest_run_id}"
    lost = []
    for job in jobs:
        name, conclusion = job.get("name", ""), job.get("conclusion")
        if conclusion in ("success", "skipped", "neutral", None):
            continue
        if conclusion == "failure" and name in GATE_JOBS:
            continue
        if conclusion == "cancelled":
            messages = annotations.get(job["id"], [])
            if any(RUNNER_LOSS in message for message in messages):
                lost.append(name)
                continue
            return False, f"job cancelled for another reason: {name}"
        return False, f"job {conclusion}: {name}"
    if not lost:
        return False, "no job lost its runner"
    return True, "runner not acquired: " + ", ".join(lost)


class GitHub:
    def __init__(self, repository: str, token: str, api: str = "https://api.github.com"):
        self.base = f"{api}/repos/{repository}"
        self.token = token

    def request(self, path: str, method: str = "GET"):
        request = urllib.request.Request(self.base + path, method=method, headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {self.token}",
            "X-GitHub-Api-Version": "2022-11-28",
        })
        with urllib.request.urlopen(request, timeout=60) as response:
            body = response.read()
        return json.loads(body) if body else None

    def jobs(self, run_id: int) -> list[dict]:
        jobs, page = [], 1
        while True:
            batch = self.request(f"/actions/runs/{run_id}/jobs?filter=latest&per_page=100&page={page}")["jobs"]
            jobs.extend(batch)
            if len(batch) < 100:
                return jobs
            page += 1

    def annotations(self, job_id: int) -> list[str]:
        return [item.get("message", "") for item in self.request(f"/check-runs/{job_id}/annotations?per_page=100")]

    def latest_run_id(self, run: dict) -> int | None:
        query = urllib.parse.urlencode({"branch": run["head_branch"], "event": run["event"], "per_page": 1})
        runs = self.request(f"/actions/workflows/{run['workflow_id']}/runs?{query}")["workflow_runs"]
        return runs[0]["id"] if runs else None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--run-id", type=int, required=True)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--summary", default=os.environ.get("GITHUB_STEP_SUMMARY"))
    args = parser.parse_args(argv)
    github = GitHub(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_TOKEN"])
    run = github.request(f"/actions/runs/{args.run_id}")
    jobs = github.jobs(args.run_id)
    annotations = {job["id"]: github.annotations(job["id"]) for job in jobs if job.get("conclusion") == "cancelled"}
    rerun, reason = decide(run, jobs, annotations, github.latest_run_id(run))
    action = "re-run failed and cancelled jobs" if rerun else "no re-run"
    print(f"run {args.run_id} attempt {run.get('run_attempt')}: {action} ({reason})")
    if rerun and not args.dry_run:
        github.request(f"/actions/runs/{args.run_id}/rerun-failed-jobs", method="POST")
    if args.summary:
        with open(args.summary, "a", encoding="utf-8") as stream:
            stream.write(f"### CI runner-loss retry\n\n- run: {run.get('html_url')}\n"
                         f"- attempt: {run.get('run_attempt')}\n- action: {action}\n- reason: {reason}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
