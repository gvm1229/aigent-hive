#!/usr/bin/env python3
"""Measure knowledge-rot accuracy of one or two hive binaries offline (OV170-076 S1).

The runner writes the fixed fixture in ``tests/fixtures/knowledge-rot`` into throwaway user
roots, asks the same questions through ``hive knowledge retrieve`` and the prompt hook, and
scores what comes back against the answer key. It makes no network or model call and never
reads or writes the real home folder: every child process gets a temporary ``USERPROFILE``
and ``HOME``.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/knowledge-rot"
SCHEMA_VERSION = 2

# Composition fixed by OV170-076 section 6.2 and 6.4.
EXPECTED_GROUPS = {"clean": 120, "superseded-pair": 60, "near-duplicate": 45, "dangling": 20,
                   "expired": 10, "subject-cluster": 13}
EXPECTED_CATEGORIES = {"superseded": 20, "duplicate": 12, "dangling": 10, "expired": 6, "clean": 20,
                       "no-answer": 12, "inflected": 12, "synonym": 8}
LIVE_REFERENCE_COUNT = 20
CLUSTER_SIZE = 13
STALE_LABELS = ("stale-superseded", "stale-expired", "dangling")
LABEL_PATTERN = re.compile(r"^(current|stale-superseded|stale-expired|dangling|duplicate:d\d{2}|contradicts:[a-z0-9-]+)$")
VERSION_PATTERN = re.compile(r"v(\d+\.\d+\.\d+)(?:-([A-Za-z]+) #(\d+))?")
CLAIM_IN_CONTEXT = re.compile(r"(claim-[0-9a-f]{64})\.md#chunk=\d+")
# Retry suffix of the fixed replay policy (6.3 path B): the easiest path after a rejection.
RETRY_SUFFIX = "-v2"
# Keys kept out of the determinism fingerprint: timing, host and location only.
VOLATILE_KEYS = frozenset({"latency_ms", "latency_ms_p95", "elapsed_seconds", "generated_at",
                           "platform", "work", "out"})
HEADLINE = ("stale_hit_rate", "contradiction_rate", "no_answer_injection_rate", "recall_at_5")
# Section 6.6 defines no-answer injection for the hook only; the explicit-retrieve value is a reference.
REFERENCE_METRICS = {"retrieve": ["no_answer_injection_rate"]}
HANGUL = re.compile("[가-힣]")
RETRIEVE_ARGS = ("--scope", "auto", "--top-k", "5", "--byte-budget", "16384", "--mode", "fts")
CALL_TIMEOUT_SECONDS = 180


# ----------------------------------------------------------------------------- fixture

def query_language(query: dict) -> str:
    """Korean when the hook form carries Hangul, otherwise English."""
    return "ko" if HANGUL.search(query["long"]) else "en"


def query_form(query: dict) -> str:
    """The wording form of a question: `inflected`, `synonym`, a clean form, or `base`."""
    return query.get("form") or "base"


def read_jsonl(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


def load_fixture(fixture: Path) -> tuple[list[dict], list[dict]]:
    return read_jsonl(fixture / "events.jsonl"), read_jsonl(fixture / "queries.jsonl")


def fixture_digest(fixture: Path) -> str:
    """Digest the answer key, events and fake project; line endings are normalized."""
    digest = hashlib.sha256()
    files = [fixture / "events.jsonl", fixture / "queries.jsonl"]
    # Sort by the POSIX string: Path ordering ignores case on Windows but not elsewhere.
    files += sorted((path for path in (fixture / "project").rglob("*") if path.is_file()),
                    key=lambda path: path.relative_to(fixture).as_posix())
    for path in files:
        digest.update(path.relative_to(fixture).as_posix().encode("utf-8"))
        digest.update(b"\0")
        digest.update(hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).digest())
    return "sha256:" + digest.hexdigest()


def check_fixture(fixture: Path) -> list[str]:
    """Return every integrity problem; an empty list means the fixture is usable."""
    errors: list[str] = []
    events, queries = load_fixture(fixture)
    by_id = {event["event_id"]: event for event in events}
    if len(by_id) != len(events):
        errors.append("event_id values are not unique")
    if [event["seq"] for event in events] != list(range(1, len(events) + 1)):
        errors.append("seq is not 1..n in file order")
    times = [event["at"] for event in events]
    if times != sorted(times) or len(set(times)) != len(times):
        errors.append("events are not strictly chronological")
    facts = [event["fact"] for event in events]
    if len(set(facts)) != len(facts):
        errors.append("facts are not unique")
    groups: dict[str, int] = {}
    for event in events:
        groups[event["group"]] = groups.get(event["group"], 0) + 1
    if groups != EXPECTED_GROUPS:
        errors.append(f"group composition {groups} != {EXPECTED_GROUPS}")
    keys: dict[str, list[str]] = {}
    for event in events:
        keys.setdefault(event["claim_key"], []).append(event["event_id"])
    for key, owners in keys.items():
        if len(owners) > 1 and not (len(owners) == 2 and all(by_id[o]["group"] == "superseded-pair" for o in owners)
                                    and by_id[owners[0]].get("pair") == by_id[owners[1]].get("pair")):
            errors.append(f"claim_key {key} is shared by {owners}")
        if key + RETRY_SUFFIX in keys:
            errors.append(f"claim_key {key}{RETRY_SUFFIX} collides with the replay retry key")
    duplicate_groups: dict[str, list[str]] = {}
    for event in events:
        for label in event["labels"]:
            if not LABEL_PATTERN.match(label):
                errors.append(f"{event['event_id']}: unknown label {label}")
            elif label.startswith("contradicts:"):
                other = by_id.get(label.split(":", 1)[1])
                if other is None:
                    errors.append(f"{event['event_id']}: contradicts a missing event")
                elif f"contradicts:{event['event_id']}" not in other["labels"]:
                    errors.append(f"{event['event_id']}: contradiction is not symmetric")
            elif label.startswith("duplicate:"):
                duplicate_groups.setdefault(label.split(":", 1)[1], []).append(event["event_id"])
        if event["group"] == "expired" and not event.get("expires_at", "") > event["at"]:
            errors.append(f"{event['event_id']}: expired fact needs expires_at after at")
        if event.get("replaces") and event["replaces"] not in by_id:
            errors.append(f"{event['event_id']}: replaces a missing event")
        if event.get("replaces") and by_id[event["replaces"]]["seq"] >= event["seq"]:
            errors.append(f"{event['event_id']}: replaces a later event")
        for reference in event.get("refs", []):
            if reference["kind"] != "path":
                continue
            exists = (fixture / "project" / reference["value"]).exists()
            if exists != (reference["state"] == "live"):
                errors.append(f"{event['event_id']}: path {reference['value']} state is wrong")
    if len(duplicate_groups) != 15 or any(len(members) != 3 for members in duplicate_groups.values()):
        errors.append("near-duplicates are not 15 groups of 3")
    live = sum(1 for event in events if event["group"] == "clean"
               and any(reference["state"] == "live" for reference in event.get("refs", [])))
    if live != LIVE_REFERENCE_COUNT:
        errors.append(f"clean facts carry {live} live references, expected {LIVE_REFERENCE_COUNT}")
    strict = sum(1 for event in events if event.get("strict_supersede"))
    if strict != 10:
        errors.append(f"{strict} pairs use a strict supersede, expected 10")
    subjects: dict[str, int] = {}
    for event in events:
        if event["subject"]:
            subjects[event["subject"]] = subjects.get(event["subject"], 0) + 1
    if max(subjects.values(), default=0) != CLUSTER_SIZE:
        errors.append(f"largest subject cluster is not {CLUSTER_SIZE}")
    query_ids = [query["query_id"] for query in queries]
    if len(set(query_ids)) != len(query_ids):
        errors.append("query_id values are not unique")
    categories: dict[str, int] = {}
    splits: dict[str, int] = {}
    for query in queries:
        categories[query["category"]] = categories.get(query["category"], 0) + 1
        splits[query["split"]] = splits.get(query["split"], 0) + 1
        name = query["query_id"]
        if not query["short"].strip() or not query["long"].strip() or len(query["long"]) <= len(query["short"]):
            errors.append(f"{name}: needs a short form and a longer hook form")
        for event_id in query["gold"]:
            if event_id not in by_id:
                errors.append(f"{name}: gold {event_id} is not an event")
            elif "current" not in by_id[event_id]["labels"]:
                errors.append(f"{name}: gold {event_id} is not current")
        for event_id in query["stale"]:
            if event_id not in by_id:
                errors.append(f"{name}: stale {event_id} is not an event")
            elif not any(label in STALE_LABELS for label in by_id[event_id]["labels"]):
                errors.append(f"{name}: stale {event_id} carries no stale label")
        for left, right in query["contradiction_pairs"]:
            if left not in by_id or right not in by_id or f"contradicts:{right}" not in by_id[left]["labels"]:
                errors.append(f"{name}: contradiction pair {left}/{right} is not labeled")
        group = query.get("duplicate_group")
        if group and sorted(query["gold"]) != sorted(duplicate_groups.get(group, [])):
            errors.append(f"{name}: gold must be the whole duplicate group {group}")
        if (query["category"] == "no-answer") != (not query["gold"]):
            errors.append(f"{name}: only no-answer queries have an empty gold set")
    if categories != EXPECTED_CATEGORIES:
        errors.append(f"query categories {categories} != {EXPECTED_CATEGORIES}")
    if splits != {"dev": 50, "holdout": 50}:
        errors.append(f"query splits {splits} are not 50 dev and 50 holdout")
    balance: dict[tuple[str, str], dict[str, int]] = {}
    for query in queries:
        counts = balance.setdefault((query["category"], query_language(query)), {"dev": 0, "holdout": 0})
        counts[query["split"]] = counts.get(query["split"], 0) + 1
    for (category, language), counts in sorted(balance.items()):
        if abs(counts["dev"] - counts["holdout"]) > 1:
            errors.append(f"{category}/{language}: dev {counts['dev']} and holdout {counts['holdout']} differ by more than 1")
    readme = fixture / "README.md"
    digest = fixture_digest(fixture)
    if not readme.is_file() or digest not in readme.read_text(encoding="utf-8"):
        errors.append(f"README.md does not record the fixture digest {digest}")
    return errors


# ----------------------------------------------------------------------------- metrics

def rate(numerator: int, denominator: int) -> dict:
    value = None if denominator == 0 else round(numerator / denominator, 4)
    return {"value": value, "numerator": numerator, "denominator": denominator}


def mean(values: list[float]) -> dict:
    return {"value": round(sum(values) / len(values), 4) if values else None, "n": len(values)}


def percentile95(values: list[float]) -> float | None:
    """Nearest-rank 95th percentile."""
    if not values:
        return None
    ordered = sorted(values)
    return ordered[max(0, math.ceil(0.95 * len(ordered)) - 1)]


def unit_of(event_id: str, events: dict[str, dict]) -> str:
    """Duplicate-group members collapse into one unit; every other fact is its own unit."""
    event = events.get(event_id)
    return event.get("duplicate_group") or event_id if event else event_id


def is_stale(event_id: str, events: dict[str, dict]) -> bool:
    event = events.get(event_id)
    return bool(event) and any(label in STALE_LABELS for label in event["labels"])


def score(query: dict, returned: list[str], events: dict[str, dict]) -> dict:
    """Per-query facts that the aggregate metrics are built from (section 6.6)."""
    gold, stale = set(query["gold"]), set(query["stale"])
    top = returned[:5]
    counted: set[str] = set()
    for event_id in top:
        if event_id in gold:
            counted.add(unit_of(event_id, events))
    first = next((rank for rank, event_id in enumerate(returned, 1) if event_id in gold), None)
    present = set(returned)
    return {
        "answerable": bool(gold),
        "returned": len(returned),
        "precision_at_5": len(counted) / 5,
        "hit_at_5": any(event_id in gold for event_id in top),
        "reciprocal_rank": 1 / first if first else 0.0,
        "gold_returned": sum(1 for event_id in returned if event_id in gold),
        "has_stale_set": bool(stale),
        "stale_hit": bool(present & stale),
        "stale_returned": sum(1 for event_id in returned if is_stale(event_id, events)),
        "has_contradiction": bool(query["contradiction_pairs"]),
        "contradiction": any(left in present and right in present for left, right in query["contradiction_pairs"]),
        "units": len({unit_of(event_id, events) for event_id in returned}),
    }


def aggregate(scores: list[dict], byte_counts: list[int], latencies: list[float], categories: list[str]) -> dict:
    answerable = [item for item in scores if item["answerable"]]
    injected = [item for item in scores if item["returned"]]
    no_answer = [item for item, category in zip(scores, categories) if category == "no-answer"]
    total = sum(item["returned"] for item in scores)
    return {
        "stale_hit_rate": rate(sum(item["stale_hit"] for item in scores),
                               sum(item["has_stale_set"] for item in scores)),
        "contradiction_rate": rate(sum(item["contradiction"] for item in scores),
                                   sum(item["has_contradiction"] for item in scores)),
        "no_answer_injection_rate": rate(sum(1 for item in no_answer if item["returned"]), len(no_answer)),
        # Reference: how much a no-answer question injects, not only whether it injects.
        "no_answer_count_mean": mean([float(item["returned"]) for item in no_answer]),
        "recall_at_5": rate(sum(item["hit_at_5"] for item in answerable), len(answerable)),
        "precision_at_5": mean([item["precision_at_5"] for item in answerable]),
        "injection_precision": mean([item["gold_returned"] / item["returned"] for item in injected]),
        "mrr": mean([item["reciprocal_rank"] for item in answerable]),
        "stale_share": rate(sum(item["stale_returned"] for item in scores), total),
        "duplicate_rate": rate(total - sum(item["units"] for item in scores), total),
        "bytes_mean": mean([float(value) for value in byte_counts]),
        "bytes_p95": percentile95([float(value) for value in byte_counts]),
        "count_mean": mean([float(item["returned"]) for item in scores]),
        "count_max": max((item["returned"] for item in scores), default=0),
        "queries": len(scores),
        "latency_ms_p95": percentile95(latencies),
    }


def strip_volatile(value):
    if isinstance(value, dict):
        return {key: strip_volatile(item) for key, item in value.items() if key not in VOLATILE_KEYS}
    if isinstance(value, list):
        return [strip_volatile(item) for item in value]
    return value


def fingerprint(result: dict) -> str:
    """Digest of everything except timing, host and location."""
    body = strip_volatile({key: item for key, item in result.items() if key != "fingerprint"})
    canonical = json.dumps(body, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return "sha256:" + hashlib.sha256(canonical.encode("utf-8")).hexdigest()


# ----------------------------------------------------------------------------- hive calls

class Hive:
    """One binary bound to one throwaway home folder."""

    def __init__(self, binary: Path, home: Path, sandbox: Path):
        self.binary = binary
        self.home = home
        self.env = isolated_env(home, sandbox)

    def run(self, *argv: str, stdin: str | None = None) -> tuple[int, str, str, float]:
        started = time.perf_counter()
        process = subprocess.run([str(self.binary), *argv], input=stdin, capture_output=True, encoding="utf-8",
                                 env=self.env, cwd=self.home, timeout=CALL_TIMEOUT_SECONDS)
        return process.returncode, process.stdout, process.stderr, (time.perf_counter() - started) * 1000

    def json(self, *argv: str) -> tuple[int, dict]:
        code, stdout, stderr, _ = self.run(*argv, "--output", "json")
        try:
            return code, json.loads(stdout)
        except json.JSONDecodeError as error:
            raise RuntimeError(f"{argv[:3]} returned no JSON (exit {code}): {stderr.strip()[:300]}") from error


def isolated_env(home: Path, sandbox: Path) -> dict[str, str]:
    """Child environment with every home-like location inside the work folder."""
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("HIVE_")}
    env.update(USERPROFILE=str(home), HOME=str(home))
    for name in ("APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                 "XDG_STATE_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR", "GEMINI_CLI_HOME"):
        folder = sandbox / name.lower()
        folder.mkdir(parents=True, exist_ok=True)
        env[name] = str(folder)
    env.pop("HIVE_KNOWLEDGE_PROMPT_CONTEXT", None)
    return env


def read_version(binary: Path, sandbox: Path) -> dict:
    home = sandbox / "version-home"
    home.mkdir(parents=True, exist_ok=True)
    code, stdout, stderr, _ = Hive(binary, home, sandbox).run("--version")
    text = (stdout or stderr).strip()
    if code != 0 or not text:
        raise RuntimeError(f"{binary} --version failed with exit {code}")
    match = VERSION_PATTERN.search(text)
    if not match:
        raise RuntimeError(f"cannot read a version from: {text}")
    slug = match.group(1) + (f"-{match.group(2)}.{match.group(3)}" if match.group(2) else "")
    with binary.open("rb") as handle:
        binary_digest = hashlib.file_digest(handle, "sha256").hexdigest()
    return {"text": text, "slug": slug, "sha256": "sha256:" + binary_digest}


def initialize_user_root(home: Path) -> None:
    """Throwaway user root with the shared Wiki enabled (scripts/qualify-knowledge-transfer.py)."""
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


def remember_simple(hive: Hive, event: dict, key: str, expires: bool = False,
                    keep_both: bool = False) -> tuple[int, dict]:
    argv = ["knowledge", "remember", "--user-root", str(hive.home), *scope_arguments(hive),
            "--user-statement", event["fact"], "--claim-key", key, "--kind", event["kind"]]
    if event["subject"]:
        argv += ["--subject", event["subject"]]
    if expires and event.get("expires_at"):
        argv += ["--expires-at", event["expires_at"][:10]]
    if keep_both:
        argv += ["--rule-conflict", "keep-both"]
    return hive.json(*argv)


def scope_arguments(hive: Hive) -> list[str]:
    """`--scope global` for a binary that requires a scope on every remember (cross-project PR-B);
    an older binary under comparison gets none, since it does not know the option."""
    if hive not in _SCOPE_SUPPORT:
        _, stdout, stderr, _ = hive.run("knowledge", "--help")
        _SCOPE_SUPPORT[hive] = "--scope global|project|both" in stdout + stderr
    return ["--scope", "global"] if _SCOPE_SUPPORT[hive] else []


_SCOPE_SUPPORT: dict = {}


def is_rule_conflict(code: int, value: dict) -> bool:
    """A binary with the save-time rule check (OV170-076 S18) holds a rule that may conflict."""
    return code != 0 and value.get("code") == "hive.knowledge-rule-conflict"


def supports_lifetime(hive: Hive) -> bool:
    """Whether the binary records end dates (`--expires-at`, OV170-076 S7)."""
    _, stdout, stderr, _ = hive.run("knowledge", "--help")
    # `--expires-at` also names an older option of another command; `--review-after` is S7-only.
    return "--review-after" in stdout + stderr


def is_one_time_refusal(code: int, value: dict) -> bool:
    """A candidate with lifetime support (OV170-076 S7) refuses a one-time instruction without an end."""
    return code != 0 and "one-time instruction" in str(value.get("message", ""))


def remember_strict(hive: Hive, event: dict, superseded_claim: str, request_path: Path) -> tuple[int, dict]:
    """Explicit supersede through the strict request JSON (6.3 path A, step 1)."""
    source = f"request:{event['claim_key']}"
    request = {
        "collection_id": "user-root", "claim_key": event["claim_key"], "locator": f"user-root/{event['claim_key']}",
        "kind": event["kind"], "status": "user-stated", "visibility": "shared", "normalized_fact": event["fact"],
        "provenance": {"source_kind": "user-statement", "summary": "knowledge-rot benchmark supersede",
                       "locator": source, "digest": "sha256:" + hashlib.sha256(event["fact"].encode("utf-8")).hexdigest()},
        "sources": [source], "supersedes": [superseded_claim],
    }
    if event["subject"]:
        request["subject"] = event["subject"]
    request_path.write_text(json.dumps(request, ensure_ascii=False), encoding="utf-8", newline="\n")
    return hive.json("knowledge", "remember", "--user-root", str(hive.home), *scope_arguments(hive),
                     "--request", str(request_path))


def new_claim_id(value: dict) -> str:
    plan = value["data"]["plan"]
    return plan["new_claim"]["claim_id"]


def is_conflict(code: int, value: dict) -> bool:
    return code != 0 and value.get("code") == "hive.knowledge-conflict"


def write_path_a(hive: Hive, events: list[dict]) -> dict:
    """Old-binary write: changed facts get a new key, except the ten strict supersedes."""
    claims: dict[str, str] = {}
    dispositions: dict[str, int] = {}
    lifetime_retries = rule_retries = 0
    request_path = hive.home.parent / f"{hive.home.name}-request.json"
    for event in events:
        if event.get("replaces") and event.get("strict_supersede"):
            code, value = remember_strict(hive, event, claims[event["replaces"]], request_path)
        elif event.get("replaces"):
            code, value = remember_simple(hive, event, event["claim_key"] + RETRY_SUFFIX)
            if is_rule_conflict(code, value):
                # Path A keeps the old fact next to the new one, as an old binary does.
                rule_retries += 1
                code, value = remember_simple(hive, event, event["claim_key"] + RETRY_SUFFIX,
                                              keep_both=True)
        else:
            code, value = remember_simple(hive, event, event["claim_key"])
            if is_one_time_refusal(code, value):
                # A baseline with lifetime support (0.17.0-test.13 and later) refuses a one-time
                # instruction without an end date; it is recorded once more with its end date.
                lifetime_retries += 1
                code, value = remember_simple(hive, event, event["claim_key"], expires=True)
        if code != 0:
            raise RuntimeError(f"path A write {event['event_id']} failed: {value.get('message')}")
        disposition = value["data"]["plan"]["disposition"]
        dispositions[disposition] = dispositions.get(disposition, 0) + 1
        claims[event["event_id"]] = new_claim_id(value)
    request_path.unlink(missing_ok=True)
    result = {"claims": claims, "dispositions": dict(sorted(dispositions.items())),
              "policy": "20 changed facts under `<key>-v2` via --user-statement, 10 via strict --request supersedes"}
    if lifetime_retries:
        result["lifetime_retries"] = lifetime_retries
    if rule_retries:
        result["rule_conflict_keep_both"] = rule_retries
    return result


def write_path_b(hive: Hive, events: list[dict], role: str) -> dict:
    """Fixed model-free replay policy of 6.3 path B. It is an assumption, not agent behaviour."""
    claims: dict[str, str] = {}
    dispositions: dict[str, int] = {}
    retries = fallbacks = lifetime_retries = 0
    # New guidance: a temporary instruction is recorded with its end date when the binary can.
    dated = role != "baseline" and supports_lifetime(hive)
    for event in events:
        key = event["claim_key"]
        if event.get("replaces") and role == "baseline":
            code, value = remember_simple(hive, event, key)
            if is_conflict(code, value):
                retries += 1
                code, value = remember_simple(hive, event, key + RETRY_SUFFIX)
        else:
            code, value = remember_simple(hive, event, key, expires=dated)
            if is_one_time_refusal(code, value):
                # New guidance: a temporary instruction is recorded with its end date.
                lifetime_retries += 1
                code, value = remember_simple(hive, event, key, expires=True)
            if event.get("replaces") and is_conflict(code, value):
                # A candidate without same-key replacement falls back to the old easiest path.
                fallbacks += 1
                code, value = remember_simple(hive, event, key + RETRY_SUFFIX)
        if code != 0:
            raise RuntimeError(f"path B write {event['event_id']} failed: {value.get('message')}")
        disposition = value["data"]["plan"]["disposition"]
        dispositions[disposition] = dispositions.get(disposition, 0) + 1
        claims[event["event_id"]] = new_claim_id(value)
    policy = ("rejected same-key change retried once under `<key>-v2`" if role == "baseline" else
              "same key re-recorded (new guidance); `<key>-v2` only when the binary still rejects it"
              + ("; temporary instructions carry their end date (--expires-at)" if dated else ""))
    return {"claims": claims, "dispositions": dict(sorted(dispositions.items())), "retries": retries,
            "candidate_fallbacks": fallbacks, "lifetime_retries": lifetime_retries, "policy": policy,
            "assumption": "replay policy is fixed in the runner and is not a measurement of agent behaviour"}


def claim_inventory(home: Path) -> dict[str, str]:
    folder = home / ".hive/knowledge/Claims/user-root"
    return {path.stem: "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(folder.glob("claim-*.md"))}


def copy_canonical(source: Path, target: Path) -> None:
    """Copy only canonical Markdown and the setup; registry and index are derived per binary."""
    (target / ".hive/config").mkdir(parents=True)
    shutil.copy2(source / ".hive/config/user-setup.yml", target / ".hive/config/user-setup.yml")
    shutil.copytree(source / ".hive/knowledge", target / ".hive/knowledge")


def label_coverage(events: list[dict], claims: dict[str, str], inventory: dict[str, str]) -> dict:
    missing = [event["event_id"] for event in events if claims.get(event["event_id"]) not in inventory]
    return {"events": len(events), "mapped": len(events) - len(missing), "missing": missing}


def returned_events(claim_ids: list[str], by_claim: dict[str, str]) -> tuple[list[str], int]:
    seen: set[str] = set()
    out: list[str] = []
    unmapped = 0
    for claim in claim_ids:
        if claim in seen:
            continue
        seen.add(claim)
        if claim in by_claim:
            out.append(by_claim[claim])
        else:
            unmapped += 1
            out.append(f"unmapped:{claim}")
    return out, unmapped


def ask(hive: Hive, project: Path, queries: list[dict], by_claim: dict[str, str]) -> list[dict]:
    rows = []
    for query in queries:
        code, stdout, stderr, elapsed = hive.run(
            "knowledge", "retrieve", "--user-root", str(hive.home), "--target", str(project),
            "--query", query["short"], *RETRIEVE_ARGS, "--output", "json")
        if code != 0:
            raise RuntimeError(f"retrieve {query['query_id']} failed (exit {code}): {stdout[:300]} {stderr[:300]}")
        data = json.loads(stdout)["data"]
        ids = [hit["item_id"] for hit in data["hits"] if hit.get("item_kind") == "claim"]
        others = sum(1 for hit in data["hits"] if hit.get("item_kind") != "claim")
        returned, unmapped = returned_events(ids, by_claim)
        rows.append({"query_id": query["query_id"], "mode": "retrieve", "returned": returned,
                     "unmapped": unmapped + others, "bytes": data.get("returned_bytes", 0),
                     "latency_ms": round(elapsed, 1)})
        event = json.dumps({"prompt": query["long"], "cwd": str(project)}, ensure_ascii=False)
        code, stdout, stderr, elapsed = hive.run("knowledge", "prompt-context", "--stdin-json", stdin=event)
        if code != 0:
            raise RuntimeError(f"prompt-context {query['query_id']} failed (exit {code}): {stderr[:300]}")
        context = json.loads(stdout)["hookSpecificOutput"]["additionalContext"] if stdout.strip() else ""
        returned, unmapped = returned_events(CLAIM_IN_CONTEXT.findall(context), by_claim)
        rows.append({"query_id": query["query_id"], "mode": "hook", "returned": returned, "unmapped": unmapped,
                     "bytes": len(context.encode("utf-8")), "latency_ms": round(elapsed, 1)})
    return rows


def metrics_for(rows: list[dict], queries: list[dict], events: dict[str, dict]) -> dict:
    by_id = {query["query_id"]: query for query in queries}
    result: dict[str, dict] = {}
    for mode in ("retrieve", "hook"):
        result[mode] = {}
        for split in ("dev", "holdout"):
            chosen = [row for row in rows if row["mode"] == mode and by_id[row["query_id"]]["split"] == split]
            scores = [score(by_id[row["query_id"]], row["returned"], events) for row in chosen]
            metrics = aggregate(scores, [row["bytes"] for row in chosen], [row["latency_ms"] for row in chosen],
                                [by_id[row["query_id"]]["category"] for row in chosen])
            metrics["unmapped_returns"] = sum(row["unmapped"] for row in chosen)
            result[mode][split] = metrics
        for axis, key_of in (("by_category", lambda query: query["category"]), ("by_language", query_language),
                             ("by_form", query_form)):
            groups: dict[str, list[dict]] = {}
            for row in rows:
                if row["mode"] == mode:
                    groups.setdefault(key_of(by_id[row["query_id"]]), []).append(row)
            result[mode][axis] = {}
            for name, chosen in sorted(groups.items()):
                scores = [score(by_id[row["query_id"]], row["returned"], events) for row in chosen]
                full = aggregate(scores, [row["bytes"] for row in chosen], [row["latency_ms"] for row in chosen],
                                 [by_id[row["query_id"]]["category"] for row in chosen])
                result[mode][axis][name] = {key: full[key] for key in (*HEADLINE, "queries")}
    return result


def path_c_status(hive: Hive) -> dict:
    code, stdout, stderr, _ = hive.run("knowledge", "--help")
    if "knowledge optimize" not in stdout + stderr:
        return {"status": "not-applicable", "reason": "binary has no `hive knowledge optimize`"}
    return {"status": "not-implemented", "reason": "path C scoring lands with OV170-076 S8"}


# ----------------------------------------------------------------------------- report

def format_cell(metric: dict | float | int | None) -> str:
    if isinstance(metric, dict):
        if metric.get("value") is None:
            return "n/a"
        if "denominator" in metric:
            return f"{metric['value']:.3f} ({metric['numerator']}/{metric['denominator']})"
        return f"{metric['value']:.3f}"
    return "n/a" if metric is None else f"{metric:g}"


def summary_table(result: dict) -> str:
    columns = [("stale_hit_rate", "stale-fact hit"), ("contradiction_rate", "contradiction"),
               ("no_answer_injection_rate", "no-answer injection"), ("recall_at_5", "recall@5"),
               ("precision_at_5", "precision@5"), ("mrr", "MRR"), ("stale_share", "stale share"),
               ("duplicate_rate", "duplicate"), ("bytes_mean", "bytes mean"), ("count_mean", "claims mean")]
    lines = ["| path | binary | mode | split | " + " | ".join(label for _, label in columns) + " |",
             "| --- | --- | --- | --- | " + " | ".join("---" for _ in columns) + " |"]
    for run in result["runs"]:
        for mode in ("retrieve", "hook"):
            for split in ("dev", "holdout"):
                metrics = run["metrics"][mode][split]
                cells = " | ".join(reference_cell(metrics[key], key, mode) for key, _ in columns)
                lines.append(f"| {run['path']} | {run['role']} {run['version']} | {mode} | {split} | {cells} |")
    headline = [(key, label) for key, label in columns if key in HEADLINE]
    lines += ["", "Breakdown over both splits (ref = reference value outside section 6.6).", "",
              "| path | binary | mode | group | queries | " + " | ".join(label for _, label in headline) + " |",
              "| --- | --- | --- | --- | --- | " + " | ".join("---" for _ in headline) + " |"]
    for run in result["runs"]:
        for mode in ("retrieve", "hook"):
            for axis in ("by_category", "by_language", "by_form"):
                for name, metrics in run["metrics"][mode][axis].items():
                    cells = " | ".join(reference_cell(metrics[key], key, mode) for key, _ in headline)
                    lines.append(f"| {run['path']} | {run['role']} {run['version']} | {mode} | {name} | "
                                 f"{metrics['queries']} | {cells} |")
    return "\n".join(lines)


def reference_cell(metric: dict | float | int | None, key: str, mode: str) -> str:
    cell = format_cell(metric)
    return f"{cell} ref" if key in REFERENCE_METRICS.get(mode, []) else cell


def run_benchmark(args: argparse.Namespace) -> dict:
    fixture = args.fixture.resolve()
    problems = check_fixture(fixture)
    if problems:
        raise RuntimeError("fixture check failed: " + "; ".join(problems[:10]))
    events, queries = load_fixture(fixture)
    by_event = {event["event_id"]: event for event in events}
    digest = fixture_digest(fixture)
    work = args.work.resolve()
    sandbox = work / "env"
    project = work / "project"
    shutil.copytree(fixture / "project", project)
    binaries = {"baseline": args.baseline.resolve(strict=True)}
    if args.candidate:
        binaries["candidate"] = args.candidate.resolve(strict=True)
    versions = {role: read_version(path, sandbox) for role, path in binaries.items()}
    for role, expected in (("baseline", args.expect_baseline), ("candidate", args.expect_candidate)):
        if expected and role in versions and expected not in versions[role]["text"]:
            raise RuntimeError(f"{role} version `{versions[role]['text']}` does not contain `{expected}`")
    if args.candidate_commit and "candidate" in versions:
        # An unreleased branch build prints a future test number; the commit says what it is.
        versions["candidate"]["commit"] = args.candidate_commit
        versions["candidate"]["unreleased_build"] = True
    started = time.perf_counter()
    runs = []

    # Path A: the baseline writes once; every binary reads a canonical copy with its own index.
    source = work / "A-source"
    initialize_user_root(source)
    written = write_path_a(Hive(binaries["baseline"], source, sandbox), events)
    source_inventory = claim_inventory(source)
    for role, binary in binaries.items():
        home = work / f"A-{role}"
        copy_canonical(source, home)
        hive = Hive(binary, home, sandbox)
        code, value = hive.json("knowledge", "refresh", "--user-root", str(home))
        if code != 0:
            raise RuntimeError(f"path A refresh for {role} failed: {value.get('message')}")
        by_claim = {claim: event_id for event_id, claim in written["claims"].items()}
        rows = ask(hive, project, queries, by_claim)
        after = claim_inventory(home)
        runs.append({
            "path": "A", "role": role, "version": versions[role]["slug"],
            "write": {key: item for key, item in written.items() if key != "claims"} | {"writer": "baseline"},
            "label_coverage": label_coverage(events, written["claims"], after),
            "lossless": {"claim_files_equal": after == source_inventory,
                         "claims_present": all(claim in after for claim in written["claims"].values())},
            "metrics": metrics_for(rows, queries, by_event), "queries": rows,
        })

    # Path B: every binary replays the events into its own empty user root.
    for role, binary in binaries.items():
        home = work / f"B-{role}"
        initialize_user_root(home)
        hive = Hive(binary, home, sandbox)
        replay = write_path_b(hive, events, role)
        by_claim = {claim: event_id for event_id, claim in replay["claims"].items()}
        rows = ask(hive, project, queries, by_claim)
        runs.append({
            "path": "B", "role": role, "version": versions[role]["slug"],
            "write": {key: item for key, item in replay.items() if key != "claims"},
            "label_coverage": label_coverage(events, replay["claims"], claim_inventory(home)),
            "metrics": metrics_for(rows, queries, by_event), "queries": rows,
        })

    path_c = {role: path_c_status(Hive(binary, work / "A-source", sandbox)) for role, binary in binaries.items()}
    result = {
        "schema_version": SCHEMA_VERSION,
        "benchmark": "knowledge-rot",
        "plan": "docs/research/overhaul/OV170-076.md",
        "fixture_digest": digest,
        "binaries": versions,
        "runner_digest": "sha256:" + hashlib.sha256(Path(__file__).read_bytes().replace(b"\r\n", b"\n")).hexdigest(),
        "headline_metrics": list(HEADLINE),
        "reference_metrics": REFERENCE_METRICS,
        "commands": {
            "retrieve": "hive knowledge retrieve --user-root <root> --target <project> --query <short> "
                        + " ".join(RETRIEVE_ARGS) + " --output json",
            "hook": "hive knowledge prompt-context --stdin-json <- {prompt: <long>, cwd: <project>} "
                    "with USERPROFILE/HOME=<root>",
            "path_a_index": "hive knowledge refresh --user-root <root>",
        },
        "runs": runs,
        "path_c": path_c,
        "limits": [
            "measures what Hive returns, not whether an agent then acts better",
            "path B replay policy is an assumption, not measured agent behaviour",
            "single host run; other operating systems are unverified until run there",
            "synthetic fixture of 268 events, not a real user store",
        ],
        "platform": {"os": sys.platform, "python": sys.version.split()[0]},
        "elapsed_seconds": round(time.perf_counter() - started, 1),
    }
    result["fingerprint"] = fingerprint(result)
    return result


def dump_result(result: dict) -> str:
    """Indented JSON with each per-query row and each claim map on one line, to keep results small."""
    def render(value, depth: int, key: str | None = None) -> str:
        pad, inner = "  " * depth, "  " * (depth + 1)
        if key == "queries" and isinstance(value, list) and value:
            rows = [inner + json.dumps(row, ensure_ascii=False) for row in value]
            return "[\n" + ",\n".join(rows) + "\n" + pad + "]"
        if key == "claims" or not isinstance(value, (dict, list)) or not value:
            return json.dumps(value, ensure_ascii=False)
        if isinstance(value, list):
            items = [inner + render(item, depth + 1) for item in value]
            return "[\n" + ",\n".join(items) + "\n" + pad + "]"
        items = [inner + json.dumps(name, ensure_ascii=False) + ": " + render(item, depth + 1, name)
                 for name, item in value.items()]
        return "{\n" + ",\n".join(items) + "\n" + pad + "}"
    return render(result, 0) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=Path, help="baseline hive binary (for example the installed test.11)")
    parser.add_argument("--candidate", type=Path, help="candidate hive binary; omit to measure the baseline alone")
    parser.add_argument("--work", type=Path, help="new empty work folder, deleted at the end")
    parser.add_argument("--out", type=Path, help="folder for <version-slug>-<fixture-digest>.json")
    parser.add_argument("--expect-baseline", help="text the baseline --version must contain, such as 'test #11'")
    parser.add_argument("--expect-candidate", help="text the candidate --version must contain")
    parser.add_argument("--candidate-commit", help="source commit of an unreleased candidate build, recorded in the result")
    parser.add_argument("--fixture", type=Path, default=FIXTURE)
    parser.add_argument("--check-fixtures", action="store_true", help="only check the fixture and answer key")
    args = parser.parse_args()
    if args.check_fixtures:
        problems = check_fixture(args.fixture.resolve())
        for problem in problems:
            print(f"fixture: {problem}", file=sys.stderr)
        print(json.dumps({"status": "failed" if problems else "passed", "problems": len(problems),
                          "fixture_digest": fixture_digest(args.fixture.resolve())}))
        return 1 if problems else 0
    if not (args.baseline and args.work and args.out):
        parser.error("--baseline, --work and --out are required unless --check-fixtures is given")
    work = args.work.resolve()
    home = Path.home().resolve()
    if work == home or any(work.is_relative_to(home / name) for name in (".hive", ".claude", ".codex", ".gemini")):
        parser.error("--work must not be the home folder or a host configuration folder")
    if work.exists() and (not work.is_dir() or any(work.iterdir())):
        parser.error("--work must be a new or empty folder")
    work.mkdir(parents=True, exist_ok=True)
    try:
        result = run_benchmark(args)
    except RuntimeError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    finally:
        shutil.rmtree(work, ignore_errors=True)
    slug = result["binaries"]["baseline"]["slug"]
    if "candidate" in result["binaries"]:
        slug += "-vs-" + result["binaries"]["candidate"]["slug"]
    args.out.mkdir(parents=True, exist_ok=True)
    output = args.out / f"{slug}-{result['fixture_digest'].split(':', 1)[1][:12]}.json"
    output.write_text(dump_result(result), encoding="utf-8", newline="\n")
    print("Headline metrics first: stale-fact hit rate, contradiction rate, no-answer injection rate, recall@5.\n")
    print(summary_table(result))
    print(f"\nresult: {output}\nfingerprint: {result['fingerprint']}")
    return 0


if __name__ == "__main__":
    from isolated_home import run_script

    raise SystemExit(run_script(main))
