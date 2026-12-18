#!/usr/bin/env python3
"""Resolve and validate one update-matrix request.

A run starts three ways: a manual `workflow_dispatch` (inputs), a push to a
`test/update-matrix-run/**` branch that carries `.github/update-matrix-request.json`
(GitHub only dispatches workflows that exist on the default branch), or the nightly
`schedule` (the `nightly` tier against the published npm `test` tag). All go through the
same rules here, so the trigger cannot loosen what a run may ask for. Unknown keys and
malformed values fail before any cell starts.

A nightly skips quietly (`skip=true`) when the `test` tag is not a numbered test, or when a
`nightly` run already left a verdict marker artifact for that version.

`--start-nightly` starts the nightly tier by hand through the push path: it commits only the
request file on top of `origin/develop` and pushes it to a new `test/update-matrix-run/` branch,
without touching the working tree.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from matrix import REGISTRIES, SCOPES  # noqa: E402

KEYS = ("scope", "registry", "package_version", "candidate_run_id", "previous_test_version",
        "versions", "expected_integrity", "release_run_id")
REQUIRED = ("scope", "package_version")
DEFAULTS = {"registry": "public-test"}
PUSH_BRANCH_PREFIX = "refs/heads/test/update-matrix-run/"
REQUEST_PATH = ".github/update-matrix-request.json"
NIGHTLY = {"scope": "nightly", "registry": "public-test"}
SOURCE = Path(__file__).resolve().parents[2]
ROOT = SOURCE  # git work directory of --start-nightly; tests point it elsewhere

PACKAGE = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-test\.[1-9][0-9]*)?")
TEST_PACKAGE = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-test\.[1-9][0-9]*")
VERSIONS = re.compile(r"[0-9.,\ ]+")
INTEGRITY = re.compile(r"sha512-[A-Za-z0-9+/]{86}==")
RUN_ID = re.compile(r"[1-9][0-9]*")


class RequestError(ValueError):
    pass


def from_file(path: Path) -> tuple[dict[str, str], str]:
    """Values and sha256 of a committed request file."""
    if not path.is_file():
        raise RequestError(f"push run needs {path.as_posix()}")
    raw = path.read_bytes()
    try:
        data = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise RequestError(f"request file is not UTF-8 JSON: {error}") from error
    if not isinstance(data, dict):
        raise RequestError("request file must be one JSON object")
    unknown = sorted(set(data) - set(KEYS))
    if unknown:
        raise RequestError(f"unknown request keys: {', '.join(unknown)}")
    for key, value in data.items():
        if not isinstance(value, str):
            raise RequestError(f"{key} must be a string")
    return dict(data), hashlib.sha256(raw).hexdigest()


def from_inputs(env: dict[str, str]) -> dict[str, str]:
    return {key: env.get(f"INPUT_{key.upper()}", "") for key in KEYS}


def npm_test_tag(runner=subprocess.run) -> str:
    npm = "npm.cmd" if os.name == "nt" else "npm"
    result = runner([npm, "view", "aigent-hive", "dist-tags.test", "--registry", "https://registry.npmjs.org"],
                    capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise RequestError("cannot read the npm test tag")
    return result.stdout.strip()


def validate(values: dict[str, str], test_tag=npm_test_tag) -> dict[str, str]:
    """Normalized values, or RequestError. Same rules for every trigger."""
    resolved = {key: (values.get(key) or DEFAULTS.get(key, "")).strip() for key in KEYS}
    for key in REQUIRED:
        if not resolved[key]:
            raise RequestError(f"{key} is required")
    if resolved["scope"] not in SCOPES:
        raise RequestError(f"scope must be one of {', '.join(SCOPES)}")
    if resolved["registry"] not in REGISTRIES:
        raise RequestError(f"registry must be one of {', '.join(sorted(REGISTRIES))}")
    if not PACKAGE.fullmatch(resolved["package_version"]):
        raise RequestError("package_version must be X.Y.Z or X.Y.Z-test.N")
    checks = (("versions", VERSIONS), ("previous_test_version", TEST_PACKAGE),
              ("expected_integrity", INTEGRITY), ("release_run_id", RUN_ID))
    for key, pattern in checks:
        if resolved[key] and not pattern.fullmatch(resolved[key]):
            raise RequestError(f"{key} is malformed")
    if (resolved["scope"] == "stable-full" and resolved["registry"] != "verdaccio"
            and not (resolved["expected_integrity"] or resolved["release_run_id"])):
        raise RequestError("stable-full needs expected_integrity or release_run_id (the release receipt bytes)")
    if resolved["registry"] == "verdaccio":
        if not RUN_ID.fullmatch(resolved["candidate_run_id"]):
            raise RequestError("verdaccio needs candidate_run_id")
    else:
        if resolved["candidate_run_id"]:
            raise RequestError("candidate_run_id is only for verdaccio")
        if "-test." not in resolved["package_version"]:
            raise RequestError("public-test needs a numbered test package_version")
        # Old updaters resolve `--channel test` to the npm test tag, so the candidate must hold it.
        tag = test_tag()
        if tag != resolved["package_version"]:
            raise RequestError(f"npm test tag is {tag or 'unset'}, not {resolved['package_version']}")
    resolved["product_version"] = resolved["package_version"].split("-", 1)[0]
    return resolved


def marker_name(version: str) -> str:
    """Artifact a `nightly` public-test run leaves once it has a verdict for `version`."""
    return f"update-matrix-nightly-{version}"


def verified_run(version: str, repository: str, runner=subprocess.run) -> str | None:
    """Run id of an unexpired verdict marker for `version`, or None (also when the lookup fails)."""
    if not repository:
        return None
    name = marker_name(version)
    result = runner(["gh", "api", "-X", "GET", f"repos/{repository}/actions/artifacts",
                     "-f", f"name={name}", "-f", "per_page=100"],
                    capture_output=True, text=True, check=False)
    if result.returncode != 0:
        return None
    try:
        artifacts = json.loads(result.stdout).get("artifacts", [])
    except (json.JSONDecodeError, AttributeError):
        return None
    for artifact in artifacts:
        if isinstance(artifact, dict) and artifact.get("name") == name and not artifact.get("expired"):
            return str((artifact.get("workflow_run") or {}).get("id") or "unknown")
    return None


def printable(value: str) -> str:
    first = value.splitlines()[0] if value else ""
    return first[:40] or "unset"


def scheduled(env: dict[str, str], test_tag=npm_test_tag, verified=verified_run) -> dict[str, str]:
    """The nightly request: the `nightly` tier against the current numbered test, or a skip."""
    tag = test_tag()
    origin = {"trigger": "schedule", "request_commit": env.get("GITHUB_SHA", ""), "request_sha256": ""}
    if not TEST_PACKAGE.fullmatch(tag):
        empty = {key: "" for key in KEYS + ("product_version",)}
        return {**empty, **origin, "skip": "true",
                "skip_reason": f"npm test tag is {printable(tag)}, not a numbered test"}
    resolved = validate({**NIGHTLY, "package_version": tag}, lambda: tag)
    resolved.update(origin)
    run = verified(tag, env.get("GITHUB_REPOSITORY", ""))
    if run:
        resolved.update(skip="true", skip_reason=f"{tag} already has a nightly verdict (run {run})")
    return resolved


def resolve(event: str, request: Path, env: dict[str, str], test_tag=npm_test_tag,
            verified=verified_run) -> dict[str, str]:
    if event == "schedule":
        resolved = scheduled(env, test_tag, verified)
    elif event == "push":
        ref = env.get("GITHUB_REF", "")
        if not ref.startswith(PUSH_BRANCH_PREFIX):
            raise RequestError(f"push runs only from {PUSH_BRANCH_PREFIX}**")
        values, digest = from_file(request)
        resolved = validate(values, test_tag)
        resolved.update(trigger="push", request_commit=env.get("GITHUB_SHA", ""), request_sha256=digest)
    elif event == "workflow_dispatch":
        resolved = validate(from_inputs(env), test_tag)
        resolved.update(trigger="workflow_dispatch", request_commit=env.get("GITHUB_SHA", ""), request_sha256="")
    else:
        raise RequestError(f"unsupported trigger: {event}")
    resolved.setdefault("skip", "false")
    resolved.setdefault("skip_reason", "")
    return resolved


def git(*args: str, runner=subprocess.run, **kwargs) -> str:
    result = runner(["git", *args], capture_output=True, text=True, check=False, cwd=ROOT, **kwargs)
    if result.returncode != 0:
        raise RequestError(f"git {args[0]} failed: {result.stderr.strip()[:300]}")
    return result.stdout.strip()


def nightly_commit(base: str, tag: str, runner=subprocess.run) -> str:
    """A commit on `base` whose only change is the nightly request file. Touches no work tree."""
    validate({**NIGHTLY, "package_version": tag}, lambda: tag)
    body = json.dumps({"scope": "nightly", "package_version": tag}, indent=2) + "\n"
    blob = git("hash-object", "-w", "--stdin", runner=runner, input=body)
    with tempfile.TemporaryDirectory() as tmp:
        env = {**os.environ, "GIT_INDEX_FILE": str(Path(tmp) / "index")}
        git("read-tree", base, runner=runner, env=env)
        git("update-index", "--add", "--cacheinfo", f"100644,{blob},{REQUEST_PATH}", runner=runner, env=env)
        tree = git("write-tree", runner=runner, env=env)
    message = f"test(ci): request the nightly update matrix for {tag}"
    return git("commit-tree", tree, "-p", base, "-m", message, runner=runner)


def start_nightly(remote: str, base_branch: str, dry_run: bool, test_tag=npm_test_tag,
                  runner=subprocess.run, now: datetime | None = None) -> str:
    """Push one nightly request branch; return its name."""
    tag = test_tag()
    stamp = (now or datetime.now(timezone.utc)).strftime("%Y%m%d-%H%M%S")
    branch = f"test/update-matrix-run/nightly-{tag}-{stamp}"
    git("fetch", "--quiet", remote, base_branch, runner=runner)
    base = git("rev-parse", "FETCH_HEAD^{commit}", runner=runner)
    commit = nightly_commit(base, tag, runner)
    policy = [sys.executable, str(SOURCE / "scripts/branch-policy.py")]
    for args in (["check", branch], ["commits", "--", f"{base}..{commit}"]):
        checked = runner([*policy, *args], capture_output=True, text=True, check=False, cwd=ROOT)
        if checked.returncode != 0:
            raise RequestError(f"branch policy refused: {(checked.stderr or checked.stdout).strip()[:300]}")
    print(f"candidate {tag}, base {remote}/{base_branch} {base[:12]}, request commit {commit[:12]}")
    if dry_run:
        print(f"dry run: would push {branch}")
        return branch
    git("push", "--quiet", remote, f"{commit}:refs/heads/{branch}", runner=runner)
    print(f"pushed {branch}")
    print("watch: gh run list --workflow update-matrix.yml --branch " + branch)
    print(f"after the verdict: git push {remote} --delete {branch}")
    return branch


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", help="workflow event: workflow_dispatch, push or schedule")
    parser.add_argument("--request", type=Path, default=Path(REQUEST_PATH))
    parser.add_argument("--github-output", type=Path)
    parser.add_argument("--start-nightly", action="store_true",
                        help="push a test/update-matrix-run/ branch that runs the nightly tier on the npm test tag")
    parser.add_argument("--remote", default="origin", help="remote for --start-nightly")
    parser.add_argument("--base", default="develop", help="branch the --start-nightly request is based on")
    parser.add_argument("--dry-run", action="store_true", help="with --start-nightly: build the commit, do not push")
    args = parser.parse_args(argv)
    if args.start_nightly == bool(args.event):
        parser.error("give exactly one of --event or --start-nightly")
    try:
        if args.start_nightly:
            start_nightly(args.remote, args.base, args.dry_run)
            return 0
        resolved = resolve(args.event, args.request, dict(os.environ))
    except RequestError as error:
        print(f"update-matrix request refused: {error}", file=sys.stderr)
        return 1
    lines = [f"{key}={value}" for key, value in resolved.items()]
    print("\n".join(lines))
    if args.github_output:
        with args.github_output.open("a", encoding="utf-8") as out:
            out.write("\n".join(lines) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
