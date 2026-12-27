"""Small setup inputs and results use the real CLI in disposable profiles."""
import json
import os
import re
import subprocess

from jsonschema import Draft202012Validator
from tests.conformance.support.harness import (
    ACTION_RESULT_SCHEMA, FIXTURE_ROOT, REPOSITORY_ROOT, Phase1CliTestCase, old_project_layout, read_yaml, snapshot_tree,
    write_yaml,
)

HANGUL = re.compile("[가-힣]")


class SetupSummaryConformance(Phase1CliTestCase):
    def assert_fixed_choices(self, actual, expected):
        for key, value in expected.items():
            if isinstance(value, dict):
                self.assert_fixed_choices(actual[key], value)
            else:
                self.assertEqual(actual[key], value, key)

    def assert_notice_counts(self, result, count):
        """The notice names the changed files the result counts (OV170-383)."""
        self.assertGreater(count, 0)
        for key in ("notice", "notice_markdown", "notice_alert_markdown"):
            self.assertRegex(result[key], rf"(변경|changed) {count}, ", key)
            self.assertNotRegex(result[key], "바뀐 파일 없음|no file changes", key)

    def test_a_summary_notice_counts_the_same_changed_files_as_the_full_result(self):
        config = self.setup_user_root / ".hive/config/user-setup.yml"
        for language in ("ko", "en"):
            settings = read_yaml(config)
            settings["interface_language"] = language
            write_yaml(config, settings)
            for host in ("claude", "codex", "antigravity"):
                with self.subTest(language=language, host=host):
                    notices = []
                    for flags in ((), ("--summary",)):
                        target = self.work_root / f"{language}-{host}-{len(flags)}"
                        target.mkdir()
                        patch = self.work_root / "notice.json"
                        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
                            "answers": {"setup_mode": "expedited", "project_name": "notice",
                                "project_kind": "general", "primary_host": host}}), encoding="utf-8")
                        process, result = self.run_reported_command("--target", target, "--user-root",
                            self.setup_user_root, "--answers", patch, "--input-channel", "agent",
                            "--apply", *flags)
                        self.assertEqual(process.returncode, 0, process.stdout)
                        count = result["data"]["changed_path_count"] if flags else len(result["changed_paths"])
                        self.assert_notice_counts(result, count)
                        notices.append(result["notice"])
                    self.assertEqual(notices[0], notices[1])

    def test_project_results_from_an_answers_file_speak_the_saved_language(self):
        """OV170-405: completion, validation and its failure follow the interface language."""
        config = self.setup_user_root / ".hive/config/user-setup.yml"
        for language, texts in (
            ("ko", ("프로젝트 설정 미리 보기 완료", "프로젝트 설정 적용 완료", "설치된 프로젝트 설정에 문제가 없음",
                    "설정의 완료를 확인하지 못했습니다")),
            ("en", ("setup dry run completed", "consumer harness setup completed", "installed consumer harness is valid",
                    "")),
        ):
            settings = read_yaml(config)
            settings["interface_language"] = language
            write_yaml(config, settings)
            target = self.work_root / f"spoken-{language}"
            target.mkdir()
            patch = self.work_root / f"spoken-{language}.json"
            patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
                "answers": {"setup_mode": "expedited", "project_name": "spoken",
                    "project_kind": "general", "primary_host": "claude"}}), encoding="utf-8")
            base = ("--target", target, "--user-root", self.setup_user_root, "--answers", patch,
                    "--input-channel", "agent")
            for mode, text in zip(("--dry-run", "--apply", "--validate"), texts):
                with self.subTest(language=language, mode=mode):
                    process, result = self.run_reported_command(*base, mode)
                    self.assertEqual(process.returncode, 0, process.stdout)
                    self.assertTrue(result["message"].startswith(text), result["message"])
            with self.subTest(language=language, mode="--summary"):
                _, summary = self.run_reported_command(*base, "--validate", "--summary")
                self.assertEqual(bool(HANGUL.search(summary["data"]["details"])), language == "ko")
            (target / "AGENTS.md").unlink()
            with self.subTest(language=language, mode="failed validation"):
                process, result = self.run_reported_command(*base, "--validate")
                self.assertNotEqual(process.returncode, 0, process.stdout)
                self.assertEqual(result["code"], "hive.setup-verification-failed")
                self.assertTrue(result["message"].startswith(texts[3]), result["message"])
                self.assertEqual(bool(HANGUL.search(result["message"])), language == "ko", result["message"])
                if language == "ko":
                    self.assertTrue(result["data"]["diagnostic"]["original_message"])

    def test_recorded_model_project_choices_remain_a_real_cli_regression_gate(self):
        choices = json.loads((REPOSITORY_ROOT / "tests/fixtures/interactive-cli/model-fixed-choices.json").read_text(encoding="utf-8"))["project-quick"]
        config = self.setup_user_root / ".hive/config/user-setup.yml"
        global_settings = read_yaml(config)
        global_settings["usage_monitor"].update(enabled=False, codexbar_fallback_enabled=False)
        write_yaml(config, global_settings)
        global_before = config.read_bytes()
        target = self.work_root / "recorded-project"
        target.mkdir()
        originals = {"README.txt": b"Synthetic user note. Preserve exactly.\n",
                     "AGENTS.md": b"Synthetic user instruction. Preserve exactly.\r\n",
                     ".gitignore": b"user-cache/\r\n"}
        for name, content in originals.items():
            (target / name).write_bytes(content)
        before = snapshot_tree(target)
        status = self.setup_result("--target", target, "--show", "--summary", limit=4096)
        document = status["data"]["answer_patch_template"]
        document["answers"] = choices
        patch = self.work_root / "recorded-project.json"
        patch.write_text(json.dumps(document), encoding="utf-8")
        preview, _ = self.invoke_setup(target, answers=patch, mode="--dry-run", extra_arguments=("--input-channel", "agent"))
        self.assertEqual(preview.returncode, 0, preview.stdout)
        self.assertEqual(snapshot_tree(target), before)
        applied, result = self.invoke_setup(target, answers=patch, extra_arguments=("--input-channel", "agent", "--summary"))
        self.assertEqual(applied.returncode, 0, applied.stdout)
        self.assertTrue(result["data"]["completion_verified"])
        self.assertLessEqual(len(applied.stdout.encode("utf-8")), 8192)
        stored = read_yaml(target / ".hive/setup-answers.yml")
        self.assert_fixed_choices(stored, choices)
        self.assertEqual(stored["preference_decisions"]["/project_name"]["input_channel"], "agent")
        self.assertIsNone(stored["preference_decisions"]["/project_name"]["decided_at"])
        self.assertEqual(config.read_bytes(), global_before)
        for name, content in originals.items():
            self.assertIn(content, (target / name).read_bytes(), name)
        after = snapshot_tree(target)
        self.setup_result("--target", target, "--show", "--summary", limit=4096)
        checked, valid = self.invoke_setup(target, answers=patch, mode="--validate", extra_arguments=("--summary",))
        self.assertEqual(checked.returncode, 0, checked.stdout)
        self.assertEqual(valid["code"], "hive.setup-valid")
        self.assertEqual(snapshot_tree(target), after)
        self.assertEqual(config.read_bytes(), global_before)

    def test_recorded_model_user_choices_remain_a_real_cli_regression_gate(self):
        from tests.conformance.integration.test_project_lifecycle import ProjectLifecycleConformance
        choices = json.loads((REPOSITORY_ROOT / "tests/fixtures/interactive-cli/model-fixed-choices.json").read_text(encoding="utf-8"))["user-quick"]
        root = self.work_root / "recorded-user"
        root.mkdir()
        note = root / "README.txt"
        note.write_bytes(b"Synthetic user note. Preserve exactly.\r\n")
        fake = ProjectLifecycleConformance()
        fake.work_root = self.work_root
        fake.fake_bin = self.work_root / "recorded-host"
        fake.fake_bin.mkdir()
        fake.host_log = self.work_root / "recorded-host.jsonl"
        fake._write_fake_host("codex")
        environment = {**os.environ, "PATH": str(fake.fake_bin),
                       "HIVE_TEST_HOST_LOG": str(fake.host_log), "HIVE_TEST_USER_ROOT": str(root)}

        def invoke(*flags, limit=8192):
            process = subprocess.run([str(self.hive_binary), "setup", "--scope", "user", "--user-root", str(root),
                *map(str, flags), "--output", "json"], input="", capture_output=True, text=True,
                encoding="utf-8", timeout=45, env=environment)
            self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
            self.assertLessEqual(len(process.stdout.encode("utf-8")), limit)
            return json.loads(process.stdout)

        status = invoke("--show", "--summary", limit=4096)
        document = status["data"]["answer_patch_template"]
        document["answers"] = choices
        patch = self.work_root / "recorded-user.json"
        patch.write_text(json.dumps(document), encoding="utf-8")
        before = snapshot_tree(root)
        invoke("--answers", patch, "--input-channel", "agent", "--dry-run", limit=65536)
        self.assertEqual(snapshot_tree(root), before)
        result = invoke("--answers", patch, "--input-channel", "agent", "--apply", "--summary")
        self.assert_notice_counts(result, result["data"]["changed_path_count"])
        self.assertTrue(result["data"]["completion_verified"])
        config = root / ".hive/config/user-setup.yml"
        stored = read_yaml(config)
        self.assert_fixed_choices(stored, choices)
        self.assertEqual(stored["preference_decisions"]["/interface_language"]["input_channel"], "agent")
        self.assertIsNone(stored["preference_decisions"]["/interface_language"]["decided_at"])
        after = snapshot_tree(root)
        invoke("--show", "--summary", limit=4096)
        checked = invoke("--answers", patch, "--input-channel", "agent", "--validate", "--summary")
        for spoken in (result, checked):  # OV170-405: the answers choose the language.
            korean = choices["interface_language"] == "ko"
            self.assertEqual(bool(HANGUL.search(spoken["message"])), korean, spoken["message"])
            self.assertEqual(bool(HANGUL.search(spoken["data"]["details"])), korean)
        self.assertEqual(snapshot_tree(root), after)
        self.assertEqual(note.read_bytes(), b"Synthetic user note. Preserve exactly.\r\n")

    def test_one_unusable_host_is_isolated_while_the_other_host_completes(self):
        """OV170-068: a host failure stays with that host; the rest of the setup completes."""
        from tests.conformance.integration.test_project_lifecycle import ProjectLifecycleConformance
        choices = json.loads((REPOSITORY_ROOT / "tests/fixtures/interactive-cli/model-fixed-choices.json").read_text(encoding="utf-8"))["user-quick"]
        choices = {**choices, "selected_hosts": ["codex", "claude"]}
        root = self.work_root / "isolated-user"
        root.mkdir()
        fake = ProjectLifecycleConformance()
        fake.work_root = self.work_root
        fake.fake_bin = self.work_root / "isolated-host"
        fake.fake_bin.mkdir()
        fake.host_log = self.work_root / "isolated-host.jsonl"
        fake._write_fake_host("codex")  # Claude is deliberately absent from PATH.
        environment = {**os.environ, "PATH": str(fake.fake_bin),
                       "HIVE_TEST_HOST_LOG": str(fake.host_log), "HIVE_TEST_USER_ROOT": str(root)}

        def invoke(*flags):
            process = subprocess.run([str(self.hive_binary), "setup", "--scope", "user", "--user-root", str(root),
                *map(str, flags), "--output", "json"], input="", capture_output=True, text=True,
                encoding="utf-8", timeout=45, env=environment)
            self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
            return json.loads(process.stdout)

        document = invoke("--show", "--summary")["data"]["answer_patch_template"]
        document["answers"] = choices
        patch = self.work_root / "isolated-user.json"
        patch.write_text(json.dumps(document), encoding="utf-8")
        result = invoke("--answers", patch, "--input-channel", "agent", "--apply", "--summary")
        self.assertTrue(result["data"]["completion_verified"], result)
        self.assertEqual(result["data"]["unverified_hosts"], ["claude"])
        self.assertIn("claude", result["data"]["unverified_reasons"])
        self.assertNotIn(str(root), json.dumps(result["data"]["unverified_reasons"]))
        self.assertEqual(result["message"].count("미확인으로 남은 앱"), 1, result["message"])
        self.assertTrue((root / ".hive/install/codex.json").is_file())
        self.assertFalse((root / ".hive/install/claude.json").exists())
        self.assertEqual(read_yaml(root / ".hive/config/user-setup.yml")["selected_hosts"], ["codex", "claude"])

    def test_a_host_whose_recovery_fails_stays_open_while_the_other_host_completes(self):
        """OV170-085: an unrecoverable open transaction stays with its host instead of undoing the rest."""
        from tests.conformance.integration.test_project_lifecycle import ProjectLifecycleConformance
        choices = json.loads((REPOSITORY_ROOT / "tests/fixtures/interactive-cli/model-fixed-choices.json").read_text(encoding="utf-8"))["user-quick"]
        choices = {**choices, "selected_hosts": ["codex", "claude"]}
        root = self.work_root / "open-transaction-user"
        root.mkdir()
        journal = root / ".hive/install-transactions/claude.json"
        journal.parent.mkdir(parents=True)
        journal.write_text(json.dumps({"schema_version": 1, "host": "claude",
            "plan_digest": "sha256:" + "0" * 64,
            "backup": ".hive/backups/user-install/claude/missing"}, indent=2) + "\n", encoding="utf-8")
        journal_bytes = journal.read_bytes()
        fake = ProjectLifecycleConformance()
        fake.work_root = self.work_root
        fake.fake_bin = self.work_root / "open-transaction-host"
        fake.fake_bin.mkdir()
        fake.host_log = self.work_root / "open-transaction-host.jsonl"
        fake._write_fake_host("codex")  # Claude is absent, so its recovery cannot finish.
        environment = {**os.environ, "PATH": str(fake.fake_bin),
                       "HIVE_TEST_HOST_LOG": str(fake.host_log), "HIVE_TEST_USER_ROOT": str(root)}

        def invoke(*flags):
            process = subprocess.run([str(self.hive_binary), "setup", "--scope", "user", "--user-root", str(root),
                *map(str, flags), "--output", "json"], input="", capture_output=True, text=True,
                encoding="utf-8", timeout=45, env=environment)
            self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
            return json.loads(process.stdout)

        document = invoke("--show", "--summary")["data"]["answer_patch_template"]
        document["answers"] = choices
        patch = self.work_root / "open-transaction-user.json"
        patch.write_text(json.dumps(document), encoding="utf-8")
        invoke("--answers", patch, "--input-channel", "agent", "--dry-run")
        result = invoke("--answers", patch, "--input-channel", "agent", "--apply", "--summary")
        self.assertTrue(result["data"]["completion_verified"], result)
        self.assertEqual(result["data"]["unverified_hosts"], ["claude"])
        self.assertNotIn(str(root), json.dumps(result["data"]["unverified_reasons"]))
        self.assertTrue((root / ".hive/install/codex.json").is_file())
        self.assertEqual(journal.read_bytes(), journal_bytes)

    def test_a_completed_user_setup_clears_this_versions_unfinished_update_notice(self):
        """#407 defect 16: `hive setup --scope user` that completes ends the unfinished-update notice."""
        from tests.conformance.integration.test_project_lifecycle import ProjectLifecycleConformance
        choices = json.loads((REPOSITORY_ROOT / "tests/fixtures/interactive-cli/model-fixed-choices.json").read_text(encoding="utf-8"))["user-quick"]
        choices = {**choices, "selected_hosts": ["codex"]}
        root = self.work_root / "unfinished-notice-user"
        root.mkdir()
        version = next(line.split('"')[1] for line in (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines()
                       if line.startswith("version = "))
        marker = root / ".hive/install/update-unfinished.json"
        marker.parent.mkdir(parents=True)
        marker.write_text(json.dumps({"schema_version": 1, "target_version": version, "stage": "user-settings",
            "code": "hive.update-input-pending", "status": "needs-input", "guidance": "resume"}), encoding="utf-8")
        fake = ProjectLifecycleConformance()
        fake.work_root = self.work_root
        fake.fake_bin = self.work_root / "unfinished-notice-host"
        fake.fake_bin.mkdir()
        fake.host_log = self.work_root / "unfinished-notice-host.jsonl"
        fake._write_fake_host("codex")
        environment = {**os.environ, "PATH": str(fake.fake_bin),
                       "HIVE_TEST_HOST_LOG": str(fake.host_log), "HIVE_TEST_USER_ROOT": str(root)}

        def invoke(*flags):
            process = subprocess.run([str(self.hive_binary), "setup", "--scope", "user", "--user-root", str(root),
                *map(str, flags), "--output", "json"], input="", capture_output=True, text=True,
                encoding="utf-8", timeout=45, env=environment)
            self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
            return json.loads(process.stdout)

        document = invoke("--show", "--summary")["data"]["answer_patch_template"]
        document["answers"] = choices
        patch = self.work_root / "unfinished-notice-user.json"
        patch.write_text(json.dumps(document), encoding="utf-8")
        invoke("--answers", patch, "--input-channel", "agent", "--dry-run")
        self.assertTrue(marker.is_file(), "a dry run keeps the notice")
        result = invoke("--answers", patch, "--input-channel", "agent", "--apply", "--summary")
        self.assertTrue(result["data"]["completion_verified"], result)
        self.assertFalse(marker.exists(), "the completed setup must end the unfinished-update notice")

    def test_minimal_new_project_patch_applies_shared_defaults_without_invented_choices(self):
        config = self.setup_user_root / ".hive/config/user-setup.yml"
        global_settings = read_yaml(config)
        global_settings["usage_monitor"]["threshold_remaining_percent"] = 37
        write_yaml(config, global_settings)
        global_before = config.read_bytes()
        for channel in ("agent", "answers-file"):
            with self.subTest(channel=channel):
                target = self.work_root / channel
                target.mkdir()
                (target / "AGENTS.md").write_bytes(b"User instructions.\r\n")
                (target / ".env").write_bytes(b"SYNTHETIC_VALUE=fixture\n")
                before = snapshot_tree(target)
                patch = self.work_root / (channel + ".json")
                patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
                    "answers": {"setup_mode": "expedited", "project_name": "luna-quick",
                        "project_kind": "general", "primary_host": "codex"}}), encoding="utf-8")
                flags = ("--input-channel", channel)
                preview, _ = self.invoke_setup(target, answers=patch, mode="--dry-run", extra_arguments=flags)
                self.assertEqual(preview.returncode, 0, preview.stdout)
                self.assertEqual(snapshot_tree(target), before)
                applied, result = self.invoke_setup(target, answers=patch, extra_arguments=(*flags, "--summary"))
                self.assertEqual(applied.returncode, 0, applied.stdout)
                self.assertTrue(result["data"]["completion_verified"])
                settings = target / ".hive/setup-answers.yml"
                values = read_yaml(settings)
                self.assertEqual(values["usage_stop_remaining_percent"], 37)
                self.assertEqual(values["elevated_judge_quorum"], "2/3")
                self.assertEqual(values["critical_judge_quorum"], "3/3+human")
                for key in ("persistent_roles", "knowledge_include_paths", "approved_fallback_hooks",
                            "root_knowledge_promotion_categories", "approved_optional_skills"):
                    self.assertEqual(values[key], [], key)
                self.assertIn("**/.env.*", values["knowledge_exclude_paths"])
                self.assertIn("**/secrets/**", values["knowledge_exclude_paths"])
                records = values["preference_decisions"]
                self.assertEqual(records["/usage_stop_remaining_percent"]["origin"], "inherited")
                self.assertEqual(records["/elevated_judge_quorum"]["origin"], "default")
                self.assertEqual(records["/project_name"]["origin"],
                    "external-change" if channel == "agent" else "explicit")
                self.assertEqual(records["/project_name"]["input_channel"], channel)
                if channel == "agent":
                    self.assertIsNone(records["/project_name"]["decided_at"])
                else:
                    self.assertIsInstance(records["/project_name"]["decided_at"], int)
                self.assertIn(b"User instructions.\r\n", (target / "AGENTS.md").read_bytes())
                self.assertEqual((target / ".env").read_bytes(), b"SYNTHETIC_VALUE=fixture\n")
                saved = settings.read_bytes()
                for mode in ("--validate", "--apply"):
                    process, _ = self.invoke_setup(target, answers=patch, mode=mode, extra_arguments=flags)
                    self.assertEqual(process.returncode, 0, process.stdout)
                    self.assertEqual(settings.read_bytes(), saved)
                self.assertEqual(config.read_bytes(), global_before)

    def test_minimal_new_project_patch_resumes_without_answer_file_after_interruption(self):
        target = self.work_root / "interrupted"
        target.mkdir()
        note = target / "README.txt"
        note.write_bytes(b"Preserve this user file.\n")
        patch = self.work_root / "minimal.json"
        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
            "answers": {"setup_mode": "expedited", "project_name": "luna-quick",
                "project_kind": "general", "primary_host": "codex"}}), encoding="utf-8")
        interrupted = subprocess.run(
            [str(self.hive_binary), "setup", "--target", str(target), "--user-root",
             str(self.setup_user_root), "--answers", str(patch), "--capabilities",
             str(FIXTURE_ROOT / "capabilities-codex-host-native.json"), "--input-channel", "agent",
             "--apply", "--output", "json"], capture_output=True, text=True, timeout=30,
            env={**os.environ, "HIVE_PROJECT_SETUP_INTERRUPT_AFTER": "2"},
        )
        self.assertEqual(interrupted.returncode, 87, interrupted.stderr)
        progress_files = list((self.setup_user_root / ".hive/config/setup-progress/projects").glob("*.yml"))
        self.assertEqual(len(progress_files), 1)
        pending = read_yaml(progress_files[0])
        patch.unlink()
        resumed = self.setup_result("--target", target, "--resume", "--non-interactive", "--summary")
        self.assert_notice_counts(resumed, resumed["data"]["changed_path_count"])
        self.assertTrue(resumed["data"]["completion_verified"])
        final = read_yaml(progress_files[0])
        self.assertEqual(final["operation_id"], pending["operation_id"])
        self.assertEqual(final["phase"], "complete")
        values = read_yaml(target / ".hive/setup-answers.yml")
        self.assertEqual(values["project_name"], "luna-quick")
        self.assertEqual(values["persistent_roles"], [])
        self.assertEqual(values["approved_fallback_hooks"], [])
        self.assertIsNone(values["preference_decisions"]["/project_name"]["decided_at"])
        self.assertEqual(note.read_bytes(), b"Preserve this user file.\n")

    def test_agent_applies_status_proposal_without_a_capability_file(self):
        target = self.work_root / "agent-driven"
        target.mkdir()
        (target / "README.md").write_bytes(b"# Synthetic notes\n")
        status = self.setup_result("--target", target, "--show", "--summary", limit=4096)
        agent = status["data"]["agent_setup"]
        self.assertEqual(agent["required_answers"],
            ["setup_mode", "project_name", "project_kind", "primary_host"])
        self.assertEqual(agent["project_state"], "existing")
        self.assertTrue(agent["requires_user_confirmation"])
        self.assertEqual(agent["detected_defaults"]["project_name"], "agent-driven")
        self.assertIn("--input-channel agent --apply", status["next_action"])
        self.assertNotIn("--capabilities", status["next_action"])
        document = status["data"]["answer_patch_template"]
        # The agent confirmed these values after its scan; the CLI defaults are only a start.
        document["answers"] = agent["detected_defaults"]
        patch = self.work_root / "agent-driven.json"
        patch.write_text(json.dumps(document), encoding="utf-8")
        process = subprocess.run(
            [str(self.hive_binary), "setup", "--target", str(target), "--user-root",
             str(self.setup_user_root), "--answers", str(patch), "--input-channel", "agent",
             "--apply", "--summary", "--output", "json"], input="", capture_output=True, text=True,
            encoding="utf-8", timeout=60, env={**os.environ, "PATH": str(self.work_root / "no-external-tools")},
        )
        self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
        completion = json.loads(process.stdout)["data"]
        self.assertTrue(completion["completion_verified"])
        self.assertEqual(completion["capabilities"],
            {"source": "saved-or-detected-by-cli", "execution_capabilities_verified": False})
        matrix = read_yaml(target / ".hive/config/capability-resolution.yml")
        self.assertEqual(matrix["host"], agent["detected_defaults"]["primary_host"])
        self.assertEqual(matrix["resolved_owner"], "host-native")
        self.assertEqual(set(matrix["capabilities"].values()), {"unverified"})
        values = read_yaml(target / ".hive/setup-answers.yml")
        self.assertEqual(values["preference_decisions"]["/project_name"]["input_channel"], "agent")
        self.assertEqual(values["approved_fallback_hooks"], [])
        final = self.setup_result("--target", target, "--show", "--summary", limit=4096)
        self.assertTrue(final["data"]["configured"])
        self.assertNotIn("agent_setup", final["data"])

    def run_reported_command(self, *flags):
        process = subprocess.run(
            [str(self.hive_binary), "setup", *map(str, flags), "--output", "json"],
            input="", capture_output=True, text=True, encoding="utf-8", timeout=60,
            env={**os.environ, "PATH": str(self.work_root / "no-external-tools")},
        )
        result = json.loads(process.stdout)
        Draft202012Validator(ACTION_RESULT_SCHEMA).validate(result)
        return process, result

    def test_reported_agent_command_previews_applies_and_validates_without_capabilities(self):
        # OV153-011 A1: the exact command from the 0.15.2 report, on a new empty project.
        target = self.work_root / "reported-empty"
        target.mkdir()
        patch = self.work_root / "reported-patch.json"
        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
            "answers": {"setup_mode": "expedited", "project_name": "reported-empty",
                "project_kind": "general", "primary_host": "claude"}}), encoding="utf-8")
        base = ("--target", target, "--user-root", self.setup_user_root, "--answers", patch,
                "--input-channel", "agent")
        preview, result = self.run_reported_command(*base, "--dry-run")
        self.assertEqual(preview.returncode, 0, (preview.stdout, preview.stderr))
        self.assertEqual(result["code"], "hive.setup-dry-run-complete")
        self.assertEqual(result["data"]["capabilities"]["source"], "saved-or-detected-by-cli")
        self.assertEqual(list(target.iterdir()), [])
        applied, result = self.run_reported_command(*base, "--apply")
        self.assertEqual(applied.returncode, 0, (applied.stdout, applied.stderr))
        self.assertEqual(result["code"], "hive.setup-complete")
        self.assertEqual(read_yaml(target / ".hive/setup-answers.yml")["approved_fallback_hooks"], [])
        validated, result = self.run_reported_command(*base, "--validate")
        self.assertEqual(validated.returncode, 0, (validated.stdout, validated.stderr))
        self.assertEqual(result["code"], "hive.setup-valid")

    def test_fresh_agent_apply_has_no_project_upgrade(self):
        # OV153-013: identical content is not a change; zero changes mean current and valid.
        target = self.work_root / "fresh-upgrade"
        target.mkdir()
        patch = self.work_root / "fresh-upgrade.json"
        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
            "answers": {"setup_mode": "expedited", "project_name": "fresh-upgrade",
                "project_kind": "general", "primary_host": "codex"}}), encoding="utf-8")
        applied, _ = self.run_reported_command("--target", target, "--user-root", self.setup_user_root,
            "--answers", patch, "--input-channel", "agent", "--apply")
        self.assertEqual(applied.returncode, 0, applied.stdout)
        # 0.17.0: a fresh setup writes the new layout only and leaves no old settings file.
        self.assertTrue((target / ".hive/project.toml").is_file())
        self.assertTrue((target / ".hive/project.lock").is_file())
        self.assertEqual(old_project_layout(target), [])
        self.assertFalse((target / ".hive/backups").exists())
        before = snapshot_tree(target)
        for mode, action in (("--scan", "ScanProjectUpgrade"), ("--validate", "ValidateProjectUpgrade")):
            process = subprocess.run(
                [str(self.hive_binary), "project", "upgrade", "--target", str(target), "--user-root",
                 str(self.setup_user_root), mode, "--output", "json"], input="", capture_output=True,
                text=True, encoding="utf-8", timeout=60,
                env={**os.environ, "PATH": str(self.work_root / "no-external-tools")})
            self.assertEqual(process.returncode, 0, (mode, process.stdout))
            result = json.loads(process.stdout)
            self.assertEqual(result["action"], action)
            self.assertEqual(result["code"], "hive.project-upgrade-current")
            self.assertEqual(result["changed_paths"], [])
            self.assertEqual(result["data"]["change_reasons"], [])
            self.assertTrue(all(report["disposition"] == "unchanged"
                for report in result["data"]["reports"]))
        self.assertEqual(snapshot_tree(target), before)
        self.assertFalse((target / ".hive/config/project-overrides.json").exists())

    def test_non_interactive_pending_result_offers_the_agent_path(self):
        # OV153-011 A2: no pending result points only to a terminal.
        target = self.work_root / "pending-empty"
        target.mkdir()
        process, result = self.run_reported_command(
            "--target", target, "--user-root", self.setup_user_root, "--non-interactive", "--dry-run")
        self.assertEqual(process.returncode, 2, process.stdout)
        self.assertEqual(result["code"], "hive.project-setup-input-pending")
        self.assertIn("--show --summary", result["next_action"])
        self.assertIn("--input-channel agent --dry-run", result["next_action"])
        self.assertNotIn("--resume", result["next_action"])
        self.assertNotIn("--capabilities <", result["next_action"])
        self.assertIn("optional", result["message"])
        self.assertEqual(len(result["data"]["agent_next_actions"]), 2)
        self.assertIn("--resume", result["data"]["terminal_next_action"])
        self.assertEqual(list(target.iterdir()), [])

    def test_readable_setup_screen_has_no_control_bytes_without_a_terminal(self):
        # OV153-012: decoration needs a terminal and no NO_COLOR; otherwise the same plain layout.
        screens = []
        for extra in ({}, {"NO_COLOR": "1"}):
            process = subprocess.run(
                [str(self.hive_binary), "setup", "--scope", "user", "--user-root",
                 str(self.setup_user_root), "--show"], input="", capture_output=True, text=True,
                encoding="utf-8", timeout=30,
                env={**os.environ, "PATH": str(self.work_root / "no-external-tools"), **extra})
            self.assertEqual(process.returncode, 0, process.stderr)
            for stream in (process.stdout, process.stderr):
                self.assertNotIn("\x1b", stream)
            self.assertIn("\nPreview\n", process.stderr)
            self.assertIn("\nUsage\n", process.stderr)
            self.assertIn("  Remaining-quota threshold : 20\n", process.stderr)
            screens.append(process.stderr)
        self.assertEqual(screens[0], screens[1])

    def test_empty_folder_status_requests_an_interview_not_a_kind_guess(self):
        target = self.work_root / "empty-start"
        target.mkdir()
        status = self.setup_result("--target", target, "--show", "--summary", limit=4096)
        agent = status["data"]["agent_setup"]
        self.assertEqual(agent["project_state"], "empty")
        self.assertTrue(agent["requires_user_confirmation"])
        self.assertNotIn("project_kind", agent["detected_defaults"])
        self.assertIn("--input-channel agent --apply", status["next_action"])

    def test_missing_user_setup_routes_the_agent_to_user_setup(self):
        target = self.work_root / "no-user-setup"
        target.mkdir()
        (target / "README.md").write_bytes(b"# Notes\n")
        config = self.setup_user_root / ".hive/config/user-setup.yml"
        config.unlink()
        status = self.setup_result("--target", target, "--show", "--summary", limit=4096)
        self.assertTrue(status["data"]["agent_setup"]["user_setup_required"])
        self.assertIn("--scope user", status["next_action"])
        self.assertNotIn("--answers", status["next_action"])

    def test_explicit_project_setup_skill_delivers_only_its_owned_companions(self):
        target = self.work_root / "selected-setup"
        target.mkdir()
        answers = read_yaml(FIXTURE_ROOT / "answers-no-role-no-hook.yml")
        answers.update({"setup_mode":"custom", "interface_language":"en",
            "wiki":{"enabled":False,"language":"en"}, "persona":{"id":"balanced"},
            "skills":{"mode":"individual","selected":["project-setup"]}})
        document = self.work_root / "answers.json"
        document.write_text(json.dumps(answers), encoding="utf-8")
        foreign = target / ".agents/skills/project-setup/references/foreign.md"
        foreign.parent.mkdir(parents=True)
        foreign.write_bytes(b"Unrelated user note.\r\n")
        for mode in ("--apply", "--validate"):
            process, result = self.invoke_setup(target, answers=document, mode=mode,
                extra_arguments=("--summary",))
            self.assertEqual(process.returncode, 0, (process.stdout, process.stderr))
            self.assertEqual(result["status"], "success")
            self.assertEqual(foreign.read_bytes(), b"Unrelated user note.\r\n")
            for name in ("advanced-setup.md", "directive-recovery.md", "structured-choices.md"):
                self.assertEqual((foreign.parent / name).read_bytes(),
                    (REPOSITORY_ROOT / "harness/skills/project-setup/references" / name).read_bytes())

    def setup_result(self, *flags, expected=0, limit=8192):
        process = subprocess.run(
            [str(self.hive_binary), "setup", *map(str, flags), "--user-root",
             str(self.setup_user_root), "--output", "json"],
            input="", capture_output=True, text=True, encoding="utf-8", timeout=30,
            env={**os.environ, "PATH": str(self.work_root / "no-external-tools")},
        )
        self.assertEqual(process.returncode, expected, (process.stdout, process.stderr))
        self.assertLessEqual(len(process.stdout.encode("utf-8")), limit)
        result = json.loads(process.stdout)
        Draft202012Validator(ACTION_RESULT_SCHEMA).validate(result)
        self.assertEqual(result["exit_code"], process.returncode)
        return result

    def test_user_status_and_one_localized_legacy_question_are_read_only(self):
        config = self.setup_user_root / ".hive/config/user-setup.yml"
        saved = read_yaml(config)
        saved["interface_language"] = "ko"
        write_yaml(config, saved)
        before = snapshot_tree(self.setup_user_root)
        status = self.setup_result("--scope", "user", "--show", "--summary", limit=4096)
        self.assertTrue(status["data"]["configured"])
        self.assertEqual(status["data"]["settings"]["interface_language"], "ko")
        self.assertIn("language", status["data"]["available_sections"])
        self.assertIn("wiki", status["data"]["available_sections"])
        self.assertEqual(status["data"]["answer_patch_template"],
            {"schema_version": 1, "kind": "hive.setup-answer-patch", "answers": {}})
        self.assertFalse(status["data"]["authorizes_dispatch"])
        self.assertGreater(status["data"]["source_counts"]["legacy-unknown"], 0)
        question = self.setup_result("--scope", "user", "--describe", "--question", "usage-monitor-enabled")
        entries = question["data"]["questions"]
        self.assertEqual(len(entries), 1)
        self.assertTrue(entries[0]["current"])
        self.assertEqual(entries[0]["source"], "legacy-unknown")
        self.assertIsInstance(entries[0]["question"]["prompt"], str)
        self.assertTrue(any("가" <= c <= "힣" for c in entries[0]["question"]["prompt"]))
        self.assertEqual(snapshot_tree(self.setup_user_root), before)

    def test_project_patch_preserves_unspecified_choices_and_repeated_input_is_idempotent(self):
        target = self.work_root / "consumer"
        target.mkdir()
        process, _ = self.invoke_setup(target, extra_arguments=("--summary",))
        self.assertEqual(process.returncode, 0, process.stdout)
        self.assertLessEqual(len(process.stdout.encode("utf-8")), 8192)
        settings = target / ".hive/setup-answers.yml"
        original = read_yaml(settings)
        before = snapshot_tree(target)
        user_settings = self.setup_user_root / ".hive/config/user-setup.yml"
        user_before = user_settings.read_bytes()
        status = self.setup_result("--target", target, "--show", "--summary", limit=4096)
        self.assertEqual(status["data"]["settings"]["primary_host"], "codex")
        self.assertEqual(status["data"]["settings"]["project_name"], original["project_name"])
        self.assertEqual(status["data"]["settings"]["project_identity"], original["project_identity"])
        self.assertIn("identity", status["data"]["available_sections"])
        self.assertEqual(status["data"]["answer_patch_template"]["kind"], "hive.setup-answer-patch")
        question = self.setup_result("--target", target, "--describe", "--question", "project-name")
        self.assertEqual(question["data"]["questions"][0]["current"], original["project_name"])
        self.assertEqual(snapshot_tree(target), before)
        patch = self.work_root / "patch.json"
        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
            "answers": {"project_name": "Renamed consumer"}}), encoding="utf-8")
        applied, result = self.invoke_setup(target, answers=patch,
            extra_arguments=("--input-channel", "agent", "--summary"))
        self.assertEqual(applied.returncode, 0, applied.stdout)
        self.assertTrue(result["data"]["completion_verified"])
        self.assertLessEqual(len(applied.stdout.encode("utf-8")), 8192)
        changed = read_yaml(settings)
        self.assertEqual(changed["project_name"], "Renamed consumer")
        for key, value in original.items():
            if key not in ("project_name", "preference_decisions"):
                self.assertEqual(changed[key], value, key)
        for key, value in original["preference_decisions"].items():
            if key != "/project_name":
                self.assertEqual(changed["preference_decisions"][key], value, key)
        decision = changed["preference_decisions"]["/project_name"]
        self.assertEqual(decision["origin"], "external-change")
        self.assertIsNone(decision["decided_at"])
        bytes_before = settings.read_bytes()
        repeated, _ = self.invoke_setup(target, answers=patch,
            extra_arguments=("--input-channel", "agent", "--summary"))
        self.assertEqual(repeated.returncode, 0, repeated.stdout)
        self.assertEqual(settings.read_bytes(), bytes_before)
        # Project journals and the shared derived index are allowed to advance.
        self.assertEqual(user_settings.read_bytes(), user_before)
        validation, valid = self.invoke_setup(target, answers=patch, mode="--validate",
            extra_arguments=("--input-channel", "agent", "--summary"))
        self.assertEqual(validation.returncode, 0, validation.stdout)
        self.assertFalse(valid["data"]["completion_verified"])
        self.assertEqual(settings.read_bytes(), bytes_before)
        # A lost AI response is resolved by reading state, without repeating application.
        after = snapshot_tree(target)
        self.setup_result("--target", target, "--show", "--summary", limit=4096)
        self.assertEqual(snapshot_tree(target), after)

    def test_patch_metadata_and_missing_initial_selectors_never_create_settings(self):
        patch = self.work_root / "patch.json"
        before = snapshot_tree(self.setup_user_root)
        for answers in ({"preference_decisions": {}}, {"operation_id": "foreign"}):
            with self.subTest(answers=answers):
                patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
                    "answers": answers}), encoding="utf-8")
                self.setup_result("--scope", "user", "--answers", patch, "--apply", "--summary", expected=2)
                self.assertEqual(snapshot_tree(self.setup_user_root), before)
        target = self.work_root / "empty-consumer"
        target.mkdir()
        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
            "answers": {"project_name": "Incomplete"}}), encoding="utf-8")
        process, _ = self.invoke_setup(target, answers=patch, extra_arguments=("--summary",))
        self.assertEqual(process.returncode, 2, process.stdout)
        self.assertEqual(snapshot_tree(target), {})
        self.assertEqual(snapshot_tree(self.setup_user_root), before)

        patch.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answers",
            "answers": {"project_name": "Incomplete"}}), encoding="utf-8")
        process, result = self.invoke_setup(target, answers=patch, extra_arguments=("--summary",))
        self.assertEqual(process.returncode, 2, process.stdout)
        self.assertIn("answer_patch_template", result["message"])
        self.assertEqual(snapshot_tree(target), {})

    def test_summary_rejects_condensed_approval_preview(self):
        before = snapshot_tree(self.setup_user_root)
        result = self.setup_result("--scope", "user", "--dry-run", "--summary", expected=2)
        self.assertEqual(result["code"], "hive.invalid-input")
        self.assertEqual(snapshot_tree(self.setup_user_root), before)
