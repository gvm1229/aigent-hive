"""Connected global-user to project setup lifecycle conformance."""

from __future__ import annotations

import json
import os
import sqlite3
import stat
import subprocess
import tomllib
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker

from tests.conformance.support.harness import (
    ACTION_RESULT_SCHEMA,
    FIXTURE_ROOT,
    Phase1CliTestCase,
    REPOSITORY_ROOT,
    read_yaml,
    write_yaml,
)


PROJECT_REGISTRY_SCHEMA = json.loads(
    (REPOSITORY_ROOT / "schemas/project-registry.schema.json").read_text(
        encoding="utf-8"
    )
)
PRODUCT_VERSION = tomllib.loads(
    (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8")
)["workspace"]["package"]["version"]


class ConnectedSetupLifecycleConformance(Phase1CliTestCase):
    host = "codex"

    def setUp(self) -> None:
        super().setUp()
        self.user_root = self.work_root / "connected-user-root"
        self.user_root.mkdir()
        self.fake_bin = self.work_root / "fake-bin"
        self.fake_bin.mkdir()
        self.host_state = self.work_root / f"{self.host}-host-state.json"
        self._write_fake_host()
        self.environment = {
            "PATH": str(self.fake_bin)
            + os.pathsep
            + os.environ.get("PATH", ""),
            "HIVE_TEST_USER_ROOT": str(self.user_root),
            "HIVE_TEST_HOST_STATE": str(self.host_state),
        }

        _, install = self.invoke(
            "install",
            "--scope",
            "user",
            "--host",
            self.host,
            "--user-root",
            str(self.user_root),
            "--apply",
        )
        self.assertEqual(install["code"], "hive.user-install-complete")
        if self.host == "antigravity":
            self.assertEqual(install["data"]["qualified_host_version"], "1.1.7")
            self.assertEqual(
                install["data"]["host_version_range"],
                ">=1.1.7 <3.0.0",
            )

        global_answers = self.work_root / "global-answers.yml"
        write_yaml(
            global_answers,
            {
                "schema_version": 1,
                "interface_language": "ko",
                "wiki": {"enabled": True, "language": "both"},
                "profile": {"id": "web-developer"},
                "persona": {"id": "friendly"},
                "selected_hosts": [self.host],
                "skills": {
                    "mode": "individual",
                    "selected": [
                        "setup-hive",
                        "setup-harness",
                        "hive-prompt-refine",
                        "hive-knowledge-query",
                    ],
                },
                "usage_monitor": {
                    "enabled": True,
                    "threshold_remaining_percent": 17,
                    "codexbar_fallback_enabled": False,
                },
            },
        )
        _, setup = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(global_answers),
            "--user-root",
            str(self.user_root),
            "--apply",
        )
        self.assertEqual(setup["code"], "hive.user-setup-complete")
        self.assertEqual(setup["data"]["setup_state"], "operational")
        installed_config = read_yaml(
            self.user_root / ".hive/config/user-setup.yml"
        )
        self.assertEqual(installed_config["selected_hosts"], [self.host])
        guidance_path = {
            "codex": ".codex/AGENTS.md",
            "antigravity": ".gemini/GEMINI.md",
        }[self.host]
        guidance = (self.user_root / guidance_path).read_text(encoding="utf-8")
        self.assertIn("상태: `operational`", guidance)

    def _write_fake_host(self) -> None:
        program = """\
import json
import os
import shutil
import sys
from pathlib import Path

host = __HIVE_TEST_HOST__
arguments = sys.argv[1:]
if arguments == ["--version"]:
    print("codex-cli 0.145.0" if host == "codex" else "1.1.7")
    raise SystemExit(0)

state_path = Path(os.environ["HIVE_TEST_HOST_STATE"])
try:
    state = json.loads(state_path.read_text(encoding="utf-8"))
except FileNotFoundError:
    state = {"marketplace": False, "plugin": False}

user_root = Path(os.environ["HIVE_TEST_USER_ROOT"])
command = " ".join(arguments)
if host == "antigravity" and command.startswith("plugin install "):
    source = Path(arguments[2])
    stage = user_root / ".gemini/config/plugins/aigent-hive"
    if stage.exists():
        shutil.rmtree(stage)
    shutil.copytree(source, stage)
    state["plugin"] = True
elif host == "antigravity" and command == "plugin uninstall aigent-hive":
    stage = user_root / ".gemini/config/plugins/aigent-hive"
    if stage.exists():
        shutil.rmtree(stage)
    state["plugin"] = False
elif command.startswith("plugin marketplace add "):
    state["marketplace"] = True
elif command == "plugin add aigent-hive@aigent-hive --json":
    state["plugin"] = True
elif command == "plugin remove aigent-hive@aigent-hive --json":
    state["plugin"] = False
elif command == "plugin marketplace remove aigent-hive --json":
    state["marketplace"] = False
state_path.write_text(json.dumps(state), encoding="utf-8")

marketplace = user_root / ".hive/marketplaces/codex"
if host == "antigravity" and command == "plugin list":
    if state["plugin"]:
        print(json.dumps({"imports": [{
            "name": "aigent-hive",
            "source": "antigravity",
            "importedAt": "2026-07-27T00:00:00Z",
            "components": ["skills", "hooks"],
        }]}))
    else:
        print("No imported plugins.")
elif command == "plugin marketplace list --json":
    entries = [{"name": "aigent-hive", "root": str(marketplace)}] if state["marketplace"] else []
    print(json.dumps({"marketplaces": entries}))
elif command in {"plugin list --json", "plugin list --json --marketplace aigent-hive"}:
    installed = []
    if state["plugin"]:
        installed.append({
            "pluginId": "aigent-hive@aigent-hive",
            "version": __HIVE_TEST_PRODUCT_VERSION__,
            "enabled": True,
            "source": {"path": str(marketplace / "plugins/aigent-hive")},
            "marketplaceSource": {"source": str(marketplace)},
        })
    print(json.dumps({"installed": installed, "available": []}))
else:
    print("{}")
""".replace("__HIVE_TEST_HOST__", repr(self.host)).replace(
            "__HIVE_TEST_PRODUCT_VERSION__", repr(PRODUCT_VERSION)
        )
        if os.name == "nt":
            executable_name = "agy" if self.host == "antigravity" else "codex"
            python_path = self.fake_bin / f"{executable_name}.py"
            python_path.write_text(program, encoding="utf-8")
            (self.fake_bin / f"{executable_name}.cmd").write_text(
                f'@"{os.sys.executable}" "%~dp0\\{executable_name}.py" %*\r\n',
                encoding="utf-8",
            )
            return
        executable = self.fake_bin / (
            "agy" if self.host == "antigravity" else "codex"
        )
        executable.write_text(
            f"#!{os.sys.executable}\n{program}",
            encoding="utf-8",
        )
        executable.chmod(executable.stat().st_mode | stat.S_IXUSR)

    def invoke(
        self,
        *arguments: str,
        environment: dict[str, str] | None = None,
        expected_exit: int = 0,
    ) -> tuple[subprocess.CompletedProcess[str], dict]:
        process = subprocess.run(
            [str(self.hive_binary), *arguments, "--output", "json"],
            cwd=REPOSITORY_ROOT,
            check=False,
            text=True,
            encoding="utf-8",
            capture_output=True,
            env={**os.environ, **self.environment, **(environment or {})},
        )
        try:
            result = json.loads(process.stdout)
        except json.JSONDecodeError as error:
            self.fail(
                f"stdout must be one JSON object: {error}\n"
                f"stdout={process.stdout!r}\nstderr={process.stderr!r}"
            )
        Draft202012Validator(
            ACTION_RESULT_SCHEMA,
            format_checker=FormatChecker(),
        ).validate(result)
        self.assertEqual(process.returncode, result["exit_code"], process.stderr)
        self.assertEqual(process.returncode, expected_exit, (process.stdout, process.stderr))
        return process, result

    def test_settings_of_another_computer_reach_the_app_and_can_be_taken_back(self) -> None:
        """OV170-283, SB-37 and SB-38 with the real program. The connection is made up, and the
        `settings` command only reads what the last sync stored, so nothing goes online."""
        target = "abcdefghijklmnopqrst"
        setup_path = self.user_root / ".hive/config/user-setup.yml"
        setup = read_yaml(setup_path)
        setup["wiki"]["cloud"] = {"provider": "supabase", "target": target}
        write_yaml(setup_path, setup)
        cloud = self.user_root / ".hive/runtime/cloud"
        cloud.mkdir(parents=True)
        (cloud / "auto-off").touch()
        connection = {
            "schema_version": 1,
            "provider": "supabase",
            "computer_id": "0123456789abcdef",
            "project": target,
            "confirmed": True,
        }
        (cloud / "connection.json").write_text(json.dumps(connection), encoding="utf-8")
        content = {
            "schema_version": 1,
            "settings": {
                "interface_language": {"values": {"/interface_language": "en"}},
                "persona": {"values": {"/persona/id": "strict"}},
                "skills": {"values": {"/skills/mode": "all"}},
            },
        }
        state = {"version": 1, "content": json.dumps(content)}
        record = {"provider": "supabase", "target": target, "state": state}
        (cloud / "settings.json").write_text(json.dumps(record), encoding="utf-8")
        original = setup_path.read_bytes()
        guidance = self.user_root / {
            "codex": ".codex/AGENTS.md",
            "antigravity": ".gemini/GEMINI.md",
        }[self.host]

        def settings(*arguments: str, expected_exit: int = 0) -> dict:
            _, result = self.invoke(
                "knowledge",
                "cloud",
                "settings",
                *arguments,
                "--user-root",
                str(self.user_root),
                expected_exit=expected_exit,
            )
            return result

        question = settings(expected_exit=2)
        self.assertEqual(question["code"], "hive.cloud-settings-question")
        self.assertEqual(setup_path.read_bytes(), original)
        command = question["data"]["choices"][0]["command"]
        approval = command.split("--apply ")[1].split(" ")[0]

        applied = settings("--apply", approval)
        self.assertEqual(applied["code"], "hive.cloud-settings-applied")
        self.assertEqual(applied["data"]["notices"], [])
        saved = read_yaml(setup_path)
        self.assertEqual(saved["interface_language"], "en")
        self.assertEqual(saved["skills"], {"mode": "all"})
        self.assertEqual(saved["selected_hosts"], [self.host])
        self.assertEqual(saved["wiki"]["cloud"]["target"], target)
        self.assertIn("operational", guidance.read_text(encoding="utf-8"))
        self.assertNotIn("상태: `operational`", guidance.read_text(encoding="utf-8"))
        backup = self.user_root / applied["data"]["backup"]
        copy = backup / "files/.hive/config/user-setup.yml"
        self.assertEqual(copy.read_bytes(), original)

        undone = settings("--undo", "yes")
        self.assertEqual(undone["code"], "hive.cloud-settings-undone")
        saved = read_yaml(setup_path)
        self.assertEqual(saved["interface_language"], "ko")
        self.assertEqual(saved["persona"], {"id": "friendly"})
        self.assertEqual(saved["skills"]["mode"], "individual")
        self.assertIn("상태: `operational`", guidance.read_text(encoding="utf-8"))
        self.assertEqual(settings()["code"], "hive.cloud-settings-same")

    def test_product_owned_expedited_defaults_cover_clean_and_preserving_reinstall(self) -> None:
        if self.host != "codex":
            self.skipTest(
                "the v0.9 release default profile is the authenticated Codex acceptance path"
            )
        user_root = self.work_root / "default-profile-user-root"
        user_root.mkdir()
        host_state = self.work_root / "default-profile-host-state.json"
        environment = {
            "HIVE_TEST_USER_ROOT": str(user_root),
            "HIVE_TEST_HOST_STATE": str(host_state),
        }

        _, description = self.invoke(
            "setup",
            "--scope",
            "user",
            "--describe",
            environment=environment,
        )
        defaults = description["data"]["expedited_defaults"]
        self.assertIsInstance(defaults, dict)
        self.assertEqual(defaults["interface_language"], "en")
        self.assertEqual(defaults["schema_version"], 3)
        self.assertEqual(defaults["persona"], {"id": "balanced"})
        self.assertEqual(defaults["skills"], {"mode": "all"})
        self.assertFalse(defaults["usage_monitor"]["monitor_enabled"])
        self.assertTrue(defaults["usage_monitor"]["warnings_enabled"])
        self.assertFalse(defaults["usage_monitor"]["midway"]["enabled"])
        self.assertEqual(defaults["usage_monitor"]["threshold_remaining_percent"], 20)
        answers = self.work_root / "product-owned-expedited-defaults.yml"
        write_yaml(answers, defaults)

        _, installed = self.invoke(
            "install",
            "--scope",
            "user",
            "--host",
            self.host,
            "--user-root",
            str(user_root),
            "--apply",
            environment=environment,
        )
        self.assertEqual(installed["code"], "hive.user-install-complete")
        for mode, expected_code in (
            ("--dry-run", "hive.user-setup-dry-run-complete"),
            ("--apply", "hive.user-setup-complete"),
            ("--validate", "hive.user-setup-valid"),
        ):
            _, setup = self.invoke(
                "setup",
                "--scope",
                "user",
                "--quick-answers",
                str(answers),
                "--user-root",
                str(user_root),
                mode,
                environment=environment,
            )
            self.assertEqual(setup["code"], expected_code)

        _, validation = self.invoke(
            "install",
            "--scope",
            "user",
            "--host",
            self.host,
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertEqual(validation["code"], "hive.user-install-valid")

        knowledge = user_root / ".hive/knowledge/Wiki/alpha.md"
        knowledge.parent.mkdir(parents=True, exist_ok=True)
        knowledge.write_bytes(
            (REPOSITORY_ROOT / "tests/fixtures/knowledge/wiki/alpha.md").read_bytes()
        )
        saved_answers = user_root / ".hive/config/user-setup.yml"
        before = saved_answers.read_bytes()
        _, removed = self.invoke("uninstall", "--confirm", "--user-root", str(user_root), environment=environment, expected_exit=2)
        self.assertEqual(removed["code"], "hive.user-uninstall-pending")
        self.assertEqual(removed["data"]["core"]["owner"], "unverified")
        self.assertFalse(removed["data"]["completion_verified"])
        self.assertEqual(removed["data"]["steps"]["host_activation"], "removed")
        self.assertFalse((user_root / ".hive/install/codex.json").exists())
        removed_host = json.loads(host_state.read_text(encoding="utf-8"))
        self.assertFalse(removed_host["plugin"])
        self.assertFalse(removed_host["marketplace"])
        self.assertEqual(saved_answers.read_bytes(), before)
        self.assertEqual(
            knowledge.read_bytes(),
            (REPOSITORY_ROOT / "tests/fixtures/knowledge/wiki/alpha.md").read_bytes(),
        )

        _, reinstalled = self.invoke(
            "install",
            "--scope",
            "user",
            "--host",
            self.host,
            "--user-root",
            str(user_root),
            "--apply",
            environment=environment,
        )
        self.assertEqual(reinstalled["code"], "hive.user-install-complete")
        _, revalidated = self.invoke(
            "setup",
            "--scope",
            "user",
            "--quick-answers",
            str(saved_answers),
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertEqual(revalidated["code"], "hive.user-setup-valid")

    def setup_project(self, name: str, answers: dict) -> Path:
        target = self.work_root / name
        target.mkdir()
        answer_path = self.work_root / f"{name}-answers.yml"
        write_yaml(answer_path, answers)
        process, result = self.invoke_setup(
            target,
            answers=answer_path,
            capabilities={
                "codex": "capabilities-codex-omx.json",
                "antigravity": "capabilities-antigravity-absent.json",
            }[self.host],
            extra_arguments=("--user-root", str(self.user_root)),
            environment=self.environment,
        )
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result["code"], "hive.setup-complete")
        return target

    def project_answers(self, name: str) -> dict:
        answers = read_yaml(FIXTURE_ROOT / "answers-base.yml")
        answers["project_name"] = name
        answers["project_identity"] = name
        answers["primary_host"] = self.host
        return answers

    def assert_shared_user_store(self, target: Path) -> None:
        registry_path = self.user_root / ".hive/config/projects.yml"
        registry = read_yaml(registry_path)
        Draft202012Validator(PROJECT_REGISTRY_SCHEMA).validate(registry)
        self.assertEqual(registry["schema_version"], 1)
        self.assertEqual(len(registry["projects"]), 1)
        project = registry["projects"][0]
        self.assertEqual(
            set(project),
            {"id", "root", "enabled", "language", "visibility"},
        )
        self.assertEqual(Path(project["root"]), target.resolve())
        self.assertTrue(project["enabled"])
        self.assertEqual(project["visibility"], "project-private")

        index_path = self.user_root / ".hive/index/hive.sqlite3"
        self.assertEqual(
            sorted(self.user_root.rglob("*.sqlite*")),
            [index_path],
        )
        self.assertEqual(list(target.rglob("*.sqlite*")), [])
        connection = sqlite3.connect(index_path)
        try:
            self.assertEqual(
                connection.execute("PRAGMA integrity_check").fetchone(),
                ("ok",),
            )
            metadata = connection.execute(
                "SELECT schema_version, generation, manifest_digest, entry_count FROM meta"
            ).fetchone()
            self.assertEqual(metadata[0], 6)
            self.assertGreaterEqual(metadata[1], 1)
            self.assertRegex(metadata[2], r"^sha256:[0-9a-f]{64}$")
            self.assertGreaterEqual(metadata[3], 0)
            self.assertEqual(
                connection.execute(
                    "SELECT count(*) FROM collections WHERE source_project_id IS NOT NULL"
                ).fetchone(),
                (1,),
            )
        finally:
            connection.close()

    def test_expedited_project_inherits_operational_global_preferences(self) -> None:
        target = self.setup_project(
            "expedited-project",
            self.project_answers("expedited-project"),
        )

        with (target / ".hive/config/harness.toml").open("rb") as stream:
            harness = tomllib.load(stream)
        self.assertEqual(harness["primary_host"], self.host)
        self.assertEqual(harness["setup_mode"], "expedited")
        self.assertEqual(harness["preference_provenance"], "global-inherited")
        self.assertEqual(harness["interface_language"], "ko")
        self.assertTrue(harness["wiki_enabled"])
        self.assertEqual(harness["wiki_language"], "both")
        self.assertEqual(harness["persona_id"], "friendly")
        self.assertTrue(harness["usage_monitor_enabled"])
        self.assertEqual(harness["usage_stop_remaining_percent"], 17)
        self.assertEqual(
            harness["selected_project_skills"],
            sorted(
                name
                for group in read_yaml(
                    REPOSITORY_ROOT / "harness/project-setup/skill-suites.yml"
                )["project_skill_groups"]
                for name in group["skills"]
            ),
        )
        self.assertEqual(harness["project_skill_policy_version"], 1)
        agents = (target / "AGENTS.md").read_text(encoding="utf-8")
        behavior = (target / ".agents/directives/00-project-harness.md").read_text(encoding="utf-8")
        self.assertIn("Interface language: `ko`", agents)
        self.assertIn(
            "A message written in another language does not by itself change this preference.",
            " ".join(behavior.split()),
        )
        self.assertIn(
            "Unless the user explicitly requests another language for the current prompt, write that prompt in English.",
            " ".join(behavior.split()),
        )
        self.assertIn("ASD-STE100 Simplified Technical English", behavior)
        self.assertIn("Translate meaning rather than English word order.", behavior)
        self.assertIn(
            "benign한 source claim ID",
            behavior,
        )
        self.assertIn(
            "원본 지식 항목 식별자",
            behavior,
        )
        self.assert_shared_user_store(target)

    def test_custom_project_preserves_explicit_project_preferences(self) -> None:
        answers = self.project_answers("custom-project")
        answers.update(
            {
                "setup_mode": "custom",
                "interface_language": "en",
                "wiki": {"enabled": True, "language": "en"},
                "persona": {"id": "strict"},
                "skills": {
                    "mode": "individual",
                    "selected": ["project-setup"],
                },
            }
        )
        target = self.setup_project("custom-project", answers)

        with (target / ".hive/config/harness.toml").open("rb") as stream:
            harness = tomllib.load(stream)
        self.assertEqual(harness["primary_host"], self.host)
        self.assertEqual(harness["setup_mode"], "custom")
        self.assertEqual(harness["preference_provenance"], "project-custom")
        self.assertEqual(harness["interface_language"], "en")
        self.assertTrue(harness["wiki_enabled"])
        self.assertEqual(harness["wiki_language"], "en")
        self.assertEqual(harness["persona_id"], "strict")
        self.assertTrue(harness["usage_monitor_enabled"])
        self.assertEqual(harness["usage_stop_remaining_percent"], 20)
        self.assertEqual(harness["selected_project_skills"], ["project-setup"])
        agents = (target / "AGENTS.md").read_text(encoding="utf-8")
        behavior = (target / ".agents/directives/00-project-harness.md").read_text(encoding="utf-8")
        self.assertIn("Interface language: `en`", agents)
        self.assertIn(
            "A message written in another language does not by itself change this preference.",
            " ".join(behavior.split()),
        )
        self.assertIn(
            "Unless the user explicitly requests another language for the current prompt, write that prompt in English.",
            " ".join(behavior.split()),
        )
        self.assertIn("ASD-STE100 Simplified Technical English", behavior)
        self.assertIn("Translate meaning rather than English word order.", behavior)
        self.assertIn(
            "benign한 source claim ID",
            behavior,
        )
        self.assertIn(
            "원본 지식 항목 식별자",
            behavior,
        )
        self.assert_shared_user_store(target)


class AntigravityConnectedSetupLifecycleConformance(
    ConnectedSetupLifecycleConformance
):
    host = "antigravity"
