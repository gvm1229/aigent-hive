#!/usr/bin/env python3
"""Record a fixed set of facts with an old released hive binary for the lossless-move check (OV170-077 PR 7).

The 2026-12-11 decision asks for proof that memory written by 0.16.1 and by the 0.17.0 numbered
tests moves to the current Hive without losing anything: subjects, superseded facts, end dates,
review dates, aliases, pins and deprecation marks. This script runs one real released binary in
a throwaway home folder, records the profile's facts through its own `knowledge remember` (and,
for a binary with `knowledge optimize`, one plan/apply pass that marks the ended instruction and
the exact duplicate as deprecated), then copies the canonical claim files and writes
`expected.json`: what the binary was asked to keep, keyed by claim key, never the claim files'
own fields. The Rust test `knowledge::tests::migration_tests` reads the copy with the current code
and compares it with `expected.json`.

No network call, no model call. Every child gets a temporary USERPROFILE/HOME and app-data
folders, so the real home folder is never read or written.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUT = ROOT / "tests/fixtures/knowledge-claim-migration"
CALL_TIMEOUT_SECONDS = 120

# Facts every profile records. `subject: None` keeps a schema-v1 claim (no subject field).
BASE_FACTS = [
    {"key": "build-tool", "fact": "Use pnpm for every JavaScript build.", "kind": "convention", "subject": "build/tooling"},
    {"key": "reply-language", "fact": "모든 답변은 한국어로 쓴다.", "kind": "preference", "subject": "writing/language"},
    {"key": "review-before-merge", "fact": "Run the review session before any merge.", "kind": "workflow", "subject": None},
    {"key": "database-choice", "fact": "The project database is PostgreSQL 16.", "kind": "decision", "subject": "architecture/database"},
    {"key": "team-profile", "fact": "The team ships a Rust command-line tool with a Python test harness.", "kind": "project-profile", "subject": None},
    {"key": "quote-style", "fact": "Strings in YAML use \"double quotes\": never 'single' ones, even for keys like a: b.", "kind": "convention", "subject": "style/yaml"},
]
# Recorded first, then replaced under the same key through a strict request with `supersedes`.
SUPERSEDED = {"key": "deploy-target", "old": "Deploy to the staging cluster on Fridays.",
              "new": "Deploy to the staging cluster on Thursdays.", "kind": "workflow", "subject": "release/deploy"}
# Recorded through `--batch` in one call.
BATCH_FACTS = [
    {"key": "editor-indent", "fact": "Indent Rust with four spaces.", "kind": "convention", "subject": "style/rust"},
    {"key": "editor-indent-ko", "fact": "파이썬 들여쓰기는 네 칸이다.", "kind": "convention", "subject": "style/python"},
]
# Profile `lifetime` only (binaries with `--review-after`): S7 fields and S9 deprecation marks.
LIFETIME_FACTS = [
    {"key": "freeze-window", "fact": "Do not merge anything until the release freeze ends.", "kind": "workflow",
     "subject": "release/freeze", "expires_at": "2026-12-10"},
    {"key": "trial-flag", "fact": "Keep the trial feature flag on for the beta group.", "kind": "decision",
     "subject": "release/flags", "expires_at": "2099-01-31"},
    {"key": "node-version", "fact": "The CI image uses Node.js 22.", "kind": "decision",
     "subject": "build/ci", "review_after": "2099-06-30"},
    {"key": "button-style", "fact": "버튼은 채운 색 버튼을 쓴다.", "kind": "preference",
     "subject": "design/buttons", "aliases": ["filled button", "버튼 색"], "pin": True},
    {"key": "lint-command", "fact": "Run cargo clippy with warnings as errors.", "kind": "workflow", "subject": "build/lint"},
    {"key": "lint-command-copy", "fact": "Run cargo clippy with warnings as errors.", "kind": "workflow", "subject": "build/lint"},
]
PROFILES = {"base": [], "lifetime": LIFETIME_FACTS}
VERSION_PATTERN = re.compile(r"v(\d+\.\d+\.\d+)(?:-test #(\d+))?")


class Hive:
    def __init__(self, binary: Path, home: Path, sandbox: Path):
        self.binary = binary
        self.home = home
        env = {key: value for key, value in os.environ.items() if not key.upper().startswith("HIVE_")}
        env.update(USERPROFILE=str(home), HOME=str(home))
        for name in ("APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                     "XDG_STATE_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR", "GEMINI_CLI_HOME"):
            folder = sandbox / name.lower()
            folder.mkdir(parents=True, exist_ok=True)
            env[name] = str(folder)
        self.env = env

    def run(self, *argv: str) -> tuple[int, str, str]:
        process = subprocess.run([str(self.binary), *argv], capture_output=True, encoding="utf-8",
                                 env=self.env, cwd=self.home, timeout=CALL_TIMEOUT_SECONDS)
        return process.returncode, process.stdout, process.stderr

    def json(self, *argv: str) -> dict:
        code, stdout, stderr = self.run(*argv, "--output", "json")
        try:
            value = json.loads(stdout)
        except json.JSONDecodeError as error:
            raise RuntimeError(f"{argv[:3]} returned no JSON (exit {code}): {stderr.strip()[:300]}") from error
        if code != 0:
            raise RuntimeError(f"{argv[:3]} failed (exit {code}): {value.get('code')} {value.get('message')}")
        return value

    def help_text(self) -> str:
        _, stdout, stderr = self.run("knowledge", "--help")
        remember = self.run("knowledge", "remember", "--help")
        return stdout + stderr + remember[1] + remember[2]


def version_slug(hive: Hive) -> str:
    code, stdout, stderr = hive.run("--version")
    match = VERSION_PATTERN.search(stdout + stderr)
    if code != 0 or not match:
        raise RuntimeError(f"cannot read the binary version: {(stdout + stderr).strip()[:200]}")
    return match.group(1) + (f"-test.{match.group(2)}" if match.group(2) else "")


def initialize(home: Path) -> None:
    config = home / ".hive/config/user-setup.yml"
    config.parent.mkdir(parents=True)
    config.write_text(json.dumps({
        "schema_version": 1, "interface_language": "en",
        "wiki": {"enabled": True, "language": "both"},
        "profile": {"contexts": ["web-developer"]}, "persona": {"id": "balanced"},
        "selected_hosts": ["codex", "claude", "antigravity"], "skills": {"mode": "all"},
        "usage_monitor": {"enabled": True, "threshold_remaining_percent": 20,
                        "codexbar_fallback_enabled": True, "discord": {"enabled": False}},
    }), encoding="utf-8", newline="\n")
    (home / ".hive/knowledge/Wiki").mkdir(parents=True)


def scope(hive: Hive, help_text: str) -> list[str]:
    return ["--scope", "global"] if "--scope global|project|both" in help_text else []


def remember(hive: Hive, help_text: str, fact: dict) -> str:
    argv = ["knowledge", "remember", "--user-root", str(hive.home), *scope(hive, help_text),
            "--user-statement", fact["fact"], "--claim-key", fact["key"], "--kind", fact["kind"]]
    if fact.get("subject"):
        argv += ["--subject", fact["subject"]]
    if fact.get("expires_at"):
        argv += ["--expires-at", fact["expires_at"]]
    if fact.get("review_after"):
        argv += ["--review-after", fact["review_after"]]
    if fact.get("aliases"):
        argv += ["--alias", ",".join(fact["aliases"])]
    if fact.get("pin"):
        argv += ["--pin", "yes"]
    if "--rule-conflict" in help_text:
        argv += ["--rule-conflict", "keep-both"]
    return hive.json(*argv)["data"]["plan"]["new_claim"]["claim_id"]


def supersede(hive: Hive, help_text: str, work: Path, old_claim: str) -> str:
    source = f"request:{SUPERSEDED['key']}"
    request = {
        "collection_id": "user-root", "claim_key": SUPERSEDED["key"], "locator": f"user-root/{SUPERSEDED['key']}",
        "kind": SUPERSEDED["kind"], "status": "user-stated", "visibility": "shared",
        "normalized_fact": SUPERSEDED["new"], "subject": SUPERSEDED["subject"],
        "provenance": {"source_kind": "user-statement", "summary": "claim migration corpus supersede",
                       "locator": source,
                       "digest": "sha256:" + hashlib.sha256(SUPERSEDED["new"].encode("utf-8")).hexdigest()},
        "sources": [source], "supersedes": [old_claim],
    }
    path = work / "supersede.json"
    path.write_text(json.dumps(request, ensure_ascii=False), encoding="utf-8", newline="\n")
    value = hive.json("knowledge", "remember", "--user-root", str(hive.home), *scope(hive, help_text),
                      "--request", str(path))
    return value["data"]["plan"]["new_claim"]["claim_id"]


def batch(hive: Hive, help_text: str, work: Path) -> None:
    facts = [{"normalized_fact": fact["fact"], "claim_key": fact["key"], "kind": fact["kind"],
              "subject": fact["subject"], **({"scope": "global"} if scope(hive, help_text) else {})}
             for fact in BATCH_FACTS]
    path = work / "batch.json"
    path.write_text(json.dumps({"schema_version": 1, "facts": facts}, ensure_ascii=False), encoding="utf-8", newline="\n")
    hive.json("knowledge", "remember", "--user-root", str(hive.home), "--batch", str(path))


def optimize(hive: Hive) -> set[str]:
    """One safe plan/apply pass: the binary marks the ended instruction and one exact duplicate.

    Returns the claim IDs the binary reports as marked (`data.safe.claim_ids`)."""
    plan = hive.json("knowledge", "optimize", "plan", "--user-root", str(hive.home), "--as-of", "2026-12-20")
    applied = hive.json("knowledge", "optimize", "apply", "--user-root", str(hive.home), "--as-of", "2026-12-20",
                        "--plan-digest", plan["data"]["plan_digest"])
    return set(applied["data"]["safe"]["claim_ids"])


def claim_files(home: Path) -> dict[str, Path]:
    return {path.stem: path for path in sorted((home / ".hive/knowledge/Claims").rglob("claim-*.md"))}


def record(binary: Path, profile: str, out: Path) -> Path:
    with tempfile.TemporaryDirectory(prefix="hive-claim-corpus-") as temporary:
        work = Path(temporary)
        home = work / "home"
        home.mkdir()
        hive = Hive(binary, home, work / "sandbox")
        slug = version_slug(hive)
        help_text = hive.help_text()
        if profile == "lifetime" and "--review-after" not in help_text:
            raise RuntimeError(f"{slug} has no lifetime options; use --profile base")
        initialize(home)
        expected: dict[str, dict] = {}
        for fact in BASE_FACTS + PROFILES[profile]:
            claim_id = remember(hive, help_text, fact)
            expected[fact["key"]] = {"claim_id": claim_id, **{k: v for k, v in fact.items() if k != "key"},
                                     "state": "active"}
        old = remember(hive, help_text, {"key": SUPERSEDED["key"], "fact": SUPERSEDED["old"],
                                         "kind": SUPERSEDED["kind"], "subject": SUPERSEDED["subject"]})
        new = supersede(hive, help_text, work, old)
        expected[SUPERSEDED["key"]] = {"claim_id": new, "fact": SUPERSEDED["new"], "kind": SUPERSEDED["kind"],
                                       "subject": SUPERSEDED["subject"], "state": "active", "supersedes": [old]}
        expected[SUPERSEDED["key"] + "#old"] = {"claim_id": old, "fact": SUPERSEDED["old"], "kind": SUPERSEDED["kind"],
                                                "subject": SUPERSEDED["subject"], "state": "superseded",
                                                "replacement": new}
        batch(hive, help_text, work)
        files = claim_files(home)
        by_fact_key: dict[str, str] = {}
        for claim_id, path in files.items():
            match = re.search(r"^claim_key: (.+)$", path.read_text(encoding="utf-8"), re.MULTILINE)
            if match:
                by_fact_key.setdefault(match.group(1).strip().strip("'\""), claim_id)
        for fact in BATCH_FACTS:
            expected[fact["key"]] = {"claim_id": by_fact_key[fact["key"]],
                                     **{k: v for k, v in fact.items() if k != "key"}, "state": "active"}
        if profile == "lifetime":
            marked = optimize(hive)
            # Deprecation marks this binary wrote are part of the user's memory and must survive.
            # The binary picks which exact duplicate it keeps; the other points at it.
            pair = ("lint-command", "lint-command-copy")
            dropped = [key for key in pair if expected[key]["claim_id"] in marked]
            ended = expected["freeze-window"]["claim_id"]
            if len(dropped) != 1 or ended not in marked or len(marked) != 2:
                raise RuntimeError(f"unexpected optimize result: {sorted(marked)}")
            kept = pair[1] if dropped[0] == pair[0] else pair[0]
            expected["freeze-window"]["state"] = "deprecated"
            expected[dropped[0]]["state"] = "deprecated"
            expected[dropped[0]]["replaced_by"] = expected[kept]["claim_id"]
        target = out / slug
        if target.exists():
            shutil.rmtree(target)
        claims = target / "Claims"
        for claim_id, path in claim_files(home).items():
            relative = path.relative_to(home / ".hive/knowledge/Claims")
            (claims / relative).parent.mkdir(parents=True, exist_ok=True)
            data = path.read_bytes().replace(b"\r\n", b"\n")
            (claims / relative).write_bytes(data)
        document = {"schema_version": 1, "binary_version": slug, "profile": profile,
                    "note": "Written by scripts/make-knowledge-claim-corpus.py with the released binary; "
                            "values are what the binary was asked to keep, not read back from the files.",
                    "claims": dict(sorted(expected.items()))}
        (target / "expected.json").write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n",
                                              encoding="utf-8", newline="\n")
        return target


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", type=Path, required=True, help="released hive binary, such as 0.16.1")
    parser.add_argument("--profile", choices=sorted(PROFILES), default="base")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    arguments = parser.parse_args()
    target = record(arguments.binary.resolve(), arguments.profile, arguments.out)
    print(f"wrote {target}")
    return 0


if __name__ == "__main__":
    from isolated_home import run_script

    raise SystemExit(run_script(main))
