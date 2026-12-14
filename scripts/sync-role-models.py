#!/usr/bin/env python3
"""Check and deterministically update harness/roles/defaults.toml from official provider model docs.

Read-only public documentation fetch only — never calls provider APIs or reads credentials.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import re
import sys
import tomllib
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
DEFAULTS_TOML = ROOT / "harness" / "roles" / "defaults.toml"

CANONICAL_ROLES = ("orchestrator", "worker", "advisor")
CANONICAL_PROVIDERS = ("codex", "claude", "antigravity")
FORBIDDEN_FRAGMENTS = ("astra",)
FLOATING_ALIASES = frozenset({"auto", "default", "latest", "sonnet", "opus", "haiku"})

OFFICIAL_SOURCES: dict[str, str] = {
    "codex": "https://developers.openai.com/codex/models",
    "claude": "https://docs.anthropic.com/en/docs/about-claude/models/overview",
    "antigravity": "https://ai.google.dev/gemini-api/docs/models",
}

# Exact model ID patterns per provider (public docs text -> candidate model IDs).
MODEL_PATTERNS: dict[str, re.Pattern[str]] = {
    "codex": re.compile(r"\bgpt-\d+(?:\.\d+)?-(?:terra|luna|sol)\b"),
    "claude": re.compile(r"\bclaude-(?:sonnet|opus|haiku)-\d+(?:-\d+)?\b"),
    "antigravity": re.compile(r"\bgemini-\d+(?:\.\d+)?-neon-(?:high|medium|low)\b"),
}


@dataclass(frozen=True)
class ModelChange:
    provider: str
    role: str
    old_model: str
    new_model: str
    effort: str


def is_valid_model_id(model: str) -> bool:
    if not model or model in FLOATING_ALIASES or model.endswith("-latest"):
        return False
    lower = model.lower()
    if any(fragment in lower for fragment in FORBIDDEN_FRAGMENTS):
        return False
    return bool(re.fullmatch(r"[a-z0-9][a-z0-9._-]*", model))


def family_and_version(provider: str, model: str) -> tuple[str, tuple[int, ...]] | None:
    """Split a model ID into (cost-tier family, numeric version tuple) for safe monotonic upgrades."""
    if not is_valid_model_id(model):
        return None
    if provider == "codex":
        match = re.fullmatch(r"gpt-(\d+(?:\.\d+)?)-([a-z]+)", model)
        if not match:
            return None
        version = tuple(int(part) for part in match.group(1).split("."))
        return (f"gpt-{match.group(2)}", version)
    if provider == "claude":
        match = re.fullmatch(r"claude-([a-z]+)-(\d+(?:-\d+)?)", model)
        if not match:
            return None
        version = tuple(int(part) for part in match.group(2).split("-"))
        return (f"claude-{match.group(1)}", version)
    if provider == "antigravity":
        match = re.fullmatch(r"gemini-(\d+(?:\.\d+)?)-([a-z]+-[a-z]+)", model)
        if not match:
            return None
        version = tuple(int(part) for part in match.group(1).split("."))
        return (f"gemini-{match.group(2)}", version)
    return None


def version_key(version: tuple[int, ...]) -> tuple[int, int, int]:
    padded = list(version[:3]) + [0] * max(0, 3 - len(version))
    return (padded[0], padded[1], padded[2])


def extract_model_ids(provider: str, payload: str | list[str]) -> list[str]:
    if isinstance(payload, list):
        candidates = [str(item).strip() for item in payload]
    else:
        pattern = MODEL_PATTERNS[provider]
        candidates = pattern.findall(payload)
    unique = {m for m in candidates if is_valid_model_id(m)}
    return sorted(unique)


def fetch_official_metadata(timeout: float = 15.0) -> tuple[dict[str, list[str]], dict[str, str]]:
    observed: dict[str, list[str]] = {}
    errors: dict[str, str] = {}
    headers = {"User-Agent": "aigent-hive-role-models-sync/1.0 (+https://github.com/gvm1229/aigent-hive)"}
    for provider, url in OFFICIAL_SOURCES.items():
        request = urllib.request.Request(url, headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                text = response.read().decode("utf-8", errors="replace")
            observed[provider] = extract_model_ids(provider, text)
        except (urllib.error.URLError, TimeoutError, OSError) as exc:
            observed[provider] = []
            errors[provider] = str(exc)
    return observed, errors


def load_snapshot(path: Path) -> dict[str, list[str]]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError("snapshot must be a JSON object keyed by provider")
    result: dict[str, list[str]] = {}
    for provider in CANONICAL_PROVIDERS:
        entry = raw.get(provider, [])
        if isinstance(entry, (list, str)):
            result[provider] = extract_model_ids(provider, entry)
        else:
            raise ValueError(f"snapshot entry for {provider} must be a list or string")
    return result


def validate_defaults(data: dict) -> None:
    if data.get("schema_version") != 1:
        raise ValueError("defaults.toml schema_version must be 1")
    roles = data.get("roles")
    if not isinstance(roles, dict) or set(roles.keys()) != set(CANONICAL_ROLES):
        raise ValueError(f"defaults.toml roles must be exactly {CANONICAL_ROLES}")
    providers = data.get("providers")
    if not isinstance(providers, dict) or set(providers.keys()) != set(CANONICAL_PROVIDERS):
        raise ValueError(f"defaults.toml providers must be exactly {CANONICAL_PROVIDERS}")
    for provider in CANONICAL_PROVIDERS:
        p_roles = providers[provider].get("roles", {})
        if set(p_roles.keys()) != set(CANONICAL_ROLES):
            raise ValueError(f"providers.{provider}.roles must be exactly {CANONICAL_ROLES}")
        for role in CANONICAL_ROLES:
            entry = p_roles[role]
            model = entry.get("model", "")
            effort = entry.get("effort", "")
            if not is_valid_model_id(model):
                raise ValueError(f"invalid model id for {provider}.{role}: {model!r}")
            if effort not in {"low", "medium", "high", "max"}:
                raise ValueError(f"invalid effort for {provider}.{role}: {effort!r}")


def plan_updates(data: dict, observed: dict[str, list[str]]) -> list[ModelChange]:
    validate_defaults(data)
    changes: list[ModelChange] = []
    for provider in CANONICAL_PROVIDERS:
        candidates = observed.get(provider, [])
        best_by_family: dict[str, tuple[tuple[int, int, int], str]] = {}
        for model in candidates:
            parsed = family_and_version(provider, model)
            if parsed is None:
                continue
            family, ver = parsed
            key = version_key(ver)
            existing = best_by_family.get(family)
            if existing is None or key > existing[0]:
                best_by_family[family] = (key, model)
        for role in CANONICAL_ROLES:
            entry = data["providers"][provider]["roles"][role]
            current_model = entry["model"]
            parsed = family_and_version(provider, current_model)
            if parsed is None:
                continue
            family, current_ver = parsed
            best = best_by_family.get(family)
            if best is not None and best[0] > version_key(current_ver):
                changes.append(
                    ModelChange(
                        provider=provider,
                        role=role,
                        old_model=current_model,
                        new_model=best[1],
                        effort=entry["effort"],
                    )
                )
    return changes


def apply_changes_to_toml(text: str, changes: list[ModelChange]) -> str:
    """Update only the exact changed `model = "..."` lines in-place, preserving comments and formatting."""
    if not changes:
        return text
    change_map = {(c.provider, c.role): c for c in changes}
    lines = text.splitlines(keepends=True)
    current_section: tuple[str, str] | None = None
    section_re = re.compile(r"^\s*\[providers\.([a-z0-9_-]+)\.roles\.([a-z0-9_-]+)\]\s*$")
    model_re = re.compile(r'^(\s*model\s*=\s*")([^"]+)("\s*)$')
    updated: list[str] = []
    for line in lines:
        stripped = line.rstrip("\r\n")
        newline = line[len(stripped):]
        sec_match = section_re.match(stripped)
        if sec_match:
            current_section = (sec_match.group(1), sec_match.group(2))
            updated.append(line)
            continue
        if stripped.startswith("["):
            current_section = None
            updated.append(line)
            continue
        if current_section in change_map:
            m_match = model_re.match(stripped)
            if m_match:
                change = change_map[current_section]
                updated.append(f"{m_match.group(1)}{change.new_model}{m_match.group(3)}{newline}")
                continue
        updated.append(line)
    result = "".join(updated)
    validate_defaults(tomllib.loads(result))
    return result


def render_pr_body(changes: list[ModelChange], errors: dict[str, str]) -> str:
    lines = [
        "## 역할 기본 모델 표 주간 동기화",
        "",
        "공식 제공자 모델 문서를 확인해 `harness/roles/defaults.toml`의 같은 비용 티어 내 최신 모델로 갱신한 자동 PR입니다. 자동 병합하지 않으므로 검토 후 `develop`에 병합하세요.",
        "",
    ]
    if changes:
        lines.append("| Provider | Role | Before | After | Effort |")
        lines.append("| --- | --- | --- | --- | --- |")
        for change in changes:
            lines.append(
                f"| `{change.provider}` | `{change.role}` | `{change.old_model}` | `{change.new_model}` | `{change.effort}` |"
            )
        lines.append("")
    else:
        lines.append("변경된 모델이 없습니다.")
        lines.append("")
    lines.append("### 확인한 공식 출처")
    for provider, url in OFFICIAL_SOURCES.items():
        status = f" (조회 실패: {errors[provider]})" if provider in errors else ""
        lines.append(f"- `{provider}`: {url}{status}")
    lines.append("")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--defaults", type=Path, default=DEFAULTS_TOML)
    parser.add_argument("--snapshot", type=Path, default=None, help="Offline JSON snapshot of provider model IDs")
    parser.add_argument("--apply", action="store_true", help="Write updated defaults.toml when changes exist")
    parser.add_argument("--check", action="store_true", help="Validate defaults.toml without writing")
    parser.add_argument("--pr-body", type=Path, default=None, help="Write markdown PR summary to this path")
    args = parser.parse_args(argv)

    original_text = args.defaults.read_text(encoding="utf-8")
    data = tomllib.loads(original_text)
    validate_defaults(data)

    if args.snapshot is not None:
        observed = load_snapshot(args.snapshot)
        errors: dict[str, str] = {}
    else:
        observed, errors = fetch_official_metadata()

    changes = plan_updates(data, observed)
    if args.apply and changes:
        updated_text = apply_changes_to_toml(original_text, changes)
        args.defaults.write_text(updated_text, encoding="utf-8", newline="\n")

    if args.pr_body is not None:
        args.pr_body.parent.mkdir(parents=True, exist_ok=True)
        args.pr_body.write_text(render_pr_body(changes, errors), encoding="utf-8", newline="\n")

    report = {
        "schema_version": 1,
        "defaults": str(args.defaults),
        "changed": bool(changes),
        "applied": bool(args.apply and changes),
        "changes": [
            {
                "provider": c.provider,
                "role": c.role,
                "old_model": c.old_model,
                "new_model": c.new_model,
                "effort": c.effort,
            }
            for c in changes
        ],
        "observed_counts": {provider: len(models) for provider, models in observed.items()},
        "errors": errors,
    }
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
