"""Shared black-box support for Phase 1 conformance tests."""

from __future__ import annotations

import json
import re
import hashlib
import time
import os
import subprocess
import tempfile
import site
import tomllib
import unittest
from pathlib import Path
from unittest import mock

import yaml
from jsonschema import Draft202012Validator, FormatChecker


REPOSITORY_ROOT = Path(__file__).resolve().parents[3]
FIXTURE_ROOT = REPOSITORY_ROOT / "tests/fixtures/setup"
PRODUCT_VERSION = tomllib.loads((REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8"))[
    "workspace"
]["package"]["version"]
EXPECTED_ROOT = FIXTURE_ROOT / "expected"
ACTION_RESULT_SCHEMA = json.loads(
    (REPOSITORY_ROOT / "schemas/action-result.schema.json").read_text(encoding="utf-8")
)
# Exact shipped companion inventory; never treat a whole references directory as owned.
BUILTIN_REFERENCE_PATHS = (
    "project-setup/references/advanced-setup.md",
    "project-setup/references/directive-recovery.md",
    "project-setup/references/structured-choices.md",
    "amend-directive/references/rule-writing.md",
    "amend-directive/references/transplant.md",
    "knowledge-capture/references/ingest.md",
    "knowledge-capture/references/scan.md",
    "knowledge-manage/references/cloud.md",
    "knowledge-manage/references/maintenance.md",
    "knowledge-manage/references/promote.md",
    "knowledge-manage/references/transfer.md",
    "knowledge-recall/references/confidential.md",
    "athena/references/checkpoint.md",
    "athena/references/handoff.md",
    "athena/references/resume.md",
    "athena/references/policy-review.md",
    "advisor/references/adversarial.md",
    "advisor/references/evidence.md",
    "usage-monitor/references/control.md",
    "usage-monitor/references/sensors.md",
    "orchestrator/references/worker-sessions.md",
    "poseidon/references/mediation.md",
    "ai-slop-cleaner/references/code.md",
    "ai-slop-cleaner/references/design.md",
    "ai-slop-cleaner/references/hive-overrides.md",
    "ai-slop-cleaner/references/writing.md",
    "design-curate/references/conflicts.md",
) + tuple(
    # Vendored upstream files carried by Skills, from the generated projection table.
    f"{skill}/{relative}"
    for skill, relative in re.findall(
        r'\("([a-z0-9-]+)", "(references/upstream/[^"]+)", include_bytes!',
        (Path(__file__).resolve().parents[3] / "crates/hive-projection/src/upstream_resources.rs").read_text(encoding="utf-8"),
    )
)
FRESH_HOOK_CAPABILITIES_PATH = Path(
    ".hive/runtime/current-capability-resolution.json"
)


def read_yaml(path: Path) -> dict[str, object]:
    value = yaml.safe_load(path.read_text(encoding="utf-8"))
    if not isinstance(value, dict):
        raise AssertionError(f"expected YAML object: {path}")
    return value


# Stored settings that 0.17.0 keeps in .hive/project.toml (settings home) or .hive/project.lock
# (lock home) instead of their old .hive/config/* files. Mirrors hive_core::project_store::STORED.
PROJECT_SETTINGS_SECTIONS = {
    "roles": ".hive/config/role-seeds.yml",
    "knowledge": ".hive/config/knowledge-scope.yml",
    "skills": ".hive/config/approved-skills.yml",
    "hooks": ".hive/config/approved-hooks.yml",
}
PROJECT_LOCK_STORED = (
    ".hive/config/project-base.json",
    ".hive/config/update-state.json",
    ".hive/config/active-skills.yml",
    ".hive/config/skill-providers.json",
    ".hive/config/project-overrides.json",
)
OLD_PROJECT_SETTINGS = (*PROJECT_SETTINGS_SECTIONS.values(), *PROJECT_LOCK_STORED)


def read_project_settings(root: Path) -> dict[str, str]:
    """Every stored project settings file as ``old path -> exact text``.

    Reads project.toml/project.lock sections, and an old file a pre-0.17.0 layout still has
    (an old file wins, as in Hive's move). Mirrors ``hive_core::project_store::read_project_settings``.
    """
    root = Path(root)
    settings: dict[str, str] = {}
    toml_path = root / ".hive/project.toml"
    if toml_path.is_file():
        sections = tomllib.loads(toml_path.read_text(encoding="utf-8")).get("sections", {})
        for name, path in PROJECT_SETTINGS_SECTIONS.items():
            content = sections.get(name, {}).get("content")
            if isinstance(content, str):
                settings[path] = content
    lock_path = root / ".hive/project.lock"
    if lock_path.is_file():
        for entry in tomllib.loads(lock_path.read_text(encoding="utf-8")).get("stored", []):
            if entry.get("path") in PROJECT_LOCK_STORED and isinstance(entry.get("content"), str):
                settings[entry["path"]] = entry["content"]
    for path in OLD_PROJECT_SETTINGS:
        old = root / path
        if old.is_file():
            settings[path] = old.read_text(encoding="utf-8")
    return settings


def read_project_setting(root: Path, path: str) -> str:
    """One stored project settings file's text; KeyError when the project has none."""
    return read_project_settings(root)[path]


def read_project_yaml(root: Path, path: str) -> dict[str, object]:
    value = yaml.safe_load(read_project_setting(root, path))
    if not isinstance(value, dict):
        raise AssertionError(f"{path} must be a YAML mapping")
    return value


def read_project_json(root: Path, path: str) -> dict[str, object]:
    return json.loads(read_project_setting(root, path))


def project_toml_string(content: str) -> str:
    """Mirror of ``hive_core::project_store::toml_string``: how Hive writes stored text."""
    literal_safe = (
        "'''" not in content
        and not content.endswith("'")
        and all(c in "\n\t" or not (ord(c) < 0x20 or 0x7F <= ord(c) <= 0x9F) for c in content)
    )
    if literal_safe:
        return f"'''\n{content}'''"
    escapes = {'"': '\\"', "\\": "\\\\", "\n": "\\n", "\r": "\\r", "\t": "\\t"}
    text = '"'
    for c in content:
        if c in escapes:
            text += escapes[c]
        elif ord(c) < 0x20 or 0x7F <= ord(c) <= 0x9F:
            text += f"\\u{ord(c):04X}"
        else:
            text += c
    return text + '"'


def _project_setting_home(root: Path, path: str) -> tuple[Path, str, str]:
    home = Path(root) / (
        ".hive/project.toml" if path in PROJECT_SETTINGS_SECTIONS.values() else ".hive/project.lock"
    )
    text = home.read_text(encoding="utf-8")
    entry = "content = " + project_toml_string(read_project_setting(root, path)) + "\n"
    if path in PROJECT_LOCK_STORED:
        entry = f'[[stored]]\npath = "{path}"\n' + entry
    if text.count(entry) != 1:
        raise AssertionError(f"{path} is not stored exactly once in {home}")
    return home, text, entry


def write_project_setting(root: Path, path: str, content: str) -> None:
    """Replace one stored setting's text inside project.toml/project.lock (e.g. to tamper)."""
    home, text, entry = _project_setting_home(root, path)
    old = "content = " + project_toml_string(read_project_setting(root, path)) + "\n"
    new = entry.replace(old, "content = " + project_toml_string(content) + "\n")
    home.write_bytes(text.replace(entry, new).encode("utf-8"))


def delete_project_setting(root: Path, path: str) -> None:
    """Remove one stored setting from project.toml/project.lock, as deleting its old file did."""
    home, text, entry = _project_setting_home(root, path)
    home.write_bytes(text.replace(entry, "").encode("utf-8"))


def write_project_yaml(root: Path, path: str, value: object) -> None:
    write_project_setting(root, path, yaml.safe_dump(value, allow_unicode=True, sort_keys=False))


def old_project_layout(root: Path) -> list[str]:
    """Old .hive/config/* settings files a project still has; empty in the 0.17.0 layout."""
    return [path for path in OLD_PROJECT_SETTINGS if (Path(root) / path).exists()]


def write_yaml(path: Path, value: object) -> None:
    path.write_text(
        yaml.safe_dump(value, allow_unicode=True, sort_keys=False),
        encoding="utf-8",
    )


def write_operational_user_setup(root: Path) -> None:
    config = root / ".hive/config"
    config.mkdir(parents=True, exist_ok=True)
    write_yaml(
        config / "user-setup.yml",
        {
            "schema_version": 1,
            "interface_language": "en",
            "wiki": {"enabled": True, "language": "both"},
            "profile": {"contexts": ["web-developer"]},
            "persona": {"id": "balanced"},
            "selected_hosts": ["codex", "claude", "antigravity"],
            "skills": {"mode": "all"},
            "usage_monitor": {
                "enabled": True,
                "threshold_remaining_percent": 20,
                "codexbar_fallback_enabled": True,
                "discord": {"enabled": False},
            },
        },
    )


def isolated_home_environment(home: Path) -> dict[str, str]:
    """Environment that points every user-folder lookup at the disposable `home` (OV170-091).

    Hive finds the user root through `USERPROFILE` on Windows and `HOME` elsewhere, so a test
    that leaves either one pointing at the real user folder reads the real `~/.hive` (its
    interface language and folder answers). Toolchain folders that default to the user folder
    keep their real location so `cargo`, `rustup` and user-site Python packages still work.
    """
    real_home = Path(os.environ.get("USERPROFILE") or os.environ.get("HOME") or Path.home())
    environment = {
        "HOME": str(home),
        "USERPROFILE": str(home),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_DATA_HOME": str(home / ".local/share"),
        "XDG_STATE_HOME": str(home / ".local/state"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "CARGO_HOME": os.environ.get("CARGO_HOME") or str(real_home / ".cargo"),
        "RUSTUP_HOME": os.environ.get("RUSTUP_HOME") or str(real_home / ".rustup"),
        "PYTHONUSERBASE": os.environ.get("PYTHONUSERBASE") or site.getuserbase(),
        # Git reads its global settings from the home folder; the disposable home has none,
        # so commits made by tests use a fixed fixture identity instead of the real one.
        "GIT_CONFIG_GLOBAL": str(home / ".gitconfig"),
        # The machine-wide Git settings (Git for Windows sets `core.autocrlf`) also stay out,
        # so line ends match the Linux CI runners.
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_AUTHOR_NAME": os.environ.get("GIT_AUTHOR_NAME", "Hive Fixture"),
        "GIT_AUTHOR_EMAIL": os.environ.get("GIT_AUTHOR_EMAIL", "fixture@example.invalid"),
        "GIT_COMMITTER_NAME": os.environ.get("GIT_COMMITTER_NAME", "Hive Fixture"),
        "GIT_COMMITTER_EMAIL": os.environ.get("GIT_COMMITTER_EMAIL", "fixture@example.invalid"),
    }
    if os.name == "nt":
        drive, rest = os.path.splitdrive(str(home))
        environment.update({"HOMEDRIVE": drive, "HOMEPATH": rest or "\\"})
    return environment


def assert_home_is_isolated(test: unittest.TestCase, work_root: Path) -> None:
    """Fail fast when the user folder Hive would resolve is outside the test's temporary root."""
    for name in ("USERPROFILE", "HOME"):
        value = os.environ.get(name)
        test.assertIsNotNone(value, f"{name} must name the disposable home")
        resolved = Path(value).resolve()
        test.assertTrue(
            resolved.is_relative_to(work_root),
            f"{name}={resolved} lies outside the temporary root {work_root}",
        )


def isolate_user_folder(test: unittest.TestCase, work_root: Path) -> Path:
    """Point the user folder at `work_root/home` for the rest of `test` and return it.

    Every Hive child process inherits this environment, so a command run without
    `--user-root` reads an empty disposable home instead of the real user folder.
    """
    home = work_root / "home"
    home.mkdir()
    home.joinpath(".gitconfig").write_text("", encoding="utf-8")
    test.enterContext(mock.patch.dict(os.environ, isolated_home_environment(home)))
    assert_home_is_isolated(test, work_root)
    return home


def snapshot_tree(root: Path) -> dict[str, tuple[str, bytes | str]]:
    snapshot: dict[str, tuple[str, bytes | str]] = {}
    if not root.exists():
        return snapshot
    for path in sorted(root.rglob("*")):
        relative = path.relative_to(root).as_posix()
        if path.is_symlink():
            snapshot[relative] = ("symlink", os.readlink(path))
        elif path.is_file():
            snapshot[relative] = ("file", path.read_bytes())
        elif path.is_dir():
            snapshot[relative] = ("directory", "")
    return snapshot


def assert_initial_file_provenance(test, answers: dict, supplied: dict, started_at: int) -> None:
    """Check the new envelope independently before comparing legacy rendering bytes."""
    test.assertEqual(answers["schema_version"], 2)
    Draft202012Validator(json.loads((REPOSITORY_ROOT / "schemas/setup-answers.schema.json").read_text())).validate(answers)
    inherited = {
        "/interface_language": "/interface_language", "/wiki": "/wiki", "/persona": "/persona",
        "/skills": "/project_defaults/skills", "/usage_stop_remaining_percent": "/usage_monitor/threshold_remaining_percent",
    } if answers["setup_mode"] == "expedited" else {}
    records = answers["preference_decisions"]
    expected_paths = {"/" + key for key in answers if key not in {"schema_version", "preference_decisions", "user_store_binding"}} | inherited.keys()
    test.assertEqual(set(records), expected_paths)
    for pointer, record in records.items():
        key = pointer[1:]
        explicit = key in supplied and (key != "project_identity" or supplied[key] != "")
        origin = "inherited" if pointer in inherited else "explicit" if explicit else "default"
        declaration = {"inherit": {"scope": "user", "key": inherited[pointer]}} if pointer in inherited else answers[key]
        # These fixtures contain no floats or non-ASCII object keys; sorted JSON is their JCS form.
        digest = "sha256:" + hashlib.sha256(json.dumps(declaration, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        dated = origin == "explicit" or (origin == "inherited" and "setup_mode" in supplied)
        if dated:
            test.assertIs(type(record["decided_at"]), int)
            test.assertGreaterEqual(record["decided_at"], started_at)
            test.assertLessEqual(record["decided_at"], int(time.time()))
        expected = {"origin": origin, "input_channel": "answers-file", "scope": "project",
                    "question_id": None, "question_revision": None, "policy_version": PRODUCT_VERSION,
                    "changed_in_version": PRODUCT_VERSION, "decided_at": record["decided_at"] if dated else None,
                    "value_digest": digest}
        if pointer in inherited:
            expected["inherited_from"] = declaration["inherit"]
        test.assertEqual(record, expected, pointer)


def recursive_strings(value: object) -> list[str]:
    strings: list[str] = []
    if isinstance(value, dict):
        for key, child in value.items():
            strings.append(str(key))
            strings.extend(recursive_strings(child))
    elif isinstance(value, list):
        for child in value:
            strings.extend(recursive_strings(child))
    elif isinstance(value, str):
        strings.append(value)
    return strings


def _state_registry_entries() -> list[tuple[str, str]]:
    import importlib.util

    script = REPOSITORY_ROOT / "scripts/check-state-registry.py"
    spec = importlib.util.spec_from_file_location("check_state_registry", script)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module.registry_entries(REPOSITORY_ROOT)


STATE_REGISTRY_ENTRIES = _state_registry_entries()


def unregistered_state(user_root: Path) -> list[str]:
    """Files under `<user_root>/.hive/` that no state registry entry covers (OV170-088).

    The longest entry decides in Rust; any covering entry is enough to be classified here.
    Claim folders that an interrupted write leaves beside a file belong to that file.
    """
    hive = user_root / ".hive"
    if not hive.is_dir():
        return []
    found = []
    for path in sorted(hive.rglob("*")):
        if not path.is_file():
            continue
        relative = path.relative_to(user_root).as_posix()
        candidate = re.sub(r"/\.hive-user-claim-[0-9a-f]{64}/[^/]+$", "/", relative)
        if not any(
            candidate == entry
            or candidate == entry.rstrip("/")
            or (entry.endswith("/") and candidate.startswith(entry))
            for entry, _ in STATE_REGISTRY_ENTRIES
        ):
            found.append(relative)
    return found


# Limit for a command that must not block, such as one that must refuse to read a FIFO. A blocked
# read never ends, so a long limit gives the same verdict and stays safe on a busy machine.
BLOCKED_SECONDS = 30.0


class Phase1CliTestCase(unittest.TestCase):
    """Build once and execute Hive only inside disposable consumer projects."""

    @classmethod
    def setUpClass(cls) -> None:
        configured_binary = os.environ.get("HIVE_BIN")
        if configured_binary:
            cls.hive_binary = Path(configured_binary).resolve()
            return
        subprocess.run(
            ["cargo", "build", "--quiet", "--bin", "hive"],
            cwd=REPOSITORY_ROOT,
            check=True,
        )
        executable = "hive.exe" if os.name == "nt" else "hive"
        cls.hive_binary = REPOSITORY_ROOT / "target/debug" / executable

    def setUp(self) -> None:
        self.temporary_directory = tempfile.TemporaryDirectory(
            prefix="aigent-hive-phase1-expanded-"
        )
        self.work_root = Path(self.temporary_directory.name).resolve()
        self.setup_user_root = self.work_root / "user-root"
        write_operational_user_setup(self.setup_user_root)
        self.isolated_home = isolate_user_folder(self, self.work_root)

    def tearDown(self) -> None:
        # Every state file a test leaves in the disposable user root must be classified in
        # crates/hive-core/src/state_registry.rs (upgrade contract U4).
        unregistered = unregistered_state(self.setup_user_root)
        report = os.environ.get("HIVE_STATE_REGISTRY_REPORT")
        if report and unregistered:
            with open(report, "a", encoding="utf-8") as stream:
                for relative in unregistered:
                    stream.write(f"{self.id()}\t{relative}\n")
        self.temporary_directory.cleanup()
        if not report:
            self.assertEqual(unregistered, [], "unregistered ~/.hive state")

    def invoke_setup(
        self,
        target: Path,
        *,
        answers: Path | None = None,
        capabilities: Path | str = "capabilities-codex-host-native.json",
        mode: str = "--apply",
        reconfigure_roles: tuple[str, ...] = (),
        extra_arguments: tuple[str, ...] = (),
        timeout: float | None = None,
        environment: dict[str, str] | None = None,
    ) -> tuple[subprocess.CompletedProcess[str], dict[str, object]]:
        capability_path = (
            capabilities
            if isinstance(capabilities, Path)
            else FIXTURE_ROOT / capabilities
        )
        command = [
            str(self.hive_binary),
            "setup",
            "--target",
            str(target),
            "--answers",
            str(answers or FIXTURE_ROOT / "answers-base.yml"),
            "--capabilities",
            str(capability_path),
            "--user-root",
            str(self.setup_user_root),
            mode,
        ]
        for role_id in reconfigure_roles:
            command.extend(["--reconfigure-role", role_id])
        command.extend(extra_arguments)
        command.extend(["--output", "json"])
        process = subprocess.run(
            command,
            cwd=REPOSITORY_ROOT,
            check=False,
            text=True,
            capture_output=True,
            timeout=timeout,
            env=(
                {**os.environ, **environment}
                if environment is not None
                else None
            ),
        )
        try:
            result = json.loads(process.stdout)
        except json.JSONDecodeError as error:
            self.fail(
                f"stdout must be exactly one JSON object: {error}\n"
                f"stdout={process.stdout!r}\nstderr={process.stderr!r}"
            )
        self.assertIsInstance(result, dict)
        Draft202012Validator(
            ACTION_RESULT_SCHEMA,
            format_checker=FormatChecker(),
        ).validate(result)
        self.assertEqual(process.returncode, result["exit_code"])
        return process, result

    def invoke_hook(
        self,
        consumer: Path,
        *,
        capability: str,
        event: str,
        capabilities: Path | str | None = "capabilities-codex-host-native-hooks.json",
        input_path: Path | None = None,
    ) -> tuple[subprocess.CompletedProcess[str], dict[str, object]]:
        command = [
            str(self.hive_binary),
            "hook",
            "--capability",
            capability,
            "--event",
            event,
        ]
        if capabilities is not None:
            capability_source = (
                capabilities
                if isinstance(capabilities, Path)
                else FIXTURE_ROOT / capabilities
            )
            capability_path = consumer / FRESH_HOOK_CAPABILITIES_PATH
            runtime_directory = capability_path.parent
            runtime_directory_preexisted = runtime_directory.exists()
            prior_capabilities = (
                capability_path.read_bytes()
                if capability_path.is_file()
                else None
            )
            runtime_directory.mkdir(parents=True, exist_ok=True)
            capability_path.write_bytes(capability_source.read_bytes())
            command.extend(
                ["--capabilities", FRESH_HOOK_CAPABILITIES_PATH.as_posix()]
            )
        else:
            capability_path = None
            runtime_directory = None
            runtime_directory_preexisted = False
            prior_capabilities = None
        command.extend(
            [
                "--input",
                str(input_path or FIXTURE_ROOT / "stop-input.json"),
                "--output",
                "json",
            ]
        )
        try:
            process = subprocess.run(
                command,
                cwd=consumer,
                check=False,
                text=True,
                capture_output=True,
                env={**os.environ, "PATH": ""},
            )
        finally:
            if capability_path is not None:
                if prior_capabilities is None:
                    capability_path.unlink(missing_ok=True)
                else:
                    capability_path.write_bytes(prior_capabilities)
                if (
                    runtime_directory is not None
                    and not runtime_directory_preexisted
                ):
                    runtime_directory.rmdir()
        try:
            result = json.loads(process.stdout)
        except json.JSONDecodeError as error:
            self.fail(
                f"hook stdout must be exactly one JSON object: {error}\n"
                f"stdout={process.stdout!r}\nstderr={process.stderr!r}"
            )
        self.assertIsInstance(result, dict)
        return process, result

    def assert_neutral_stop(
        self,
        process: subprocess.CompletedProcess[str],
        result: dict[str, object],
    ) -> None:
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result.get("decision"), "allow")
        for value in recursive_strings(result):
            lowered = value.lower()
            self.assertNotIn("block", lowered)
            self.assertNotIn("continue", lowered)
            self.assertNotIn("prompt", lowered)

    def copied_answers(
        self,
        fixture_name: str,
    ) -> tuple[Path, dict[str, object]]:
        value = read_yaml(FIXTURE_ROOT / fixture_name)
        destination = self.work_root / fixture_name
        write_yaml(destination, value)
        return destination, value

    def write_capability_case(self, name: str, value: object) -> Path:
        path = self.work_root / f"{name}.json"
        path.write_text(
            json.dumps(value, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        return path
