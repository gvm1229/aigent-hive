"""User install, project bootstrap, and local-priority upgrade conformance."""

from __future__ import annotations

import json
import hashlib
import os
import stat
import subprocess
import sys
import tomllib
import importlib.util
from pathlib import Path
from zipfile import ZipFile

from jsonschema import Draft202012Validator, FormatChecker

from tests.conformance.support.harness import (
    ACTION_RESULT_SCHEMA,
    delete_project_setting,
    read_project_json,
    read_project_settings,
    write_project_setting,
    FIXTURE_ROOT,
    Phase1CliTestCase,
    REPOSITORY_ROOT,
    read_yaml,
    session_uuid,
    snapshot_tree,
    write_yaml,
)

PRODUCT_VERSION = tomllib.loads(
    (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8")
)["workspace"]["package"]["version"]


class ProjectLifecycleConformance(Phase1CliTestCase):
    def test_reviewed_skill_combination_requires_exact_approval_and_preserves_both_rule_sets(self) -> None:
        fixture = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.11.0/public-stable"
        metadata = json.loads((fixture / "manifest.json").read_bytes())
        archive = fixture / metadata["archive"]
        self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(), metadata["sha256"])
        target = self.work_root / "reviewed-combined-skill"
        with ZipFile(archive) as package:
            package.extractall(target)
        skill_path = ".agents/skills/ship/SKILL.md"
        skill = target / skill_path
        guard = b"\n## Project safeguard\nRun the project commit guard before committing.\n"
        skill.write_bytes(skill.read_bytes() + guard)
        original = snapshot_tree(target)
        identity = ["--target", str(target)]
        process, inputs = self.invoke("project", "upgrade", *identity, "--scan", "--skill-merge-inputs", "ship")
        self.assertEqual(process.returncode, 0, inputs)
        self.assertEqual(snapshot_tree(target), original)
        source = next(item for item in inputs["data"]["files"] if item["path"] == skill_path)
        combined = source["incoming_content"] + guard.decode("utf-8")
        request = {
            "schema_version": 1, "product_version": PRODUCT_VERSION,
            "project_base_digest": inputs["data"]["project_base_digest"],
            "files": [{"path": skill_path, "local_digest": source["local_digest"],
                       "incoming_digest": source["incoming_digest"], "merged_content": combined}],
        }
        request_path = self.work_root / "combined-skill.json"
        request_path.write_text(json.dumps(request), encoding="utf-8")
        Draft202012Validator(json.loads((REPOSITORY_ROOT / "schemas/project-skill-merge.schema.json").read_text())).validate(request)
        review = ["--skill-merges", str(request_path)]
        process, preview = self.invoke("project", "upgrade", *identity, *review, "--dry-run")
        self.assertEqual(process.returncode, 0, preview)
        approval = preview["data"]["skill_merge_approval_digest"]
        for provided in ([], ["--approve-skill-merge", "sha256:" + "0" * 64]):
            process, denied = self.invoke("project", "upgrade", *identity, *review, "--apply", *provided)
            self.assertNotEqual(process.returncode, 0, denied)
            self.assertEqual(snapshot_tree(target), original)
        reservations = ["--process-id", str(os.getpid())]
        for path in preview["changed_paths"]:
            reservations.extend(["--path", path])
        session = [*identity, "--host", "codex", "--session-id", session_uuid("reviewed-combination")]
        process, leased = self.invoke("session", "begin", *session, *reservations)
        self.assertEqual(process.returncode, 0, leased)
        try:
            process, applied = self.invoke("project", "upgrade", *identity, *review, "--apply", "--approve-skill-merge", approval)
            self.assertEqual(process.returncode, 0, applied)
        finally:
            self.invoke("session", "close", *session)
        self.assertEqual(skill.read_bytes(), combined.encode("utf-8"))
        self.assertIn(guard, skill.read_bytes())
        base = read_project_json(target, ".hive/config/project-base.json")
        upstream = next(item for item in base["files"] if item["path"] == skill_path)
        self.assertEqual(upstream["content"], source["incoming_content"])
        process, validated = self.invoke("project", "upgrade", *identity, "--validate")
        self.assertEqual(process.returncode, 0, validated)
        self.assertEqual(validated["changed_paths"], [])

    def test_public_0150_default_upgrade_with_verified_plugin_preserves_layout(self) -> None:
        fixture = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.15.0/public-stable"
        metadata = json.loads((fixture / "manifest.json").read_bytes())
        archive = fixture / metadata["archive"]
        self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(), metadata["sha256"])
        target = self.work_root / "public-0150-default"
        with ZipFile(archive) as package:
            package.extractall(target)
        self.assertFalse(read_yaml(target / ".hive/setup-answers.yml")["persistent_roles"])
        user = self.work_root / "verified-plugin-user"
        user.mkdir()
        env = {"HIVE_TEST_USER_ROOT": str(user)}
        process, result = self.invoke("install", "--scope", "user", "--host", "codex",
                                      "--user-root", str(user), "--apply", environment=env)
        self.assertEqual(process.returncode, 0, result)
        answers = self.write_user_setup_answers("plugin-setup", hosts=["codex"])
        process, result = self.invoke("setup", "--scope", "user", "--answers", str(answers),
                                      "--user-root", str(user), "--apply", environment=env)
        self.assertEqual(process.returncode, 0, result)
        # User validation verifies native registration and source fingerprints, without a host call.
        process, result = self.invoke("setup", "--scope", "user", "--answers", str(answers),
                                      "--user-root", str(user), "--validate", environment=env)
        self.assertEqual(process.returncode, 0, result)
        foreign = target / "team-owned.txt"
        foreign.write_bytes(b"team bytes\r\n")
        before = snapshot_tree(target)
        identity = ["--target", str(target), "--user-root", str(user)]
        process, preview = self.invoke("project", "upgrade", *identity, "--dry-run", environment=env)
        self.assertEqual(process.returncode, 0, preview)
        self.assertEqual(snapshot_tree(target), before)
        process, applied = self.invoke("project", "upgrade", *identity, "--apply", environment=env)
        self.assertEqual(process.returncode, 0, applied)
        self.assertFalse(read_yaml(target / ".hive/setup-answers.yml").get("compact_layout", False))
        for name in ["GEMINI.md", "CLAUDE.md", ".prettierignore"]:
            self.assertTrue((target / name).is_file(), name)
        self.assertEqual(foreign.read_bytes(), b"team bytes\r\n")
        process, validated = self.invoke("project", "upgrade", *identity, "--validate", environment=env)
        self.assertEqual(process.returncode, 0, validated)
        after = snapshot_tree(target)
        process, again = self.invoke("project", "upgrade", *identity, "--apply", environment=env)
        self.assertEqual(process.returncode, 0, again)
        self.assertEqual(again["changed_paths"], [])
        self.assertEqual(snapshot_tree(target), after)

    def test_all_public_stable_predecessors_preserve_and_recover(self) -> None:
        self._qualify_all_public_stable_predecessors(failure_tests=True)

    def test_public_all_stable_predecessors_preserve_and_upgrade(self) -> None:
        self._qualify_all_public_stable_predecessors(failure_tests=False)

    def _qualify_all_public_stable_predecessors(self, *, failure_tests: bool) -> None:
        path = REPOSITORY_ROOT / "scripts/qualify-project-predecessors.py"
        spec = importlib.util.spec_from_file_location("predecessor_qualification", path)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        report = module.qualify(self.hive_binary, self.work_root / "predecessors", PRODUCT_VERSION, failure_tests)
        self.assertEqual([row["source_version"] for row in report["results"]], report["required_sources"])

    def test_public_0103_native_owner_with_available_detection_upgrades(self) -> None:
        self._check_public_0103_upgrade(crlf=False, local_note=False)

    def test_public_0103_crlf_marker_refreshes_rules_and_preserves_local_text(self) -> None:
        for local_note in (False, True):
            with self.subTest(local_note=local_note):
                self._check_public_0103_upgrade(crlf=True, local_note=local_note)

    def _check_public_0103_upgrade(self, *, crlf: bool, local_note: bool) -> None:
        fixtures = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.10.3"
        manifest = json.loads((fixtures / "manifest.json").read_bytes())
        archive_path = fixtures / manifest["archive"]
        self.assertEqual(hashlib.sha256(archive_path.read_bytes()).hexdigest(), manifest["sha256"])
        suffix = f"-crlf-{local_note}" if crlf else ""
        target = self.work_root / f"published-0103-native-available{suffix}"
        with ZipFile(archive_path) as archive:
            for member in archive.infolist():
                self.assertFalse(Path(member.filename).is_absolute())
                self.assertNotIn("..", Path(member.filename).parts)
            archive.extractall(target)
        agents_path = target / "AGENTS.md"
        note = b"Team-local note: keep repository conventions.\r\n\r\n"
        if crlf:
            agents_path.write_bytes(agents_path.read_bytes().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))
        if local_note:
            agents_path.write_bytes(agents_path.read_bytes().replace(b"## Entry rules\r\n", note + b"## Entry rules\r\n"))
        formatter = target / ".prettierignore"
        foreign_formatter = b"# Team format rule\r\nvendor-output/\r\n"
        formatter.write_bytes(foreign_formatter + formatter.read_bytes())
        original = snapshot_tree(target)
        harness_path = target / ".hive/config/harness.toml"
        before = tomllib.loads(harness_path.read_text(encoding="utf-8"))
        self.assertEqual(before["harness_version"], "0.10.3")
        self.assertEqual(before["external_capability_detection"], "available")
        self.assertEqual(before["resolved_owner"], "host-native")
        for mode in ("--scan", "--dry-run"):
            process, result = self.invoke("project", "upgrade", "--target", str(target), mode)
            self.assertEqual(process.returncode, 0, result)
            self.assertEqual(snapshot_tree(target), original)
        paths = result["changed_paths"]
        self.assertIn(".agents/directives/00-project-harness.md", paths)
        identity = ["--target", str(target), "--host", "codex", "--session-id", session_uuid("refresh-upgrade")]
        reservations = ["--process-id", str(os.getpid())]
        for path in paths:
            reservations.extend(["--path", path])
        process, result = self.invoke("session", "begin", *identity, *reservations)
        self.assertEqual(process.returncode, 0, result)
        try:
            process, result = self.invoke("session", "check", *identity, *reservations)
            self.assertEqual(process.returncode, 0, result)
            for mode in ("--apply", "--validate"):
                process, result = self.invoke("project", "upgrade", "--target", str(target), mode)
                self.assertEqual(process.returncode, 0, result)
        finally:
            process, result = self.invoke("session", "close", *identity)
            self.assertEqual(process.returncode, 0, result)
        after = tomllib.loads(harness_path.read_text(encoding="utf-8"))
        self.assertEqual(after["harness_version"], PRODUCT_VERSION)
        updated_agents = agents_path.read_bytes()
        self.assertIn(b".agents/directives/00-project-harness.md", updated_agents)
        self.assertIn(b"Hive installation is optional for collaborators", (target / ".agents/directives/00-project-harness.md").read_bytes())
        self.assertIn(b".agents/directives/00-project-harness.md", updated_agents)
        self.assertIn(b"In Hive-enabled mode, require exact path reservations", (target / ".agents/directives/00-project-harness.md").read_bytes())
        self.assertNotIn(b"- Before an automated edit, reserve exact paths", updated_agents)
        self.assertIn(b"## Hive availability gate", (target / ".agents/directives/00-project-harness.md").read_bytes())
        if local_note:
            self.assertIn(note, updated_agents)
        for key in ("external_capability_detection", "resolved_owner"):
            self.assertEqual(after[key], before[key])
        self.assertEqual((target / "team-note.txt").read_bytes(), original["team-note.txt"][1])
        self.assertTrue(formatter.read_bytes().startswith(foreign_formatter))
        self.assertEqual(
            (target / "AGENTS.md").read_bytes().split(b"<!-- AIGENT-HIVE:START -->")[0],
            original["AGENTS.md"][1].split(b"<!-- AIGENT-HIVE:START -->")[0],
        )
        tampered = self.work_root / f"published-0103-wrong-owner{suffix}"
        with ZipFile(archive_path) as archive:
            archive.extractall(tampered)
        config = tampered / ".hive/config/harness.toml"
        config.write_bytes(config.read_bytes().replace(b'resolved_owner = "host-native"', b'resolved_owner = "omc"'))
        before_rejection = snapshot_tree(tampered)
        process, _ = self.invoke("project", "upgrade", "--target", str(tampered), "--scan")
        self.assertNotEqual(process.returncode, 0)
        self.assertEqual(snapshot_tree(tampered), before_rejection)

    def test_collaborator_directives_upgrade_preserves_foreign_bytes_and_recovers(self) -> None:
        self._check_collaborator_directives_upgrade(inject_failure=True)

    def test_public_collaborator_upgrade_preserves_foreign_bytes(self) -> None:
        self._check_collaborator_directives_upgrade(inject_failure=False)

    def _check_collaborator_directives_upgrade(self, *, inject_failure: bool) -> None:
        fixtures = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.10.0"
        manifest = json.loads((fixtures / "manifest.json").read_bytes())
        for host in ("codex", "claude", "antigravity"):
            with self.subTest(host=host):
                target = self.work_root / f"collaborator-upgrade-{host}"
                source = fixtures / f"{host}.zip"
                self.assertEqual(
                    "sha256:" + hashlib.sha256(source.read_bytes()).hexdigest(),
                    manifest["hosts"][host],
                )
                with ZipFile(source) as archive:
                    for member in archive.infolist():
                        self.assertFalse(Path(member.filename).is_absolute())
                        self.assertNotIn("..", Path(member.filename).parts)
                    archive.extractall(target)
                agents = target / "AGENTS.md"
                before_agents = agents.read_bytes()
                original_rule = b"- Before an automated edit, reserve exact paths through the session coordination directive."
                self.assertIn(original_rule, before_agents)
                locally_changed = before_agents.replace(
                    original_rule,
                    b"- Before any automated edit, always require Hive even when it is unavailable.",
                )
                prefix, block = before_agents.split(b"<!-- AIGENT-HIVE:START -->", 1)
                _, suffix = block.split(b"<!-- AIGENT-HIVE:END -->", 1)
                foreign = b"\r\n<!-- framework-owned -->\r\nKeep framework instructions.\r\n"
                agents.write_bytes(locally_changed + foreign)
                directive = target / ".agents/directives/00-project-harness.md"
                local_note = b"\n- Team-local note: run the existing project tests.\n"
                directive.write_bytes(directive.read_bytes() + local_note)
                user_rule = target / ".agents/directives/05-user-rules.md"
                user_rule.write_bytes(b"# Team rules\r\nRun project tests.\r\n")
                other_config = target / ".other-tool-settings.json"
                other_config.write_bytes(b'{"enabled":true,"owner":"collaborator"}\r\n')

                def active_snapshot():
                    return {
                        path: value for path, value in snapshot_tree(target).items()
                        if not path.startswith((".hive/backups", ".hive/runtime"))
                    }

                original = active_snapshot()
                for mode in ("--scan", "--dry-run"):
                    process, result = self.invoke("project", "upgrade", "--target", str(target), mode)
                    self.assertEqual(process.returncode, 0, result)
                    self.assertEqual(active_snapshot(), original)
                # Fault injection is deliberately unavailable in signed release binaries.
                # The public path still checks preview, ownership, activation and idempotence.
                if inject_failure:
                    failed, result = self.invoke(
                        "project", "upgrade", "--target", str(target), "--apply",
                        environment={"HIVE_PROJECT_UPGRADE_FAIL_AFTER": "1"},
                    )
                    self.assertNotEqual(failed.returncode, 0, result)
                    self.assertEqual(active_snapshot(), original)
                for mode in ("--apply", "--validate"):
                    process, result = self.invoke("project", "upgrade", "--target", str(target), mode)
                    self.assertEqual(process.returncode, 0, result)
                updated = agents.read_bytes()
                self.assertEqual(updated.split(b"<!-- AIGENT-HIVE:START -->", 1)[0], prefix)
                self.assertEqual(updated.split(b"<!-- AIGENT-HIVE:END -->", 1)[1], suffix + foreign)
                self.assertIn(b".agents/directives/00-project-harness.md", updated)
                self.assertIn(b"Hive installation is optional for collaborators", (target / ".agents/directives/00-project-harness.md").read_bytes())
                self.assertIn(b".agents/directives/00-project-harness.md", updated)
                self.assertIn(b"In Hive-enabled mode, require exact path reservations", (target / ".agents/directives/00-project-harness.md").read_bytes())
                self.assertNotIn(b"always require Hive even when it is unavailable", updated)
                behavior = (target / ".agents/directives/00-project-harness.md").read_bytes()
                self.assertEqual(behavior.count(local_note), 1)
                self.assertEqual(behavior.replace(local_note, b"", 1), (REPOSITORY_ROOT / "harness/directives/00-project-harness.md").read_bytes())
                self.assertEqual(user_rule.read_bytes(), b"# Team rules\r\nRun project tests.\r\n")
                self.assertEqual(other_config.read_bytes(), b'{"enabled":true,"owner":"collaborator"}\r\n')
                upgraded = active_snapshot()
                process, result = self.invoke("project", "upgrade", "--target", str(target), "--apply")
                self.assertEqual(process.returncode, 0, result)
                self.assertEqual(active_snapshot(), upgraded)

    def test_published_test2_is_not_a_stable_backwards_compatibility_target(self) -> None:
        self._check_same_product_test_upgrade("0.10.0-test.2")

    def test_published_test4_is_not_a_stable_backwards_compatibility_target(self) -> None:
        self._check_same_product_test_upgrade("0.10.0-test.4")

    def test_new_project_base_retains_test_package_identity_and_rejects_origin_tampering(self) -> None:
        target = self.work_root / "package-origin-project"
        target.mkdir()
        process, result = self.invoke_setup(target)
        self.assertEqual(process.returncode, 0, result)
        ledger_path = ".hive/config/project-base.json"
        ledger = read_project_json(target, ledger_path)
        version = subprocess.check_output([str(self.hive_binary), "--version"], text=True)
        if "developer test build" in version:
            import re
            number = re.search(r"test #(\d+)", version)
            expected = PRODUCT_VERSION + ("-test." + number.group(1) if number else "-test")
            self.assertEqual(ledger.get("package_version"), expected)
        else:
            # OV170-099: every package records itself, stable included.
            self.assertIn(ledger.get("package_version"), (PRODUCT_VERSION, PRODUCT_VERSION + "-dev"))
        ledger["package_version"] = "0.11.0-test.6"
        write_project_setting(
            target,
            ledger_path,
            json.dumps(ledger, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n",
        )
        before = snapshot_tree(target)
        process, result = self.invoke("project", "upgrade", "--target", str(target), "--apply")
        self.assertNotEqual(process.returncode, 0, result)
        self.assertIn("digest", result["message"])
        self.assertEqual(snapshot_tree(target), before)

    def _check_same_product_test_upgrade(self, version: str) -> None:
        fixture_root = REPOSITORY_ROOT / "tests/fixtures/project-predecessors/0.10.0"
        fixture_manifest = json.loads((fixture_root / "manifest.json").read_bytes())
        for host in ("codex", "claude", "antigravity"):
            with self.subTest(host=host):
                target = self.work_root / f"published-{version}-{host}"
                source = fixture_root / f"{host}.zip"
                self.assertEqual(
                    "sha256:" + hashlib.sha256(source.read_bytes()).hexdigest(),
                    fixture_manifest["hosts"][host],
                )
                with ZipFile(source) as archive:
                    for member in archive.infolist():
                        member_path = Path(member.filename)
                        self.assertFalse(member_path.is_absolute())
                        self.assertNotIn("..", member_path.parts)
                    archive.extractall(target)
                ledger_path = target / ".hive/config/project-base.json"
                ledger = json.loads(ledger_path.read_bytes())
                for entry in ledger["files"]:
                    if entry["path"] == ".agents/directives/04-korean-language.md":
                        if version not in ("0.10.0-test.2", "0.10.0-test.4"):
                            continue
                        base = "0.10.0-test.2"
                        source = "directives/04-korean-language.md"
                    elif entry["path"] in (".agents/skills/humanize-kor/SKILL.md", ".claude/skills/humanize-kor/SKILL.md"):
                        if version not in ("0.10.0-test.2", "0.10.0-test.4"):
                            continue
                        base = "0.10.0-test.2"
                        source = "skills/humanize-kor/SKILL.md"
                    elif version == "0.10.0-test.4" and entry["path"].endswith(
                        ("/knowledge-recall/SKILL.md", "/knowledge-maintain/SKILL.md")
                    ):
                        base = "0.10.0-test.4"
                        source = "skills/" + "/".join(entry["path"].split("/")[-2:])
                    else:
                        continue
                    content = (REPOSITORY_ROOT / "harness/project-bases" / base / source).read_bytes()
                    (target / entry["path"]).write_bytes(content)
                    entry["content"] = content.decode("utf-8")
                    entry["content_digest"] = "sha256:" + hashlib.sha256(content).hexdigest()
                del ledger["ledger_digest"]
                unsigned = json.dumps(ledger, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
                ledger["ledger_digest"] = "sha256:" + hashlib.sha256(unsigned).hexdigest()
                ledger_path.write_bytes(json.dumps(ledger, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8") + b"\n")
                before = snapshot_tree(target)
                for mode in ("--scan", "--dry-run", "--apply", "--validate"):
                    process, result = self.invoke("project", "upgrade", "--target", str(target), mode)
                    self.assertNotEqual(process.returncode, 0, result)
                    self.assertIn("test package", result["message"])
                    self.assertEqual(snapshot_tree(target), before)
                self.assertIn("OMX bytes must survive exactly.", (target / "AGENTS.md").read_text("utf-8"))

    def setUp(self) -> None:
        super().setUp()
        self.fake_bin = self.work_root / "fake-bin"
        self.fake_bin.mkdir()
        self.host_log = self.work_root / "host-commands.jsonl"
        for host in ("codex", "claude", "antigravity"):
            self._write_fake_host(host)

    def _write_fake_host(self, host: str) -> None:
        program = f"""\
import json
import os
import shutil
import sys
from pathlib import Path

with open(os.environ["HIVE_TEST_HOST_LOG"], "a", encoding="utf-8") as stream:
    stream.write(json.dumps({{"program": os.path.basename(sys.argv[0]), "argv": sys.argv[1:]}}) + "\\n")
host = {host!r}
arguments = sys.argv[1:]
if arguments == ["--version"]:
    print({{"codex": "codex-cli 0.145.0", "claude": "2.1.0 (Claude Code)", "antigravity": "1.1.7"}}[host])
    raise SystemExit(0)

state_path = os.environ["HIVE_TEST_HOST_LOG"] + "." + host + ".state"
try:
    with open(state_path, encoding="utf-8") as stream:
        state = json.load(stream)
except FileNotFoundError:
    state = {{"marketplace": False, "plugin": False}}

command = " ".join(arguments)
if host == "antigravity" and command.startswith("plugin install "):
    source = Path(arguments[2])
    hive_root = next(parent for parent in source.parents if parent.name == ".hive")
    stage = hive_root.parent / ".gemini/config/plugins/aigent-hive"
    if stage.exists():
        shutil.rmtree(stage)
    shutil.copytree(source, stage)
    for candidate in sorted(stage.rglob("*"), reverse=True):
        if candidate.is_dir() and not any(candidate.iterdir()):
            candidate.rmdir()
    state["plugin"] = True
    state["stage"] = str(stage)
elif host == "antigravity" and command == "plugin uninstall aigent-hive":
    stage = Path(state.get("stage", ""))
    if state.get("stage") and stage.exists():
        shutil.rmtree(stage)
    state["plugin"] = False
elif command.startswith("plugin marketplace add "):
    if host == "claude":
        if arguments[3].startswith(chr(92) * 2 + "?" + chr(92)):
            print("Invalid marketplace source format. Try: owner/repo, https://..., or ./path", file=sys.stderr)
            raise SystemExit(1)
        source = Path(arguments[3])
        marketplace_manifest = json.loads((source / ".claude-plugin/marketplace.json").read_text(encoding="utf-8"))
        assert marketplace_manifest["name"] == "aigent-hive"
        assert marketplace_manifest["plugins"][0]["source"] == "./plugins/aigent-hive"
        plugin_manifest = json.loads((source / "plugins/aigent-hive/.claude-plugin/plugin.json").read_text(encoding="utf-8"))
        assert plugin_manifest["name"] == "aigent-hive"
        assert (source / "plugins/aigent-hive/skills/user-setup/SKILL.md").is_file()
    state["marketplace"] = True
elif command in ("plugin add aigent-hive@aigent-hive --json", "plugin install aigent-hive@aigent-hive --scope user"):
    state["plugin"] = True
elif "plugin marketplace remove" in command:
    state["marketplace"] = False
elif command.startswith("plugin remove ") or command.startswith("plugin uninstall "):
    state["plugin"] = False

with open(state_path, "w", encoding="utf-8") as stream:
    json.dump(state, stream)

root = os.path.dirname(os.environ["HIVE_TEST_HOST_LOG"])
user_root = os.environ.get("HIVE_TEST_USER_ROOT")
if command == "plugin marketplace list --json":
    if host == "codex":
        marketplace = os.path.join(user_root, ".hive/marketplaces/codex") if user_root else os.path.join(root, "user-codex/.hive/marketplaces/codex")
        entries = [{{"name": "aigent-hive", "root": marketplace}}] if state["marketplace"] else []
        print(json.dumps({{"marketplaces": entries}}))
    else:
        marketplace = os.path.join(user_root, ".hive/marketplaces/claude") if user_root else os.path.join(root, "user-claude/.hive/marketplaces/claude")
        entries = [{{"name": "aigent-hive", "source": "directory", "path": marketplace}}] if state["marketplace"] else []
        print(json.dumps(entries))
elif host == "antigravity" and command == "plugin list":
    if state["plugin"]:
        print(json.dumps({{"imports": [{{
            "name": "aigent-hive",
            "source": "antigravity",
            "importedAt": "2026-07-27T00:00:00Z",
            "components": ["skills", "hooks"],
        }}]}}))
    else:
        print("No imported plugins.")
elif command in {{"plugin list --json", "plugin list --json --marketplace aigent-hive"}}:
    if host == "codex":
        plugin_root = os.path.join(user_root, ".hive/marketplaces/codex") if user_root else os.path.join(root, "user-codex/.hive/marketplaces/codex")
        entries = [{{
            "pluginId": "aigent-hive@aigent-hive",
            "version": {PRODUCT_VERSION!r},
            "enabled": True,
            "source": {{"path": os.path.join(plugin_root, "plugins/aigent-hive")}},
            "marketplaceSource": {{"source": plugin_root}},
        }}] if state["plugin"] else []
        print(json.dumps({{"installed": entries, "available": []}}))
    else:
        entries = [{{"id": "aigent-hive@aigent-hive", "version": {PRODUCT_VERSION!r}, "enabled": True, "scope": "user"}}] if state["plugin"] else []
        print(json.dumps(entries))
else:
    print("{{}}")
"""
        if os.name == "nt":
            executable_name = "agy" if host == "antigravity" else host
            python_path = self.fake_bin / f"{executable_name}.py"
            python_path.write_text(program, encoding="utf-8")
            command_path = self.fake_bin / f"{executable_name}.cmd"
            command_path.write_text(
                f'@"{os.sys.executable}" "%~dp0\\{executable_name}.py" %*\r\n',
                encoding="utf-8",
            )
            return
        executable_name = "agy" if host == "antigravity" else host
        command_path = self.fake_bin / executable_name
        command_path.write_text(
            f"#!{os.sys.executable}\n{program}",
            encoding="utf-8",
        )
        command_path.chmod(command_path.stat().st_mode | stat.S_IXUSR)

    def invoke(
        self,
        *arguments: str,
        environment: dict[str, str] | None = None,
        parent_argument: bytes | None = None,
    ) -> tuple[subprocess.CompletedProcess[str], dict[str, object]]:
        command: list[str | bytes] = [str(self.hive_binary), *arguments, "--output", "json"]
        if parent_argument is not None:
            # A Python parent that carries this argument in its own command line starts Hive.
            relay = "import subprocess, sys; sys.exit(subprocess.run(sys.argv[2:]).returncode)"
            command = [sys.executable, "-c", relay, parent_argument, *command]
        process = subprocess.run(
            command,
            cwd=REPOSITORY_ROOT,
            check=False,
            text=True,
            capture_output=True,
            env={
                **os.environ,
                "PATH": str(self.fake_bin)
                + os.pathsep
                + os.environ.get("PATH", ""),
                "HIVE_TEST_HOST_LOG": str(self.host_log),
                **(environment or {}),
            },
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
        return process, result

    def setup_project(
        self,
        name: str,
        *,
        host: str = "codex",
        foreign_guidance: bool = True,
    ) -> Path:
        target = self.work_root / name
        target.mkdir()
        if foreign_guidance:
            (target / "AGENTS.md").write_text(
                "# Foreign project rules\n\n"
                "<!-- omx:generated:agents-md -->\n"
                "OMX bytes must survive exactly.\n",
                encoding="utf-8",
            )
            (target / "CLAUDE.md").write_text(
                "# Existing Claude adapter\n",
                encoding="utf-8",
            )
            (target / "GEMINI.md").write_text(
                "# Existing Gemini adapter\n",
                encoding="utf-8",
            )
        if host == "claude":
            answers = FIXTURE_ROOT / "answers-claude.yml"
            capabilities = "capabilities-claude-omc.json"
        elif host == "antigravity":
            value = read_yaml(FIXTURE_ROOT / "answers-base.yml")
            value["primary_host"] = "antigravity"
            answers = self.work_root / f"{name}-answers.yml"
            write_yaml(answers, value)
            capabilities = "capabilities-antigravity-absent.json"
        else:
            answers = FIXTURE_ROOT / "answers-base.yml"
            capabilities = "capabilities-codex-omx.json"
        process, result = self.invoke_setup(
            target,
            answers=answers,
            capabilities=capabilities,
        )
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(result["code"], "hive.setup-complete")
        return target

    def write_user_setup_answers(
        self,
        name: str,
        *,
        hosts: list[str],
        wiki_enabled: bool = True,
        skills_mode: str = "all",
        selected_skills: list[str] | None = None,
        usage_enabled: bool = False,
        threshold: int = 20,
    ) -> Path:
        path = self.work_root / f"{name}.yml"
        skills: dict[str, object]
        if skills_mode == "all":
            skills = {
                "mode": "all",
            }
        else:
            skills = {
                "mode": "individual",
                "selected": selected_skills or ["user-setup"],
            }
        write_yaml(
            path,
            {
                "schema_version": 1,
                "interface_language": "ko",
                "wiki": {"enabled": wiki_enabled, "language": "both"},
                "profile": {"contexts": ["web-developer"]},
                "persona": {"id": "balanced"},
                "selected_hosts": hosts,
                "skills": skills,
                "usage_monitor": {
                    "enabled": usage_enabled,
                    "threshold_remaining_percent": threshold,
                    "codexbar_fallback_enabled": False,
                },
            },
        )
        return path

    def test_claude_user_lifecycle_accepts_a_unicode_root_with_spaces(self) -> None:
        user_root = self.work_root / "user space 한글"
        user_root.mkdir()
        for action, mode in (("install", "--apply"), ("install", "--validate"),
                             ("install", "--apply"), ("update", "--apply")):
            process, result = self.invoke(
                action, "--scope", "user", "--host", "claude", "--user-root", str(user_root), mode,
                environment={"HIVE_TEST_USER_ROOT": str(user_root)},
            )
            self.assertEqual(process.returncode, 0, process.stderr)
            self.assertEqual(result["status"], "success")
        calls = [json.loads(line) for line in self.host_log.read_text("utf-8").splitlines()]
        adds = [row for row in calls if row["argv"][:3] == ["plugin", "marketplace", "add"]]
        self.assertEqual(len(adds), 1)
        self.assertEqual(Path(adds[0]["argv"][3]), user_root / ".hive/marketplaces/claude")
        self.assertFalse((user_root / ".hive/install-transactions/claude.json").exists())

    def assert_failed_parent_check_installs_normally(
        self,
        name: str,
        expected: set[str],
        *,
        environment: dict[str, str] | None = None,
        parent_argument: bytes | None = None,
    ) -> None:
        user_root = self.work_root / name
        user_root.mkdir()
        for action in ("install", "update"):
            process, result = self.invoke(
                action, "--scope", "user", "--host", "claude", "--user-root", str(user_root),
                "--apply",
                environment={"HIVE_TEST_USER_ROOT": str(user_root), **(environment or {})},
                parent_argument=parent_argument,
            )
            self.assertEqual(process.returncode, 0, process.stderr)
            self.assertEqual(result["status"], "success")
            self.assertIn(result["data"]["parent_check"], expected)

    def test_user_install_without_a_parent_proof_helper_installs_normally(self) -> None:
        # Windows CI saw `install --apply` exit 2 "Setup is pending" when the PowerShell
        # parent-proof helper failed: any helper failure was taken as an older Hive updater.
        # A missing system root makes the helper fail on every run. The child environment keeps
        # the inherited SYSTEMROOT beside this override, so the helper either cannot start or
        # its PowerShell fails before reading the parent.
        if os.name != "nt":
            self.skipTest("the parent-proof helper runs only on Windows")
        self.assert_failed_parent_check_installs_normally(
            "user without helper",
            {"spawn-failed", "query-failed"},
            environment={"SystemRoot": str(self.work_root / "missing-system-root")},
        )

    def test_user_install_with_an_unreadable_parent_command_line_installs_normally(self) -> None:
        # Linux reads the parent's procfs command line before its image name; a parent argument
        # that is not UTF-8 makes that query fail on every run without proving a Hive parent.
        if not sys.platform.startswith("linux"):
            self.skipTest("the procfs parent check runs only on Linux")
        self.assert_failed_parent_check_installs_normally(
            "user with unreadable parent",
            {"query-failed"},
            parent_argument=bytes([0xFF]) + b"-not-utf8",
        )

    def test_user_install_preserves_foreign_guidance_for_all_hosts(self) -> None:
        cases = {
            "codex": (".codex/AGENTS.override.md", "OMX override bytes\n"),
            "claude": (".claude/CLAUDE.md", "OMC global bytes\n"),
            "antigravity": (".gemini/GEMINI.md", "Gemini global bytes\n"),
        }
        for host, (relative, foreign) in cases.items():
            with self.subTest(host=host):
                user_root = self.work_root / f"user-{host}"
                guidance = user_root / relative
                guidance.parent.mkdir(parents=True)
                guidance.write_text(foreign, encoding="utf-8")
                if host == "codex":
                    base = user_root / ".codex/AGENTS.md"
                    base.write_text("Base OMX bytes\n", encoding="utf-8")
                before = snapshot_tree(user_root)

                dry, dry_result = self.invoke(
                    "install",
                    "--scope",
                    "user",
                    "--host",
                    host,
                    "--user-root",
                    str(user_root),
                    "--dry-run",
                )
                self.assertEqual(dry.returncode, 0, dry.stderr)
                self.assertEqual(
                    dry_result["code"], "hive.user-install-dry-run-complete"
                )
                self.assertEqual(snapshot_tree(user_root), before)

                applied, applied_result = self.invoke(
                    "install",
                    "--scope",
                    "user",
                    "--host",
                    host,
                    "--user-root",
                    str(user_root),
                    "--apply",
                )
                self.assertEqual(applied.returncode, 0, applied.stderr)
                self.assertEqual(
                    applied_result["code"], "hive.user-install-complete"
                )
                if host == "antigravity":
                    self.assertEqual(
                        applied_result["data"]["qualified_host_version"],
                        "1.1.7",
                    )
                    self.assertEqual(
                        applied_result["data"]["host_version_range"],
                        ">=1.1.7 <3.0.0",
                    )
                    host_calls = [
                        json.loads(line)
                        for line in self.host_log.read_text(
                            encoding="utf-8"
                        ).splitlines()
                    ]
                    self.assertTrue(
                        any(
                            Path(call["program"]).stem == "agy"
                            for call in host_calls
                        )
                    )
                installed = guidance.read_text(encoding="utf-8")
                self.assertTrue(installed.startswith(foreign))
                self.assertEqual(
                    installed.count("<!-- AIGENT-HIVE:USER:START -->"), 1
                )
                self.assertEqual(
                    installed.count("<!-- AIGENT-HIVE:USER:END -->"), 1
                )
                manifest = json.loads(
                    (
                        user_root / f".hive/install/{host}.json"
                    ).read_text(encoding="utf-8")
                )
                self.assertEqual(manifest["host"], host)
                self.assertTrue(manifest["source_release_digest"].startswith("sha256:"))
                self.assertFalse((user_root / ".hive/knowledge").exists())
                self.assertIn("State / 상태: `setup-required`", installed)
                if host == "antigravity":
                    # OV170-083: the plugin is the only Skill source, no second copy.
                    self.assertFalse((user_root / ".gemini/config/skills").exists())
                    self.assertEqual(
                        json.loads(
                            (
                                user_root
                                / ".gemini/config/plugins/aigent-hive/plugin.json"
                            ).read_text(encoding="utf-8")
                        ),
                        json.loads(
                            (
                                REPOSITORY_ROOT
                                / "harness/plugins/aigent-hive/plugin.json"
                            ).read_text(encoding="utf-8")
                        ),
                    )
                    self.assertTrue(
                        (
                            user_root
                            / ".gemini/config/plugins/aigent-hive/hooks.json"
                        ).is_file()
                    )
                    self.assertTrue(
                        (
                            user_root
                            / ".gemini/config/plugins/aigent-hive"
                            / "skills/user-setup/SKILL.md"
                        ).is_file()
                    )
                else:
                    self.assertTrue(
                        (
                            user_root
                            / f".hive/marketplaces/{host}/plugins/aigent-hive"
                            / "skills/user-setup/SKILL.md"
                        ).is_file()
                    )
                    self.assertFalse(
                        (
                            user_root
                            / f".hive/marketplaces/{host}/plugins/aigent-hive"
                            / "skills/prompt-refine/SKILL.md"
                        ).exists()
                    )
                    if host == "codex":
                        marketplace = (
                            user_root
                            / ".hive/marketplaces/codex"
                            / ".agents/plugins/marketplace.json"
                        )
                        self.assertEqual(
                            json.loads(marketplace.read_text(encoding="utf-8"))[
                                "plugins"
                            ][0]["source"]["path"],
                            "./plugins/aigent-hive",
                        )
                        self.assertFalse(
                            (
                                user_root
                                / ".hive/marketplaces/codex/marketplace.json"
                            ).exists()
                        )

                valid, valid_result = self.invoke(
                    "install",
                    "--scope",
                    "user",
                    "--host",
                    host,
                    "--user-root",
                    str(user_root),
                    "--validate",
                )
                self.assertEqual(valid.returncode, 0, valid.stderr)
                self.assertEqual(valid_result["code"], "hive.user-install-valid")
                if host == "codex":
                    self.assertEqual(
                        (user_root / ".codex/AGENTS.md").read_text(encoding="utf-8"),
                        "Base OMX bytes\n",
                    )

    def test_global_setup_projects_selected_skills_and_wiki_preferences(self) -> None:
        user_root = self.work_root / "user-codex"
        user_root.mkdir()
        environment = {"HIVE_TEST_USER_ROOT": str(user_root)}
        installed, install_result = self.invoke(
            "install",
            "--scope",
            "user",
            "--host",
            "codex",
            "--user-root",
            str(user_root),
            "--apply",
            environment=environment,
        )
        self.assertEqual(installed.returncode, 0, installed.stderr)
        self.assertEqual(install_result["code"], "hive.user-install-complete")

        all_built_ins = self.write_user_setup_answers(
            "all-built-ins-user-setup",
            hosts=["codex"],
        )
        before_preview = snapshot_tree(user_root)
        preview, preview_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(all_built_ins),
            "--user-root",
            str(user_root),
            "--dry-run",
            environment=environment,
        )
        self.assertEqual(preview.returncode, 0, preview.stderr)
        self.assertEqual(
            preview_result["code"], "hive.user-setup-dry-run-complete"
        )
        self.assertEqual(preview_result["data"]["setup_state"], "setup-required")
        self.assertEqual(snapshot_tree(user_root), before_preview)
        self.assertIn(
            "knowledge-recall", preview_result["data"]["resolved_skills"]
        )
        self.assertIn(
            ".hive/config/user-setup.yml", preview_result["changed_paths"]
        )
        self.assertIn(
            ".agents/directives/00-hive-user.md",
            preview_result["changed_paths"],
        )
        self.assertNotIn(
            ".agents/skills/prompt-refine/SKILL.md",
            preview_result["changed_paths"],
        )
        self.assertIn(
            ".hive/marketplaces/codex/plugins/aigent-hive/skills/"
            "prompt-refine/SKILL.md",
            preview_result["changed_paths"],
        )

        applied, applied_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(all_built_ins),
            "--user-root",
            str(user_root),
            "--apply",
            environment=environment,
        )
        self.assertEqual(applied.returncode, 0, applied.stderr)
        self.assertEqual(applied_result["code"], "hive.user-setup-complete")
        self.assertEqual(applied_result["data"]["setup_state"], "operational")
        refresh_copies = [
            user_root / ".hive/marketplaces/codex/plugins/aigent-hive/skills/project-refresh",
        ]
        for refresh in refresh_copies:
            self.assertTrue((refresh / "SKILL.md").is_file())
            self.assertTrue(
                read_yaml(refresh / "agents/openai.yaml")["policy"]["allow_implicit_invocation"]
            )
        self.assertFalse((user_root / ".agents/skills/project-refresh/SKILL.md").exists())
        self.assertTrue((user_root / ".hive/knowledge/Wiki/index.md").is_file())
        self.assertTrue((user_root / ".hive/index/hive.sqlite3").is_file())
        self.assertFalse(
            (user_root / ".agents/skills/prompt-refine/SKILL.md").is_file()
        )
        self.assertTrue(
            (
                user_root
                / ".hive/marketplaces/codex/plugins/aigent-hive"
                / "skills/prompt-refine/SKILL.md"
            ).is_file()
        )
        self.assertTrue(
            (user_root / ".hive/marketplaces/codex/plugins/aigent-hive/skills/usage-monitor/SKILL.md").is_file()
        )
        guidance = (user_root / ".codex/AGENTS.md").read_text(encoding="utf-8")
        self.assertIn("상태: `operational`", guidance)
        self.assertIn(
            "명시적 요청이 없는 한 모든 질문과 응답에 한국어 사용", guidance
        )
        self.assertIn(
            "다른 언어로 작성된 메시지만으로 이 선호를 변경하지 않음", guidance
        )

        reduced = self.write_user_setup_answers(
            "reduced-user-setup",
            hosts=["codex"],
            wiki_enabled=False,
            skills_mode="individual",
            selected_skills=["user-setup", "prompt-refine"],
            usage_enabled=True,
            threshold=17,
        )
        # The old enabled flag cannot turn a stored v2 master switch back on.
        # This scenario explicitly turns the usage monitor on while reducing its Skills.
        reduced_values = read_yaml(reduced)
        reduced_values["schema_version"] = 3
        reduced_values["usage_monitor"] = read_yaml(
            user_root / ".hive/config/user-setup.yml"
        )["usage_monitor"]
        reduced_values["usage_monitor"]["monitor_enabled"] = True
        reduced_values["usage_monitor"]["preflight"]["threshold_enabled"] = True
        reduced_values["usage_monitor"]["threshold_remaining_percent"] = 17
        write_yaml(reduced, reduced_values)
        reapplied, reapplied_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(reduced),
            "--user-root",
            str(user_root),
            "--apply",
            environment=environment,
        )
        self.assertEqual(reapplied.returncode, 0, reapplied.stderr)
        self.assertEqual(reapplied_result["code"], "hive.user-setup-complete")
        self.assertFalse((user_root / ".hive/index/hive.sqlite3").exists())
        self.assertTrue((user_root / ".hive/knowledge/Wiki/index.md").is_file())
        self.assertTrue(
            (user_root / ".hive/marketplaces/codex/plugins/aigent-hive/skills/usage-monitor/SKILL.md").is_file()
        )
        self.assertFalse(
            (user_root / ".agents/skills/knowledge-recall/SKILL.md").exists()
        )
        self.assertFalse(
            (
                user_root
                / ".hive/marketplaces/codex/plugins/aigent-hive"
                / "skills/knowledge-recall/SKILL.md"
            ).exists()
        )
        installed_config = read_yaml(user_root / ".hive/config/user-setup.yml")
        self.assertEqual(
            installed_config["usage_monitor"]["threshold_remaining_percent"], 17
        )

        valid, valid_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(reduced),
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertEqual(valid.returncode, 0, valid.stderr)
        self.assertEqual(valid_result["code"], "hive.user-setup-valid")

        generic_directive = user_root / ".agents/directives/00-hive-user.md"
        generic_bytes = generic_directive.read_bytes()
        # OV170-325: a line the user added is kept content, not drift; a deleted file is drift.
        generic_directive.write_bytes(generic_bytes + b"\nlocal line\n")
        kept_generic, kept_generic_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(reduced),
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertEqual(kept_generic.returncode, 0, kept_generic.stderr)
        self.assertEqual(kept_generic_result["code"], "hive.user-setup-valid")
        generic_directive.unlink()
        invalid_generic, invalid_generic_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(reduced),
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertNotEqual(invalid_generic.returncode, 0)
        self.assertEqual(
            invalid_generic_result["code"], "hive.user-setup-conflict"
        )
        generic_directive.write_bytes(generic_bytes)

        host_skill = (
            user_root
            / ".hive/marketplaces/codex/plugins/aigent-hive"
            / "skills/prompt-refine/SKILL.md"
        )
        host_bytes = host_skill.read_bytes()
        host_skill.write_bytes(host_bytes + b"\nlocal tamper\n")
        invalid_host, invalid_host_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(reduced),
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertNotEqual(invalid_host.returncode, 0)
        self.assertEqual(
            invalid_host_result["code"],
            "hive.user-setup-verification-failed",
        )
        host_skill.write_bytes(host_bytes)

        final_valid, final_valid_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(reduced),
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertEqual(final_valid.returncode, 0, final_valid.stderr)
        self.assertEqual(final_valid_result["code"], "hive.user-setup-valid")

    def test_global_setup_preserves_all_host_guidance_markers(self) -> None:
        user_root = self.work_root / "user-multi-host"
        foreign = {
            ".codex/AGENTS.md": "Existing Codex root bytes\n",
            ".codex/AGENTS.override.md": "Existing Codex override bytes\n",
            ".claude/CLAUDE.md": "Existing Claude bytes\n",
            ".gemini/GEMINI.md": "Existing Antigravity bytes\n",
        }
        for relative, content in foreign.items():
            path = user_root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
        environment = {"HIVE_TEST_USER_ROOT": str(user_root)}
        for host in ("codex", "claude", "antigravity"):
            installed, result = self.invoke(
                "install",
                "--scope",
                "user",
                "--host",
                host,
                "--user-root",
                str(user_root),
                "--apply",
                environment=environment,
            )
            self.assertEqual(installed.returncode, 0, installed.stderr)
            self.assertEqual(result["code"], "hive.user-install-complete")

        answers = self.write_user_setup_answers(
            "multi-host-user-setup",
            hosts=["codex", "claude", "antigravity"],
            skills_mode="individual",
            selected_skills=["knowledge-capture"],
        )
        preview_before = snapshot_tree(user_root)
        preview, preview_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(answers),
            "--user-root",
            str(user_root),
            "--dry-run",
            environment=environment,
        )
        self.assertEqual(preview.returncode, 0, preview.stderr)
        self.assertEqual(snapshot_tree(user_root), preview_before)
        self.assertEqual(
            preview_result["data"]["resolved_skills"],
            ["knowledge-capture", "knowledge-recall", "user-setup"],
        )
        host_skill_paths = {
            "codex": ".hive/marketplaces/codex/plugins/aigent-hive/skills/"
            "knowledge-recall/SKILL.md",
            "claude": ".hive/marketplaces/claude/plugins/aigent-hive/skills/"
            "knowledge-recall/SKILL.md",
            "antigravity": ".hive/marketplaces/antigravity/plugins/aigent-hive/skills/"
            "knowledge-recall/SKILL.md",
        }
        for path in host_skill_paths.values():
            self.assertIn(
                path,
                preview_result["changed_paths"],
            )

        applied, applied_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(answers),
            "--user-root",
            str(user_root),
            "--apply",
            environment=environment,
        )
        self.assertEqual(applied.returncode, 0, applied.stderr)
        self.assertEqual(applied_result["code"], "hive.user-setup-complete")
        for relative, content in foreign.items():
            installed = (user_root / relative).read_text(encoding="utf-8")
            if relative == ".codex/AGENTS.md":
                self.assertEqual(installed, content)
            else:
                self.assertTrue(installed.startswith(content))
                self.assertEqual(
                    installed.count("<!-- AIGENT-HIVE:USER:START -->"), 1
                )
                self.assertEqual(
                    installed.count("<!-- AIGENT-HIVE:USER:END -->"), 1
                )

        valid, valid_result = self.invoke(
            "setup",
            "--scope",
            "user",
            "--answers",
            str(answers),
            "--user-root",
            str(user_root),
            "--validate",
            environment=environment,
        )
        self.assertEqual(valid.returncode, 0, valid.stderr)
        self.assertEqual(valid_result["code"], "hive.user-setup-valid")

    def test_project_setup_projects_portable_harness_for_every_host(self) -> None:
        for host in ("codex", "claude", "antigravity"):
            with self.subTest(host=host):
                target = self.setup_project(f"consumer-{host}", host=host)
                agents = (target / "AGENTS.md").read_text(encoding="utf-8")
                self.assertTrue(agents.startswith("# Foreign project rules\n"))
                self.assertIn("OMX bytes must survive exactly.", agents)
                self.assertEqual(
                    agents.count("<!-- AIGENT-HIVE:START -->"), 1
                )
                for directive in (
                    "00-project-harness.md",
                    "01-project-knowledge.md",
                    "02-project-upgrade.md",
                    "03-session-coordination.md",
                    "04-korean-language.md",
                ):
                    self.assertTrue(
                        (target / ".agents/directives" / directive).is_file()
                    )
                for skill in (
                    "prompt-refine",
                    "project-refresh",
                    "knowledge-manage",
                ):
                    self.assertTrue(
                        (target / ".agents/skills" / skill / "SKILL.md").is_file()
                    )
                self.assertIn(
                    ".hive/config/project-base.json", read_project_settings(target)
                )
                self.assertFalse(
                    (target / ".hive/config/project-base.json").exists()
                )
                self.assertFalse(
                    (target / ".hive/index/hive.sqlite3").exists()
                )
                self.assertIn(
                    "@AGENTS.md",
                    (target / "CLAUDE.md").read_text(encoding="utf-8"),
                )
                self.assertIn(
                    "@AGENTS.md",
                    (target / "GEMINI.md").read_text(encoding="utf-8"),
                )
                if host == "claude":
                    self.assertTrue(
                        (
                            target
                            / ".claude/skills/project-refresh/SKILL.md"
                        ).is_file()
                    )
                else:
                    self.assertFalse((target / ".claude/skills").exists())

    def test_consumer_session_reserves_exact_paths_and_releases_them(self) -> None:
        target = self.setup_project("session-consumer")
        process_id = str(os.getpid())
        begun, begun_result = self.invoke(
            "session",
            "begin",
            "--target",
            str(target),
            "--host",
            "codex",
            "--session-id",
            session_uuid("primary"),
            "--process-id",
            process_id,
            "--path",
            "src",
        )
        self.assertEqual(begun.returncode, 0, begun.stderr)
        self.assertEqual(begun_result["code"], "hive.session-begun")
        manifest = target / f".hive/runtime/active-sessions/codex-{session_uuid('primary')}.md"
        self.assertTrue(manifest.is_file())
        self.assertIn("src", manifest.read_text(encoding="utf-8"))

        blocked, blocked_result = self.invoke(
            "session",
            "begin",
            "--target",
            str(target),
            "--host",
            "claude",
            "--session-id",
            session_uuid("secondary"),
            "--process-id",
            process_id,
            "--path",
            "src/lib.rs",
        )
        self.assertEqual(blocked.returncode, 3, blocked.stderr)
        self.assertEqual(
            blocked_result["code"], "hive.session-coordination-blocked"
        )
        self.assertFalse(
            (target / f".hive/runtime/active-sessions/claude-{session_uuid('secondary')}.md").exists()
        )

        clear, clear_result = self.invoke(
            "session",
            "check",
            "--target",
            str(target),
            "--host",
            "claude",
            "--session-id",
            session_uuid("secondary"),
            "--process-id",
            process_id,
            "--path",
            "docs",
        )
        self.assertEqual(clear.returncode, 0, clear.stderr)
        self.assertEqual(clear_result["code"], "hive.session-clear")

        closed, closed_result = self.invoke(
            "session",
            "close",
            "--target",
            str(target),
            "--host",
            "codex",
            "--session-id",
            session_uuid("primary"),
        )
        self.assertEqual(closed.returncode, 0, closed.stderr)
        self.assertEqual(closed_result["code"], "hive.session-closed")
        self.assertFalse(manifest.exists())

        retry, retry_result = self.invoke(
            "session",
            "begin",
            "--target",
            str(target),
            "--host",
            "claude",
            "--session-id",
            session_uuid("secondary"),
            "--process-id",
            process_id,
            "--path",
            "src/lib.rs",
        )
        self.assertEqual(retry.returncode, 0, retry.stderr)
        self.assertEqual(retry_result["code"], "hive.session-begun")

        stale, stale_result = self.invoke(
            "session",
            "begin",
            "--target",
            str(target),
            "--host",
            "antigravity",
            "--session-id",
            session_uuid("interrupted"),
            "--process-id",
            "999999",
            "--path",
            "stale-work",
        )
        self.assertEqual(stale.returncode, 0, stale.stderr)
        self.assertEqual(stale_result["code"], "hive.session-begun")
        stale_manifest = (
            target / f".hive/runtime/active-sessions/antigravity-{session_uuid('interrupted')}.md"
        )
        self.assertTrue(stale_manifest.exists())
        recovered, recovered_result = self.invoke(
            "session",
            "recover",
            "--target",
            str(target),
        )
        self.assertEqual(recovered.returncode, 0, recovered.stderr)
        self.assertEqual(
            recovered_result["code"], "hive.session-recovered-stale-state"
        )
        self.assertFalse(stale_manifest.exists())

    def test_consumer_session_reserves_only_matching_host_owned_skill_paths(self) -> None:
        target = self.setup_project("session-host-owned-skills")
        process_id = str(os.getpid())
        for host, path in (
            ("codex", ".agents/skills/inspect/SKILL.md"),
            ("antigravity", ".agents/skills/inspect/SKILL.md"),
            ("claude", ".claude/skills/inspect/SKILL.md"),
        ):
            with self.subTest(host=host):
                begun, result = self.invoke(
                    "session", "begin", "--target", str(target), "--host", host,
                    "--session-id", session_uuid(f"{host}-skill"), "--process-id", process_id,
                    "--path", path,
                )
                self.assertEqual(begun.returncode, 0, begun.stderr)
                self.assertEqual(result["code"], "hive.session-begun")
                closed, _ = self.invoke(
                    "session", "close", "--target", str(target), "--host", host,
                    "--session-id", session_uuid(f"{host}-skill"),
                )
                self.assertEqual(closed.returncode, 0, closed.stderr)
        before = snapshot_tree(target)
        rejected, result = self.invoke(
            "session", "begin", "--target", str(target), "--host", "claude",
            "--session-id", session_uuid("wrong-host"), "--process-id", process_id,
            "--path", ".agents/skills/inspect/SKILL.md",
        )
        self.assertEqual(rejected.returncode, 2, rejected.stderr)
        self.assertEqual(result["code"], "hive.session-host-owned-namespace")
        self.assertEqual(snapshot_tree(target), before)

    def test_shared_directive_reservations_preserve_files_and_reject_foreign_paths(self) -> None:
        target = self.setup_project("directive-reservations")
        rule = target / ".agents/directives/05-team.md"
        rule.write_bytes(b"# User-owned team rule\r\n")
        paths = [".agents/directives/00-project-harness.md", ".agents/directives/05-team.md"]
        before_files = {path: (target / path).read_bytes() for path in paths}
        for host in ("codex", "claude", "antigravity"):
            identity = ["--target", str(target), "--host", host, "--session-id", session_uuid("directive-owner")]
            reservations = ["--process-id", str(os.getpid())]
            for path in paths:
                reservations.extend(["--path", path])
            process, result = self.invoke("session", "begin", *identity, *reservations)
            self.assertEqual(process.returncode, 0, result)
            try:
                process, result = self.invoke("session", "check", *identity, *reservations)
                self.assertEqual(process.returncode, 0, result)
                snapshot = snapshot_tree(target)
                process, result = self.invoke(
                    "session", "begin", "--target", str(target), "--host", "codex",
                    "--session-id", session_uuid("conflicting-directive"), "--process-id", str(os.getpid()),
                    "--path", paths[0],
                )
                self.assertEqual(process.returncode, 3, result)
                self.assertEqual(snapshot_tree(target), snapshot)
                self.assertEqual({path: (target / path).read_bytes() for path in paths}, before_files)
            finally:
                process, result = self.invoke("session", "close", *identity)
                self.assertEqual(process.returncode, 0, result)
        original = snapshot_tree(target)
        for path in (".agents/directives", ".agents/config.toml", ".claude/directives/rule.md", ".agents/directives/../config.md"):
            process, result = self.invoke(
                "session", "begin", "--target", str(target), "--host", "codex",
                "--session-id", session_uuid("invalid-directive"), "--process-id", str(os.getpid()), "--path", path,
            )
            self.assertNotEqual(process.returncode, 0, result)
            self.assertEqual(snapshot_tree(target), original)

    def test_upgrade_preserves_local_skill_and_recovers_injected_failure(self) -> None:
        target = self.setup_project("upgrade-consumer")
        skill = target / ".agents/skills/quick-answer/SKILL.md"
        user_suffix = b"\n<!-- user-local-preference -->\n"
        skill.write_bytes(skill.read_bytes() + user_suffix)
        generated_config = target / ".hive/config/harness.toml"
        generated_config.write_text(
            generated_config.read_text(encoding="utf-8")
            + 'unowned_override = "must be replaced"\n',
            encoding="utf-8",
        )

        scanned, scan_result = self.invoke(
            "project",
            "upgrade",
            "--target",
            str(target),
            "--scan",
        )
        self.assertEqual(scanned.returncode, 0, scanned.stderr)
        self.assertEqual(scan_result["code"], "hive.project-upgrade-available")
        reports = {
            report["path"]: report for report in scan_result["data"]["reports"]
        }
        self.assertEqual(
            reports[".agents/skills/quick-answer/SKILL.md"]["disposition"],
            "local-preserved",
        )
        self.assertTrue(
            reports[".agents/skills/quick-answer/SKILL.md"]["local_priority"]
        )

        active_before = {
            path: value
            for path, value in snapshot_tree(target).items()
            if not path.startswith((".hive/backups", ".hive/runtime"))
        }
        failed, failed_result = self.invoke(
            "project",
            "upgrade",
            "--target",
            str(target),
            "--apply",
            environment={"HIVE_PROJECT_UPGRADE_FAIL_AFTER": "1"},
        )
        self.assertEqual(failed.returncode, 10, failed.stderr)
        self.assertEqual(failed_result["code"], "hive.internal-error")
        active_after = {
            path: value
            for path, value in snapshot_tree(target).items()
            if not path.startswith((".hive/backups", ".hive/runtime"))
        }
        self.assertEqual(active_after, active_before)
        self.assertFalse(
            (target / ".hive/runtime/project-upgrade-journal.json").exists()
        )

        applied, applied_result = self.invoke(
            "project",
            "upgrade",
            "--target",
            str(target),
            "--apply",
        )
        self.assertEqual(applied.returncode, 0, applied.stderr)
        self.assertEqual(
            applied_result["code"], "hive.project-upgrade-complete"
        )
        self.assertTrue(skill.read_bytes().endswith(user_suffix))
        self.assertNotIn(
            "unowned_override",
            generated_config.read_text(encoding="utf-8"),
        )
        self.assertNotIn(b"<<<<<<<", skill.read_bytes())
        overrides = read_project_json(target, ".hive/config/project-overrides.json")
        self.assertEqual(
            [entry["path"] for entry in overrides["files"]],
            [".agents/skills/quick-answer/SKILL.md"],
        )

        setup_valid, setup_valid_result = self.invoke_setup(
            target,
            mode="--validate",
            capabilities="capabilities-codex-omx.json",
        )
        self.assertEqual(setup_valid.returncode, 0, setup_valid.stderr)
        self.assertEqual(setup_valid_result["code"], "hive.setup-valid")

        valid, valid_result = self.invoke(
            "project",
            "upgrade",
            "--target",
            str(target),
            "--validate",
        )
        self.assertEqual(valid.returncode, 0, valid.stderr)
        self.assertEqual(valid_result["code"], "hive.project-upgrade-current")

        # 0.17.0 keeps the override ledger in project.lock: forge it there.
        lock = target / ".hive/project.lock"
        digest = overrides["files"][0]["local_digest"].removeprefix("sha256:")
        lock_text = lock.read_text(encoding="utf-8")
        self.assertEqual(lock_text.count(digest), 1)
        lock.write_text(lock_text.replace(digest, "0" * 64), encoding="utf-8")
        forged, forged_result = self.invoke_setup(
            target,
            mode="--validate",
            capabilities="capabilities-codex-omx.json",
        )
        self.assertNotEqual(forged.returncode, 0, forged.stderr)
        self.assertEqual(forged_result["status"], "verification-failed")
        self.assertIn("override ledger digest is invalid", forged_result["message"])

    def test_missing_or_tampered_base_and_source_root_fail_without_mutation(self) -> None:
        for case in ("missing", "tampered"):
            with self.subTest(case=case):
                target = self.setup_project(f"base-{case}")
                skill = target / ".agents/skills/quick-answer/SKILL.md"
                skill.write_text(
                    skill.read_text(encoding="utf-8") + "\nUser change.\n",
                    encoding="utf-8",
                )
                # 0.17.0 keeps the base ledger in project.lock: remove or forge it there.
                base = ".hive/config/project-base.json"
                self.assertFalse((target / base).exists())
                if case == "missing":
                    delete_project_setting(target, base)
                else:
                    payload = read_project_json(target, base)
                    payload["files"][0]["content"] += "tampered"
                    write_project_setting(
                        target,
                        base,
                        json.dumps(payload, separators=(",", ":"), sort_keys=True)
                        + "\n",
                    )
                before = snapshot_tree(target)
                process, result = self.invoke(
                    "project",
                    "upgrade",
                    "--target",
                    str(target),
                    "--scan",
                )
                self.assertNotEqual(process.returncode, 0, process.stderr)
                self.assertIn(result["status"], {"conflict", "verification-failed"})
                self.assertEqual(snapshot_tree(target), before)

        protected_source = [
            REPOSITORY_ROOT / "hive-source.json",
            REPOSITORY_ROOT / "AGENTS.md",
            REPOSITORY_ROOT / ".agents/directives/01-behavior.md",
        ]
        before_source = {
            path: path.read_bytes() for path in protected_source
        }
        process, result = self.invoke(
            "project",
            "upgrade",
            "--target",
            str(REPOSITORY_ROOT),
            "--scan",
        )
        self.assertNotEqual(process.returncode, 0, process.stderr)
        self.assertIn(result["status"], {"blocked", "error"})
        self.assertEqual(
            {path: path.read_bytes() for path in protected_source},
            before_source,
        )

    def test_setup_validate_rejects_formatter_broken_role_profile(self) -> None:
        target = self.setup_project("formatter-broken-role")
        role = target / ".hive/team/roles/reviewer.md"
        role.write_text(
            role.read_text(encoding="utf-8").replace("\n---\n", ",\n---\n", 1),
            encoding="utf-8",
        )

        invalid, invalid_result = self.invoke_setup(
            target,
            mode="--validate",
            capabilities="capabilities-codex-omx.json",
        )
        self.assertNotEqual(invalid.returncode, 0, invalid.stderr)
        self.assertEqual(invalid_result["status"], "verification-failed")
        self.assertIn("role profile is invalid", invalid_result["message"])
        self.assertIn("restore valid JSON formatting", invalid_result["message"])

    def test_setup_owns_only_its_prettierignore_marker(self) -> None:
        target = self.work_root / "formatter-ignore"
        target.mkdir()
        ignore = target / ".prettierignore"
        ignore.write_text("dist/\n# user rule\n", encoding="utf-8")

        applied, applied_result = self.invoke_setup(
            target,
            capabilities="capabilities-codex-omx.json",
        )
        self.assertEqual(applied.returncode, 0, applied.stderr)
        self.assertEqual(applied_result["code"], "hive.setup-complete")
        rendered = ignore.read_text(encoding="utf-8")
        self.assertTrue(rendered.startswith("dist/\n# user rule\n"))
        self.assertIn("# AIGENT-HIVE:FORMAT:START", rendered)
        self.assertIn(".hive/team/roles/", rendered)

        ignore.write_text(rendered + "coverage/\n", encoding="utf-8")
        valid, valid_result = self.invoke_setup(
            target,
            mode="--validate",
            capabilities="capabilities-codex-omx.json",
        )
        self.assertEqual(valid.returncode, 0, valid.stderr)
        self.assertEqual(valid_result["code"], "hive.setup-valid")

        ignore.write_text(
            ignore.read_text(encoding="utf-8").replace(
                ".hive/team/roles/", "# formatter override", 1
            ),
            encoding="utf-8",
        )
        altered, altered_result = self.invoke_setup(
            target,
            mode="--validate",
            capabilities="capabilities-codex-omx.json",
        )
        self.assertNotEqual(altered.returncode, 0, altered.stderr)
        self.assertEqual(altered_result["status"], "verification-failed")
        self.assertIn(".prettierignore", altered_result["message"])
