#!/usr/bin/env python3
"""Resolve and validate one update-matrix request.

A run starts two ways: a manual `workflow_dispatch` (inputs) or a push to a
`test/update-matrix-run/**` branch that carries `.github/update-matrix-request.json`
(GitHub only dispatches workflows that exist on the default branch). Both go through the
same rules here, so the trigger cannot loosen what a run may ask for. Unknown keys and
malformed values fail before any cell starts.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from matrix import REGISTRIES, SCOPES  # noqa: E402

KEYS = ("scope", "registry", "package_version", "candidate_run_id", "previous_test_version",
        "versions", "expected_integrity", "release_run_id")
REQUIRED = ("scope", "package_version")
DEFAULTS = {"registry": "public-test"}
PUSH_BRANCH_PREFIX = "refs/heads/test/update-matrix-run/"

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


def resolve(event: str, request: Path, env: dict[str, str], test_tag=npm_test_tag) -> dict[str, str]:
    if event == "push":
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
    return resolved


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", required=True)
    parser.add_argument("--request", type=Path, default=Path(".github/update-matrix-request.json"))
    parser.add_argument("--github-output", type=Path)
    args = parser.parse_args(argv)
    try:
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
