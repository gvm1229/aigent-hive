#!/usr/bin/env python3
"""Check the model table and keep it and harness/roles/defaults.toml current from official docs.

`harness/roles/model-tiers.toml` is the only source of model names, tiers and source URLs.
This script reads public documentation pages only: no provider API, no credentials.

Exit codes: 0 when every source was read and every table model was seen; 1 when any source
failed, a response held no model IDs or missed a table model family, or a file was invalid.
On exit 1 no file is written.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import datetime as dt
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import tomllib
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
DEFAULTS_TOML = ROOT / "harness" / "roles" / "defaults.toml"
MODEL_TIERS_TOML = ROOT / "harness" / "roles" / "model-tiers.toml"
SCHEMA_VERSION = 1
FETCH_TIMEOUT_SECONDS = 15.0
USER_AGENT = "aigent-hive-role-models-sync/1.0 (+https://github.com/gvm1229/aigent-hive)"

# Floating selectors that never count as an exact model ID; table aliases are added at runtime.
FLOATING_WORDS = frozenset({"auto", "default", "latest"})

TOP_KEYS = {"schema_version", "serial", "published", "expires", "key_id", "roles", "difficulty", "hosts"}
ROLE_KEYS = {"tier", "effort", "escalate"}
ESCALATE_KEYS = {"tier", "effort"}
DIFFICULTY_KEYS = {"tier_shift", "effort"}
HOST_KEYS = {"provider", "sources", "verified", "spawn_id", "efforts_verified", "id_template", "id_verified", "models"}
MODEL_KEYS = {"tier", "name", "model", "alias", "efforts", "price_usd_per_mtok"}
SPAWN_IDS = {"model", "alias"}
MODEL_ID_RE = re.compile(r"[a-z0-9][a-z0-9._-]*")
# A model ID splits into prefix, numeric version and optional word suffix:
# vendor-big-5-5 -> ("vendor-big-", "5-5", ""), vendor-6.2-small -> ("vendor-", "6.2", "-small").
FAMILY_RE = re.compile(
    r"(?P<pre>[a-z][a-z0-9]*(?:-[a-z][a-z0-9]*)*-)(?P<ver>\d{1,3}(?:[.-]\d{1,3}){0,2})(?P<suf>(?:-[a-z][a-z0-9]*)*)"
)
HTML_TAG_RE = re.compile(r"<[^>]*>")
# The whole GPT-6.2 family is prohibited in Hive because it is faulty (maintainer decision
# 2026-12-17). The table may never name it and the sync never moves a model to it, even when
# it is the newest version on the official page; the previous version of the tier stays.
PROHIBITED_MODEL_RE = re.compile(r"gpt-6\.2(?:-[a-z0-9][a-z0-9._-]*)?")


def is_prohibited_model(model: str) -> bool:
    """True for `gpt-6.2` and every `gpt-6.2-*` model ID."""
    return PROHIBITED_MODEL_RE.fullmatch(model.strip().lower()) is not None


class SyncError(Exception):
    """A failure that must end the run with a non-zero exit code and no file change."""


@dataclass(frozen=True)
class Family:
    prefix: str
    suffix: str
    # Version separator the host uses ("." in vendor-6.2-small, "-" in vendor-big-5-5), so
    # vendor-62-small never reads as version 62. Page tags and attributes are dropped first.
    separator: str = "."

    def pattern(self) -> re.Pattern[str]:
        sep = re.escape(self.separator)
        return re.compile(
            rf"(?<![a-z0-9.-]){re.escape(self.prefix)}(\d{{1,3}}(?:{sep}\d{{1,3}}){{0,2}}){re.escape(self.suffix)}(?![a-z0-9])"
        )


@dataclass(frozen=True)
class ModelChange:
    provider: str
    old_model: str
    new_model: str
    tier: int


def parse_family(model: str) -> tuple[Family, tuple[int, ...]] | None:
    match = FAMILY_RE.fullmatch(model)
    if not match:
        return None
    version = tuple(int(part) for part in re.split(r"[.-]", match.group("ver")))
    return Family(match.group("pre"), match.group("suf")), version


def version_key(version: tuple[int, ...]) -> tuple[int, int, int]:
    padded = list(version[:3]) + [0] * max(0, 3 - len(version))
    return (padded[0], padded[1], padded[2])


def _date(value: object, where: str) -> dt.date:
    if isinstance(value, dt.date) and not isinstance(value, dt.datetime):
        return value
    if isinstance(value, str):
        try:
            return dt.date.fromisoformat(value)
        except ValueError as exc:
            raise ValueError(f"{where} must be a YYYY-MM-DD date: {value!r}") from exc
    raise ValueError(f"{where} must be a YYYY-MM-DD date: {value!r}")


def _unknown_keys(table: dict, allowed: set[str], where: str) -> None:
    extra = sorted(set(table) - allowed)
    if extra:
        raise ValueError(f"{where} has unknown keys {extra}; the table holds data fields only")


def _tier(value: object, where: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or not 1 <= value <= 4:
        raise ValueError(f"{where} must be a tier from 1 to 4: {value!r}")
    return value


def _effort(value: object, where: str) -> str:
    if not isinstance(value, str) or not re.fullmatch(r"[a-z]+", value):
        raise ValueError(f"{where} must be a lowercase effort word: {value!r}")
    return value


def validate_table(table: dict, *, allow_prohibited: bool = False) -> None:
    """Strictly check the model-table source; fail on anything that is not plain data.

    `allow_prohibited` is only for reading an older base table that predates the GPT-6.2 ban.
    """
    _unknown_keys(table, TOP_KEYS, "model-tiers.toml")
    if table.get("schema_version") != SCHEMA_VERSION:
        raise ValueError(f"model-tiers.toml schema_version must be {SCHEMA_VERSION}")
    serial = table.get("serial")
    if not isinstance(serial, int) or isinstance(serial, bool) or serial < 1:
        raise ValueError("model-tiers.toml serial must be a positive integer")
    published = _date(table.get("published"), "published")
    expires = _date(table.get("expires"), "expires")
    if expires <= published:
        raise ValueError("model-tiers.toml expires must be after published")
    if not isinstance(table.get("key_id"), str) or not table["key_id"]:
        raise ValueError("model-tiers.toml key_id must be a non-empty string")

    roles = table.get("roles")
    if not isinstance(roles, dict) or not roles:
        raise ValueError("model-tiers.toml [roles] must name at least one role")
    for name, role in roles.items():
        where = f"roles.{name}"
        if not isinstance(role, dict):
            raise ValueError(f"{where} must be a table")
        _unknown_keys(role, ROLE_KEYS, where)
        _tier(role.get("tier"), f"{where}.tier")
        _effort(role.get("effort"), f"{where}.effort")
        if "escalate" in role:
            escalate = role["escalate"]
            if not isinstance(escalate, dict):
                raise ValueError(f"{where}.escalate must be a table")
            _unknown_keys(escalate, ESCALATE_KEYS, f"{where}.escalate")
            _tier(escalate.get("tier"), f"{where}.escalate.tier")
            _effort(escalate.get("effort"), f"{where}.escalate.effort")

    difficulty = table.get("difficulty")
    if not isinstance(difficulty, dict) or not difficulty:
        raise ValueError("model-tiers.toml [difficulty] must name at least one level")
    for name, level in difficulty.items():
        where = f"difficulty.{name}"
        if not isinstance(level, dict):
            raise ValueError(f"{where} must be a table")
        _unknown_keys(level, DIFFICULTY_KEYS, where)
        shift = level.get("tier_shift")
        if not isinstance(shift, int) or isinstance(shift, bool) or not 0 <= shift <= 3:
            raise ValueError(f"{where}.tier_shift must be an integer from 0 to 3")
        if "effort" in level:
            _effort(level["effort"], f"{where}.effort")

    hosts = table.get("hosts")
    if not isinstance(hosts, dict) or not hosts:
        raise ValueError("model-tiers.toml [hosts] must name at least one host")
    for host_name, host in hosts.items():
        where = f"hosts.{host_name}"
        if not isinstance(host, dict):
            raise ValueError(f"{where} must be a table")
        _unknown_keys(host, HOST_KEYS, where)
        if not isinstance(host.get("provider"), str) or not host["provider"]:
            raise ValueError(f"{where}.provider must be a non-empty string")
        sources = host.get("sources")
        if not isinstance(sources, list) or not sources:
            raise ValueError(f"{where}.sources must list at least one official page")
        for url in sources:
            if not isinstance(url, str) or not re.fullmatch(r"https://[a-z0-9.-]+/[^\s\"'<>]*", url):
                raise ValueError(f"{where}.sources entries must be plain https URLs: {url!r}")
        _date(host.get("verified"), f"{where}.verified")
        if host.get("spawn_id") not in SPAWN_IDS:
            raise ValueError(f"{where}.spawn_id must be one of {sorted(SPAWN_IDS)}")
        for flag in ("efforts_verified", "id_verified"):
            if flag in host and not isinstance(host[flag], bool):
                raise ValueError(f"{where}.{flag} must be true or false")
        if "id_template" in host:
            template = host["id_template"]
            if not isinstance(template, str) or "{model}" not in template or "{effort}" not in template:
                raise ValueError(f"{where}.id_template must contain {{model}} and {{effort}}")
        models = host.get("models")
        if not isinstance(models, list) or not models:
            raise ValueError(f"{where}.models must list at least one model")
        seen: set[str] = set()
        for index, entry in enumerate(models):
            m_where = f"{where}.models[{index}]"
            if not isinstance(entry, dict):
                raise ValueError(f"{m_where} must be a table")
            _unknown_keys(entry, MODEL_KEYS, m_where)
            _tier(entry.get("tier"), f"{m_where}.tier")
            if not isinstance(entry.get("name"), str) or not entry["name"]:
                raise ValueError(f"{m_where}.name must be a non-empty string")
            model = entry.get("model")
            if not isinstance(model, str) or not MODEL_ID_RE.fullmatch(model):
                raise ValueError(f"{m_where}.model must be an exact lowercase model ID: {model!r}")
            if parse_family(model) is None:
                raise ValueError(f"{m_where}.model has no version number to follow: {model!r}")
            if is_prohibited_model(model) and not allow_prohibited:
                raise ValueError(f"{m_where}.model {model!r} is in the prohibited GPT-6.2 family")
            if model in seen:
                raise ValueError(f"{m_where}.model repeats {model!r}")
            seen.add(model)
            if host.get("spawn_id") == "alias" and not isinstance(entry.get("alias"), str):
                raise ValueError(f"{m_where}.alias is required when spawn_id is alias")
            efforts = entry.get("efforts")
            if not isinstance(efforts, list) or not efforts:
                raise ValueError(f"{m_where}.efforts must list at least one effort")
            for effort in efforts:
                _effort(effort, f"{m_where}.efforts")
            price = entry.get("price_usd_per_mtok")
            if price is not None and (
                not isinstance(price, list)
                or len(price) != 2
                or not all(isinstance(p, (int, float)) and not isinstance(p, bool) and p >= 0 for p in price)
            ):
                raise ValueError(f"{m_where}.price_usd_per_mtok must be [input, output]")
        for role_name, role in roles.items():
            if not any(m["tier"] == role["tier"] for m in models):
                raise ValueError(f"{where} has no tier {role['tier']} model for role {role_name}")


def table_aliases(table: dict) -> set[str]:
    return {
        entry["alias"]
        for host in table["hosts"].values()
        for entry in host["models"]
        if isinstance(entry.get("alias"), str)
    }


def is_exact_model_id(model: str, table: dict) -> bool:
    if not isinstance(model, str) or not MODEL_ID_RE.fullmatch(model):
        return False
    if model in FLOATING_WORDS or model in table_aliases(table) or model.endswith("-latest"):
        return False
    return True


def split_host_id(host: dict, model_id: str) -> tuple[str, str | None]:
    """Split a host spawn ID into (table model, effort) with the host's ID template."""
    template = host.get("id_template")
    if not template:
        return model_id, None
    pattern = re.escape(template)
    pattern = pattern.replace(re.escape("{model}"), r"(?P<model>[a-z0-9][a-z0-9._-]*?)")
    pattern = pattern.replace(re.escape("{effort}"), r"(?P<effort>[a-z]+)")
    match = re.fullmatch(pattern, model_id)
    if not match:
        return model_id, None
    return match.group("model"), match.group("effort")


def validate_defaults(defaults: dict, table: dict) -> None:
    """Check defaults.toml shape and that every provider role matches the table's [roles]."""
    validate_table(table)
    roles = table["roles"]
    hosts = table["hosts"]
    if defaults.get("schema_version") != 1:
        raise ValueError("defaults.toml schema_version must be 1")
    d_roles = defaults.get("roles")
    if not isinstance(d_roles, dict) or set(d_roles) != set(roles):
        raise ValueError(f"defaults.toml roles must be exactly {sorted(roles)}")
    providers = defaults.get("providers")
    if not isinstance(providers, dict) or set(providers) != set(hosts):
        raise ValueError(f"defaults.toml providers must be exactly the table hosts {sorted(hosts)}")
    for provider, host in hosts.items():
        p_roles = providers[provider].get("roles", {})
        if set(p_roles) != set(roles):
            raise ValueError(f"providers.{provider}.roles must be exactly {sorted(roles)}")
        for role_name, role in roles.items():
            entry = p_roles[role_name]
            model_id = entry.get("model", "")
            effort = entry.get("effort", "")
            where = f"providers.{provider}.roles.{role_name}"
            if not is_exact_model_id(model_id, table):
                raise ValueError(f"{where}: {model_id!r} is not an exact model ID")
            if is_prohibited_model(model_id):
                raise ValueError(f"{where}: {model_id!r} is in the prohibited GPT-6.2 family")
            base, id_effort = split_host_id(host, model_id)
            if id_effort is not None and id_effort != effort:
                raise ValueError(f"{where}: ID effort {id_effort!r} differs from effort {effort!r}")
            expected = [m for m in host["models"] if m["tier"] == role["tier"]]
            match = next((m for m in expected if m["model"] == base), None)
            if match is None:
                names = [m["model"] for m in expected]
                raise ValueError(f"{where}: {base!r} is not the table's tier {role['tier']} model {names}")
            if effort != role["effort"]:
                raise ValueError(f"{where}: effort {effort!r} differs from the table's {role['effort']!r}")
            if effort not in match["efforts"]:
                raise ValueError(f"{where}: effort {effort!r} is not listed for {base!r}")


def host_separator(host: dict) -> str:
    """The version separator of the host's multi-part versions; "." when none has one."""
    for entry in host["models"]:
        match = FAMILY_RE.fullmatch(entry["model"])
        if match:
            for char in match.group("ver"):
                if char in ".-":
                    return char
    return "."


def table_families(host: dict) -> dict[Family, tuple[tuple[int, int, int], str]]:
    separator = host_separator(host)
    families: dict[Family, tuple[tuple[int, int, int], str]] = {}
    for entry in host["models"]:
        parsed = parse_family(entry["model"])
        assert parsed is not None  # validate_table guarantees a version
        family, version = parsed
        families[Family(family.prefix, family.suffix, separator)] = (version_key(version), entry["model"])
    return families


def page_text(payload: str) -> str:
    """Lowercase visible text: tags and their attributes (ids, links) are not model mentions."""
    return HTML_TAG_RE.sub(" ", payload).lower()


def extract_model_ids(host: dict, payload: str | list[str]) -> list[str]:
    """Find IDs of the host's table families in page text or a list of IDs."""
    text = page_text(payload) if isinstance(payload, str) else "\n".join(str(i).lower() for i in payload)
    found: set[str] = set()
    for family in table_families(host):
        for match in family.pattern().finditer(text):
            found.add(f"{family.prefix}{match.group(1)}{family.suffix}")
    return sorted(found)


def fetch_url(url: str, timeout: float = FETCH_TIMEOUT_SECONDS) -> str:
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(request, timeout=timeout) as response:
        status = getattr(response, "status", 200)
        if status != 200:
            raise urllib.error.URLError(f"HTTP {status}")
        return response.read().decode("utf-8", errors="replace")


def fetch_official_metadata(table: dict) -> tuple[dict[str, list[str]], dict[str, str]]:
    """Read every source page of every host; record each failure instead of hiding it."""
    observed: dict[str, list[str]] = {}
    errors: dict[str, str] = {}
    for provider, host in table["hosts"].items():
        texts: list[str] = []
        failures: list[str] = []
        for url in host["sources"]:
            try:
                texts.append(fetch_url(url))
            except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
                failures.append(f"{url}: {exc}")
        observed[provider] = extract_model_ids(host, "\n".join(texts))
        if failures:
            errors[provider] = "; ".join(failures)
    return observed, errors


def load_snapshot(path: Path, table: dict) -> dict[str, list[str]]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError("snapshot must be a JSON object keyed by provider")
    result: dict[str, list[str]] = {}
    for provider, host in table["hosts"].items():
        entry = raw.get(provider, [])
        if not isinstance(entry, (list, str)):
            raise ValueError(f"snapshot entry for {provider} must be a list or string")
        result[provider] = extract_model_ids(host, entry)
    return result


def response_errors(table: dict, observed: dict[str, list[str]]) -> dict[str, str]:
    """A response with no model IDs, or without a table model family, is a failed read."""
    errors: dict[str, str] = {}
    for provider, host in table["hosts"].items():
        ids = observed.get(provider, [])
        if not ids:
            errors[provider] = "response held no model IDs of the table's families"
            continue
        seen = {(parse_family(model)[0].prefix, parse_family(model)[0].suffix) for model in ids}  # type: ignore[index]
        missing = sorted(
            model for family, (_, model) in table_families(host).items() if (family.prefix, family.suffix) not in seen
        )
        if missing:
            errors[provider] = f"response is missing table model families: {missing}"
    return errors


def plan_updates(table: dict, observed: dict[str, list[str]]) -> list[ModelChange]:
    """Pick a newer version of the same family only; never change a tier or add a family.

    A prohibited GPT-6.2 model is never picked, so its tier keeps the previous version.
    """
    changes: list[ModelChange] = []
    for provider, host in table["hosts"].items():
        best: dict[tuple[str, str], tuple[tuple[int, int, int], str]] = {}
        for model in observed.get(provider, []):
            if not is_exact_model_id(model, table) or is_prohibited_model(model):
                continue
            parsed = parse_family(model)
            if parsed is None:
                continue
            family, version = parsed
            key = version_key(version)
            name = (family.prefix, family.suffix)
            if name not in best or key > best[name][0]:
                best[name] = (key, model)
        for entry in host["models"]:
            family, version = parse_family(entry["model"])  # type: ignore[misc]
            newest = best.get((family.prefix, family.suffix))
            if newest is not None and newest[0] > version_key(version):
                changes.append(ModelChange(provider, entry["model"], newest[1], entry["tier"]))
    return changes


def _display_version(model: str) -> str:
    match = FAMILY_RE.fullmatch(model)
    assert match is not None
    return ".".join(re.split(r"[.-]", match.group("ver")))


def apply_changes_to_table(text: str, changes: list[ModelChange]) -> tuple[str, list[str]]:
    """Rewrite `model` lines and the version inside `name`; return names needing a human."""
    if not changes:
        return text, []
    by_old = {c.old_model: c for c in changes}
    lines = text.splitlines(keepends=True)
    model_re = re.compile(r'^(\s*model\s*=\s*")([^"]+)("\s*)$')
    name_re = re.compile(r'^(\s*name\s*=\s*")([^"]+)("\s*)$')
    review: list[str] = []
    block_start = 0
    for index, line in enumerate(lines):
        stripped = line.rstrip("\r\n")
        if stripped.strip().startswith("["):
            block_start = index
            continue
        match = model_re.match(stripped)
        if not match or match.group(2) not in by_old:
            continue
        change = by_old[match.group(2)]
        newline = line[len(stripped):]
        lines[index] = f"{match.group(1)}{change.new_model}{match.group(3)}{newline}"
        old_display = _display_version(change.old_model)
        new_display = _display_version(change.new_model)
        for name_index in range(block_start, len(lines)):
            name_line = lines[name_index].rstrip("\r\n")
            if name_index > index and name_line.strip().startswith("["):
                break
            name_match = name_re.match(name_line)
            if not name_match:
                continue
            name = name_match.group(2)
            pattern = rf"(?<![\d.]){re.escape(old_display)}(?![\d.])"
            if len(re.findall(pattern, name)) == 1:
                new_name = re.sub(pattern, new_display, name)
                name_newline = lines[name_index][len(name_line):]
                lines[name_index] = f"{name_match.group(1)}{new_name}{name_match.group(3)}{name_newline}"
            else:
                review.append(change.new_model)
            break
    return "".join(lines), review


def apply_changes_to_defaults(text: str, table: dict, changes: list[ModelChange]) -> str:
    """Rewrite only the changed `model = "..."` lines, keeping comments and layout."""
    if not changes:
        return text
    by_provider: dict[str, dict[str, str]] = {}
    for change in changes:
        by_provider.setdefault(change.provider, {})[change.old_model] = change.new_model
    section_re = re.compile(r"^\s*\[providers\.([a-z0-9_-]+)\.roles\.([a-z0-9_-]+)\]\s*$")
    model_re = re.compile(r'^(\s*model\s*=\s*")([^"]+)("\s*)$')
    provider: str | None = None
    updated: list[str] = []
    for line in text.splitlines(keepends=True):
        stripped = line.rstrip("\r\n")
        newline = line[len(stripped):]
        section = section_re.match(stripped)
        if section:
            provider = section.group(1)
        elif stripped.strip().startswith("["):
            provider = None
        match = model_re.match(stripped)
        if provider in by_provider and match:
            host = table["hosts"][provider]
            base, effort = split_host_id(host, match.group(2))
            if base in by_provider[provider]:
                new_base = by_provider[provider][base]
                template = host.get("id_template")
                new_id = template.format(model=new_base, effort=effort) if template and effort else new_base
                updated.append(f"{match.group(1)}{new_id}{match.group(3)}{newline}")
                continue
        updated.append(line)
    return "".join(updated)


TABLE_LIFETIME_DAYS = 120
RELEASE_FIELD_RE = re.compile(r'^(serial|published|expires)(\s*=\s*)("[^"]*"|\d+)(\s*(?:#.*)?)$')


def bump_release_fields(text: str, today: dt.date) -> str:
    """Set serial + 1, published = today and expires = today + 120 days; touch no other byte.

    Every table change is a new signed publication (OV170-155), so the weekly sync and the
    renewal PR both move these three top-level fields together and nothing else.
    """
    table = tomllib.loads(text)
    values = {
        "serial": str(int(table["serial"]) + 1),
        "published": f'"{today.isoformat()}"',
        "expires": f'"{(today + dt.timedelta(days=TABLE_LIFETIME_DAYS)).isoformat()}"',
    }
    lines = text.splitlines(keepends=True)
    seen: set[str] = set()
    for index, line in enumerate(lines):
        stripped = line.rstrip("\r\n")
        if stripped.lstrip().startswith("["):
            break
        match = RELEASE_FIELD_RE.match(stripped)
        if not match or match.group(1) in seen:
            continue
        key = match.group(1)
        seen.add(key)
        lines[index] = f"{key}{match.group(2)}{values[key]}{match.group(4)}{line[len(stripped):]}"
    if seen != set(values):
        raise ValueError(f"model-tiers.toml top-level fields not found for release bump: {sorted(set(values) - seen)}")
    return "".join(lines)


def write_atomically(path: Path, text: str) -> None:
    handle, temp_name = tempfile.mkstemp(prefix=f".{path.name}.", dir=path.parent)
    try:
        with os.fdopen(handle, "w", encoding="utf-8", newline="\n") as stream:
            stream.write(text)
        os.replace(temp_name, path)
    except BaseException:
        Path(temp_name).unlink(missing_ok=True)
        raise


def render_pr_body(table: dict, changes: list[ModelChange], review: list[str]) -> str:
    lines = [
        "## 모델 표 주간 동기화",
        "",
        "공식 모델 문서에서 같은 계열의 새 버전을 찾아 `harness/roles/model-tiers.toml`과 "
        "`harness/roles/defaults.toml`을 함께 갱신한 자동 PR입니다. 자동 병합하지 않으므로 "
        "검토 후 `develop`에 병합하세요.",
        "",
    ]
    if changes:
        lines.append("| Host | Tier | Before | After |")
        lines.append("| --- | --- | --- | --- |")
        for change in changes:
            lines.append(f"| `{change.provider}` | {change.tier} | `{change.old_model}` | `{change.new_model}` |")
        lines.append("")
        lines.append("가격(`price_usd_per_mtok`), 수준 목록(`efforts`), 확인 날짜(`verified`)는 자동으로 바꾸지 않습니다. 병합 전 공식 문서로 확인하세요.")
        if review:
            lines.append(f"이름(`name`)을 자동으로 고치지 못한 모델: {', '.join(f'`{m}`' for m in review)}")
        lines.append("")
    else:
        lines.append("변경된 모델이 없습니다.")
        lines.append("")
    lines.append("### 확인한 공식 출처")
    for provider, host in table["hosts"].items():
        for url in host["sources"]:
            lines.append(f"- `{provider}`: {url}")
    lines.append("")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--defaults", type=Path, default=DEFAULTS_TOML)
    parser.add_argument("--table", type=Path, default=MODEL_TIERS_TOML)
    parser.add_argument("--snapshot", type=Path, default=None, help="Offline JSON snapshot of provider pages or IDs")
    parser.add_argument("--apply", action="store_true", help="Write the updated table and defaults when changes exist")
    parser.add_argument("--check", action="store_true", help="Validate the table and defaults only; no fetch, no write")
    parser.add_argument(
        "--today",
        type=dt.date.fromisoformat,
        default=dt.datetime.now(dt.timezone.utc).date(),
        help="Publication date written into a changed table (YYYY-MM-DD, default UTC today)",
    )
    parser.add_argument("--pr-body", type=Path, default=None, help="Write the markdown PR summary to this path")
    args = parser.parse_args(argv)

    report: dict = {
        "schema_version": 1,
        "defaults": str(args.defaults),
        "table": str(args.table),
        "changed": False,
        "applied": False,
        "changes": [],
        "observed_counts": {},
        "errors": {},
    }
    try:
        table_text = args.table.read_text(encoding="utf-8")
        defaults_text = args.defaults.read_text(encoding="utf-8")
        table = tomllib.loads(table_text)
        validate_defaults(tomllib.loads(defaults_text), table)
        if args.check:
            print(json.dumps(report, ensure_ascii=False, indent=2))
            return 0

        if args.snapshot is not None:
            observed = load_snapshot(args.snapshot, table)
            errors: dict[str, str] = {}
        else:
            observed, errors = fetch_official_metadata(table)
        report["observed_counts"] = {provider: len(ids) for provider, ids in observed.items()}
        for provider, message in response_errors(table, observed).items():
            errors.setdefault(provider, message)
        if errors:
            report["errors"] = errors
            raise SyncError("one or more official sources failed or returned an unusable response")

        changes = plan_updates(table, observed)
        report["changed"] = bool(changes)
        report["changes"] = [
            {"provider": c.provider, "tier": c.tier, "old_model": c.old_model, "new_model": c.new_model}
            for c in changes
        ]
        new_table_text, review = apply_changes_to_table(table_text, changes)
        if changes:
            # A changed table is a new publication: the signing PR check requires serial + 1.
            new_table_text = bump_release_fields(new_table_text, args.today)
        new_table = tomllib.loads(new_table_text)
        new_defaults_text = apply_changes_to_defaults(defaults_text, table, changes)
        validate_defaults(tomllib.loads(new_defaults_text), new_table)
        if args.apply and changes:
            write_atomically(args.table, new_table_text)
            write_atomically(args.defaults, new_defaults_text)
            report["applied"] = True
        if args.pr_body is not None:
            args.pr_body.parent.mkdir(parents=True, exist_ok=True)
            args.pr_body.write_text(render_pr_body(new_table, changes, review), encoding="utf-8", newline="\n")
    except (SyncError, ValueError, OSError, tomllib.TOMLDecodeError) as exc:
        report["failure"] = str(exc)
        print(json.dumps(report, ensure_ascii=False, indent=2))
        print(f"sync-role-models: failed: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
