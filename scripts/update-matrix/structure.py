"""What "only the 0.17.0 structure remains" means for the update matrix (upgrade contract U2).

Project paths come from the product itself: every old settings file listed in
crates/hive-core/src/project_store.rs `STORED` must be gone after the update, and
`.hive/project.toml` plus `.hive/project.lock` must exist. The user root must carry the
first-run migration marker (OV170-089 3.2). When the OV170-088 state registry
(crates/hive-core/src/state_registry.rs) lands, add its legacy entries to LEGACY_USER_PATHS.
When the Markdown global Wiki is on, every registered project must also have a project-catalog
entry in collections.yml and a card under .hive/index/project-cards/ (cross-project knowledge).
Every `hive knowledge remember` command in the Hive-managed guidance blocks and the installed
knowledge Skills must name a scope (`--scope`, or a `--batch` file that carries one per fact),
because a remember without a scope records nothing since cross-project PR-B.
"""

from __future__ import annotations

import json
import re
import tomllib
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
PROJECT_STORE = ROOT / "crates/hive-core/src/project_store.rs"
SETTINGS = ".hive/project.toml"
LOCK = ".hive/project.lock"
REGISTRY = ".hive/config/projects.yml"
USER_SETUP = ".hive/config/user-setup.yml"
COLLECTIONS = ".hive/config/collections.yml"
CARDS = ".hive/index/project-cards"
GUIDANCE = (".claude/CLAUDE.md", ".codex/AGENTS.md", ".codex/AGENTS.override.md", ".gemini/GEMINI.md")
BLOCK = re.compile(r"<!-- AIGENT-HIVE:USER:START -->(.*?)<!-- AIGENT-HIVE:USER:END -->", re.S)
REMEMBER = re.compile(r"hive knowledge remember[^`\n]*")
KNOWLEDGE_SKILLS = ("knowledge-capture",)
# Pre-0.14 user setup progress location; 0.14.0 moved it under setup-progress/.
LEGACY_USER_PATHS = (".hive/config/user-setup-progress.yml",)


def stored_paths(source: str | None = None) -> list[str]:
    """Old project settings paths from the `STORED` table, in source order."""
    text = PROJECT_STORE.read_text(encoding="utf-8") if source is None else source
    table = text.split("pub const STORED", 1)
    if len(table) != 2:
        raise ValueError("project_store.rs has no STORED table")
    body = table[1].split("];", 1)[0]
    paths = re.findall(r'path:\s*"([^"]+)"', body)
    if not paths:
        raise ValueError("STORED table lists no path")
    return paths


def migration_marker(product_version: str) -> str:
    return f".hive/migrations/{product_version}.done"


def project_violations(project: Path, legacy: list[str] | None = None) -> list[str]:
    found = [f"old settings file remains: {p}" for p in (legacy or stored_paths()) if (project / p).exists()]
    found += [f"missing 0.17.0 file: {p}" for p in (SETTINGS, LOCK) if not (project / p).is_file()]
    return found


def release(version: str) -> tuple[int, ...]:
    """`MAJOR.MINOR.PATCH` of a version, without a package suffix such as `-test.19`."""
    return tuple(int(part) for part in version.split("-", 1)[0].split("+", 1)[0].split("."))


def user_violations(user_root: Path, product_version: str, from_version: str | None = None) -> list[str]:
    """A start from the same product (a numbered test build of it) has nothing to migrate, and
    Hive writes the first-run marker only after it migrated an older release (OV170-116)."""
    found = [f"old user file remains: {p}" for p in LEGACY_USER_PATHS if (user_root / p).exists()]
    migrates = from_version is None or release(from_version) < release(product_version)
    if migrates and not (user_root / migration_marker(product_version)).is_file():
        found.append(f"missing first-run migration marker: {migration_marker(product_version)}")
    return found + catalog_violations(user_root) + remember_scope_violations(user_root)


def unscoped_remember_commands(text: str) -> list[str]:
    """`hive knowledge remember` commands that name no scope; a `--batch` file carries its own."""
    return [command for command in REMEMBER.findall(text) if "--scope" not in command and "--batch" not in command]


GUIDANCE_HOST = {".claude/CLAUDE.md": "claude", ".codex/AGENTS.md": "codex",
                  ".codex/AGENTS.override.md": "codex", ".gemini/GEMINI.md": "antigravity"}
PENDING_HOST_REFRESH = ".hive/install/pending-host-refresh.json"


def pending_refresh_hosts(user_root: Path) -> set[str]:
    """Hosts whose refresh Hive put off because the host program was missing or locked.

    Their guidance and plugin copy stay at the earlier release until the next command refreshes
    them (upgrade-contract), so they are not yet expected to carry the new text (OV170-116)."""
    path = user_root / PENDING_HOST_REFRESH
    if not path.is_file():
        return set()
    hosts = json.loads(path.read_text(encoding="utf-8")).get("hosts")
    return set(hosts) if isinstance(hosts, dict) else set()


def remember_scope_violations(user_root: Path) -> list[str]:
    """Managed guidance blocks and installed knowledge Skills that still run remember unscoped."""
    found = []
    pending = pending_refresh_hosts(user_root)
    for relative in GUIDANCE:
        if GUIDANCE_HOST[relative] in pending:
            continue
        path = user_root / relative
        if not path.is_file():
            continue
        for block in BLOCK.findall(path.read_text(encoding="utf-8", errors="replace")):
            found += [f"{relative}: remember without --scope: {command}" for command in unscoped_remember_commands(block)]
    marketplaces = user_root / ".hive/marketplaces"
    for name in KNOWLEDGE_SKILLS:
        for skill in sorted(marketplaces.glob(f"*/plugins/aigent-hive/skills/{name}/SKILL.md")):
            if skill.relative_to(marketplaces).parts[0] in pending:
                continue
            relative = skill.relative_to(user_root).as_posix()
            text = skill.read_text(encoding="utf-8", errors="replace")
            found += [f"{relative}: remember without --scope: {command}" for command in unscoped_remember_commands(text)]
    return found


def _yaml(path: Path) -> dict:
    if not path.is_file():
        return {}
    document = yaml.safe_load(path.read_text(encoding="utf-8"))
    return document if isinstance(document, dict) else {}


def catalog_enabled(user_root: Path) -> bool:
    """The catalog lives in the Markdown global Wiki; without it there is nothing to check."""
    setup = _yaml(user_root / USER_SETUP)
    if not setup:
        return False
    wiki = setup.get("wiki") or {}
    return wiki.get("enabled", True) is not False and wiki.get("backend", "markdown") == "markdown"


def catalog_violations(user_root: Path) -> list[str]:
    """A live, enabled registered project without a catalog entry or a card."""
    if not catalog_enabled(user_root):
        return []
    records = [record for record in _yaml(user_root / COLLECTIONS).get("collections", []) if isinstance(record, dict)]
    linked = {record.get("source_project_id"): record for record in records}
    found = []
    for entry in _yaml(user_root / REGISTRY).get("projects", []):
        if not isinstance(entry, dict) or not entry.get("enabled") or not Path(str(entry.get("root"))).is_dir():
            continue
        record = linked.get(entry.get("id"))
        if record is None:
            found.append(f"registered project has no catalog entry: {entry.get('id')}")
        elif not (user_root / CARDS / f"{record.get('collection_id')}.json").is_file():
            found.append(f"catalog project has no card: {entry.get('id')}")
    return found


def registered_projects(user_root: Path) -> list[Path]:
    path = user_root / REGISTRY
    if not path.is_file():
        return []
    document = yaml.safe_load(path.read_text(encoding="utf-8")) or {}
    return [Path(entry["root"]) for entry in document.get("projects", []) if isinstance(entry, dict) and entry.get("root")]


def violations(user_root: Path, product_version: str, from_version: str | None = None) -> dict[str, list[str]]:
    """Every old-structure finding for the user root and each registered project."""
    result = {"user-root": user_violations(user_root, product_version, from_version)}
    legacy = stored_paths()
    for project in registered_projects(user_root):
        result[str(project)] = project_violations(project, legacy) if project.is_dir() else ["registered project folder is missing"]
    return {key: value for key, value in result.items() if value}


ENTRY = re.compile(r'name:\s*"([^"]+)",\s*path:\s*"([^"]+)",\s*home:\s*Home::(\w+),\s*protection:\s*"([^"]+)"')


def stored_entries(source: str | None = None) -> list[tuple[str, str, str, str]]:
    """(name, old path, home, protection) for each `STORED` entry."""
    text = PROJECT_STORE.read_text(encoding="utf-8") if source is None else source
    return ENTRY.findall(text.split("pub const STORED", 1)[-1].split("];", 1)[0])


def user_answer_paths(source: str | None = None) -> list[str]:
    """Moved settings that hold the user's own answers; their bytes must survive unchanged.
    Consent lists and Hive-generated records may be rewritten by a migration."""
    return [path for _, path, _, protection in stored_entries(source) if protection == "user-answer-protected"]


def stored_contents(project: Path) -> dict[str, str]:
    """Old path to stored text from project.toml sections and project.lock entries."""
    contents: dict[str, str] = {}
    settings = project / SETTINGS
    if settings.is_file():
        table = tomllib.loads(settings.read_text(encoding="utf-8"))
        names = {name: path for name, path, _, _ in stored_entries()}
        for name, section in (table.get("sections") or {}).items():
            if isinstance(section, dict) and isinstance(section.get("content"), str) and name in names:
                contents[names[name]] = section["content"]
    lock = project / LOCK
    if lock.is_file():
        for entry in tomllib.loads(lock.read_text(encoding="utf-8")).get("stored", []):
            contents[entry["path"]] = entry["content"]
    return contents


def moved_settings_differences(before: dict[str, bytes], project: Path, *, normalize_newlines: bool) -> list[str]:
    """Old settings bytes captured before the update that are not carried unchanged."""
    after = stored_contents(project)
    differences = []
    for path, data in before.items():
        expected = data.decode("utf-8")
        actual = after.get(path)
        if normalize_newlines and actual is not None:
            expected, actual = expected.replace("\r\n", "\n"), actual.replace("\r\n", "\n")
        if actual != expected:
            differences.append(path)
    return differences
