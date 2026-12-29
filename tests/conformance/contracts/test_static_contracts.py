"""Static contracts for the current product-only v0.9 Skill suite."""

from __future__ import annotations

import base64
import hashlib
import importlib.util
import json
import re
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml
from PIL import Image


from tests.conformance.support.directives import directive_text

ROOT = Path(__file__).resolve().parents[3]
SKILLS = ROOT / "harness/skills"
PLUGIN_SKILLS = ROOT / "harness/plugins/aigent-hive/skills"
TEMPLATE_SKILLS = ROOT / "harness/template/.agents/skills"

CURRENT = {
    "athena",
    "artemis",
    "hephaistos",
    "apollon",
    "eileithyia",
    "poseidon",
    "demeter",
    "aither",
    "hades",
    "aphrodite",

    "quick-answer", "project-setup", "ai-slop-cleaner", "design-curate", "humanize-kor", "autonomous-workflow",
    "knowledge-manage", "knowledge-capture", "prompt-refine", "research-best-practices",
    "knowledge-recall", "usage-monitor", "ship", "amend-directive", "user-setup",
    "project-transition", "product-update", "project-refresh", "advisor",
    "orchestrator", "orchestrator-cloud", "overclock", "wrap-up",
        "custom-subagent-create",
}


def skill_paths(root: Path) -> set[str]:
    return {entry.parent.name for entry in root.glob("*/SKILL.md")}


class Phase3SchemaContract(unittest.TestCase):
    def test_public_logo_marks_are_centered_without_canvas_changes(self) -> None:
        """The visible mark may move, but each published canvas stays exactly centered."""
        logo_paths = (
            ROOT / "docs/assets/branding/hive-logo-mark.png",
            ROOT / "docs/assets/branding/hive-logo-mark-colored.png",
            ROOT / "harness/plugins/aigent-hive/assets/hive-logo-plugin.png",
        )
        for path in logo_paths:
            with Image.open(path).convert("RGBA") as logo:
                background = logo.getpixel((0, 0))
                if background[3] == 0:
                    bounds = logo.getchannel("A").getbbox()
                else:
                    mask = Image.new("L", logo.size)
                    pixels = logo.load()
                    for y in range(logo.height):
                        for x in range(logo.width):
                            if pixels[x, y] != background:
                                mask.putpixel((x, y), 255)
                    bounds = mask.getbbox()
                self.assertIsNotNone(bounds, path)
                left, top, right, bottom = bounds
                mark_center = ((left + right - 1) / 2, (top + bottom - 1) / 2)
                canvas_center = ((logo.width - 1) / 2, (logo.height - 1) / 2)
                self.assertLessEqual(abs(mark_center[0] - canvas_center[0]), 0.5, path)
                self.assertLessEqual(abs(mark_center[1] - canvas_center[1]), 0.5, path)

    def test_public_html_guides_embed_the_current_logo_and_full_feature_cards(self) -> None:
        logo = (ROOT / "docs/assets/branding/hive-logo-mark.png").read_bytes()
        embedded_logo = re.compile(r'--hive-logo:\s*url\("data:image/png;base64,([^"]+)"\)')
        for relative in ("docs/hive-core-features.ko.html", "docs/hive-install-guide.ko.html"):
            html = (ROOT / relative).read_text(encoding="utf-8")
            match = embedded_logo.search(html)
            self.assertIsNotNone(match, relative)
            self.assertEqual(base64.b64decode(match.group(1)), logo, relative)

        core = (ROOT / "docs/hive-core-features.ko.html").read_text(encoding="utf-8")
        self.assertIn("grid-template-columns: minmax(0, 1fr);", core)
        self.assertEqual(core.count('<article class="card">'), 10)
        self.assertEqual(core.count('<div class="use-case">'), 10)
        self.assertIn("Hook으로", core)
        self.assertIn("긴 대화 뒤에도", core)

        install = (ROOT / "docs/hive-install-guide.ko.html").read_text(encoding="utf-8")
        self.assertIn("hive update</code>", install)
        self.assertNotIn("hive install --scope user", install)

    def test_public_core_features_compares_knowledge_skills_and_keeps_print_heading_with_content(self) -> None:
        core = (ROOT / "docs/hive-core-features.ko.html").read_text(encoding="utf-8")
        self.assertIn('<table class="knowledge-comparison"', core)
        self.assertNotIn('<strong>지식 기능:</strong>', core)
        for skill in (
            "knowledge-capture",
            "knowledge-recall",
            "knowledge-scan",
            "knowledge-promote",
            "knowledge-maintain",
        ):
            self.assertIn(f"<code>({skill})</code>", core)
        self.assertNotIn("<code>(knowledge-import)</code>", core)
        self.assertIn(".section-head { break-after: avoid-page; }", core)
        self.assertIn(".knowledge-comparison { break-inside: auto; }", core)
        self.assertIn(".knowledge-comparison caption { break-after: avoid-page; }", core)

    def test_codex_plugin_uses_named_developer_and_cropped_hive_logo(self) -> None:
        plugin_root = ROOT / "harness/plugins/aigent-hive"
        manifest = json.loads(
            (plugin_root / ".codex-plugin/plugin.json").read_text(encoding="utf-8")
        )
        self.assertEqual(manifest["author"]["name"], "Hojin (Tom) Jeong")
        self.assertEqual(
            manifest["interface"]["developerName"], "Hojin (Tom) Jeong"
        )
        self.assertEqual(manifest["interface"]["brandColor"], "#FFB52E")

        expected_path = "./assets/hive-logo-plugin.png"
        self.assertEqual(manifest["interface"]["logo"], expected_path)
        self.assertEqual(manifest["interface"]["composerIcon"], expected_path)
        logo = (plugin_root / expected_path.removeprefix("./")).read_bytes()
        self.assertEqual(logo[:8], b"\x89PNG\r\n\x1a\n")
        self.assertEqual(struct.unpack(">II", logo[16:24]), (512, 512))

    def test_codex_plugin_declares_only_sync_handoff_and_reminder_hooks(self) -> None:
        manifest = json.loads(
            (
                ROOT / "harness/plugins/aigent-hive/.codex-plugin/plugin.json"
            ).read_text(encoding="utf-8")
        )
        events = manifest["hooks"]["hooks"]
        self.assertEqual(set(events), {"SessionStart", "PostToolUse", "Stop"})
        groups = events["SessionStart"]
        self.assertEqual(len(groups), 2)
        self.assertEqual(
            groups[0]["hooks"],
            [
                {
                    "type": "command",
                    "command": "hive project sync --hook codex --stdin-json",
                    "timeout": 60,
                }
            ],
        )
        # OV170-239: the automatic handoff at the start and the end of a session's work.
        for event, group in (("SessionStart", groups[1]), ("Stop", events["Stop"][0])):
            with self.subTest(event=event):
                self.assertEqual(
                    group["hooks"],
                    [
                        {
                            "type": "command",
                            "command": f"hive run auto-handoff hook --host codex --event {event} --stdin-json",
                            "timeout": 10,
                        }
                    ],
                )
        # OV170-468: the check of the work left at the end of a turn.
        self.assertEqual(
            events["Stop"][1]["hooks"],
            [{"type": "command", "command": "hive run open-work hook --host codex --stdin-json", "timeout": 90}],
        )
        self.assertEqual(len(events["Stop"]), 2)

    def test_current_catalog_is_machine_readable_and_exact(self) -> None:
        catalog = yaml.safe_load((SKILLS / "catalog.yml").read_text(encoding="utf-8"))
        self.assertEqual(catalog["schema_version"], 1)
        self.assertEqual({entry["name"] for entry in catalog["skills"]}, CURRENT)
        self.assertTrue(all(entry["availability"] == "implemented" for entry in catalog["skills"]))

    def test_setup_schema_has_only_current_skill_choices(self) -> None:
        schema = json.loads((ROOT / "schemas/user-setup.schema.json").read_text(encoding="utf-8"))
        self.assertEqual(set(schema["$defs"]["skill_name"]["enum"]), CURRENT)
        self.assertEqual(len(schema["$defs"]["skill_name"]["enum"]), len(CURRENT))


class Phase3SkillSourceContract(unittest.TestCase):
    def test_digest_sync_rejects_crlf_sources_before_replacing_the_ledger(self) -> None:
        spec = importlib.util.spec_from_file_location("sync_user_plugin", ROOT / "scripts/sync-user-plugin.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            module.SOURCE = root / "skills"
            module.ACTIVE_SKILLS_LEDGER = root / "ledger.yml"
            source = module.SOURCE / "fixture/SKILL.md"
            source.parent.mkdir(parents=True)
            source.write_bytes(b"# Fixture\r\n")
            ledger = "- name: fixture\n  source_type: built-in\n  content_digest: sha256:" + "0" * 64 + "\n"
            module.ACTIVE_SKILLS_LEDGER.write_bytes(ledger.encode())
            with self.assertRaisesRegex(ValueError, "must use LF"):
                module.sync_active_skill_digests()
            self.assertEqual(module.ACTIVE_SKILLS_LEDGER.read_bytes(), ledger.encode())
            source.write_bytes(b"# Fixture\n")
            module.sync_active_skill_digests()
            self.assertIn(hashlib.sha256(source.read_bytes()).hexdigest(), module.ACTIVE_SKILLS_LEDGER.read_text())

    def test_current_skill_ledger_hashes_match_exact_canonical_and_projected_bytes(self) -> None:
        ledger = (ROOT / "harness/template/.hive/config/active-skills.yml.jinja").read_text()
        entries = re.findall(r"- name: ([a-z0-9-]+)\n  source_type: built-in\n  content_digest: sha256:([0-9a-f]{64})", ledger)
        self.assertTrue(entries)
        for name, expected in entries:
            canonical = (SKILLS / name / "SKILL.md").read_bytes()
            self.assertNotIn(b"\r\n", canonical, name)
            self.assertEqual(hashlib.sha256(canonical).hexdigest(), expected, name)
            for root in [PLUGIN_SKILLS, TEMPLATE_SKILLS, ROOT / "harness/template/.claude/skills"]:
                self.assertEqual((root / name / "SKILL.md").read_bytes(), canonical, (root, name))

    def test_source_worktree_lifecycle_keeps_creation_and_cleanup_boundaries(self) -> None:
        workflow = directive_text(".agents/directives/03-workflow.md")
        coordination = directive_text(".agents/directives/06-session-coordination.md")
        normalized = " ".join(workflow.split())
        self.assertIn("as many temporary worktrees as the job needs", normalized)
        self.assertIn("grant branch authority", normalized)
        self.assertIn("record exact absolute path", normalized)
        self.assertIn("verify reachability and required pushes", normalized)
        self.assertIn("git worktree remove <exact-path>", normalized)
        self.assertIn("delete its merged branch locally and on origin", normalized)
        self.assertIn("Do not use `--force`", normalized)
        self.assertIn("immediately after", normalized)
        self.assertIn("uncommitted", normalized)
        self.assertIn("unpushed", normalized)
        self.assertIn(
            "Worktree authority, lifecycle, cleanup and commit sequencing: `03-workflow.md`",
            " ".join(coordination.split()),
        )
        self.assertIn("## Temporary Worktrees", coordination)

    def test_source_and_consumer_language_contracts_keep_the_same_rules(self) -> None:
        source_behavior = directive_text(".agents/directives/01-behavior.md")
        source_style = directive_text(".agents/directives/08-human-documentation-style.md")
        project_base = (
            ROOT / "harness/project-bases/0.9.0/AGENTS.md.template"
        ).read_text(encoding="utf-8")

        for text in (source_style, project_base):
            normalized = " ".join(text.split())
            self.assertIn("ASD-STE100 Simplified Technical English", text)
            self.assertIn(
                "Translate meaning rather than English word order.", normalized
            )
            self.assertIn("mixed Korean-English compounds", normalized)
            self.assertIn(
                "benign한 source claim ID",
                text,
            )
            self.assertIn(
                "원본 지식 항목 식별자",
                text,
            )

        normalized_behavior = " ".join(source_behavior.split())
        self.assertIn("authored or refined prompt defaults to English", normalized_behavior)
        consumer_template = (ROOT / "harness/template/AGENTS.md.jinja").read_text(encoding="utf-8")
        self.assertIn("Prompt language is a separate current-request choice", " ".join(consumer_template.split()))

        prompt_refine = (ROOT / "harness/skills/prompt-refine/SKILL.md").read_text(
            encoding="utf-8"
        )
        self.assertIn(
            "Write the refined prompt in English unless the user explicitly requests another language",
            prompt_refine,
        )

    def test_product_skill_projections_are_current_and_exact(self) -> None:
        self.assertEqual(skill_paths(SKILLS), CURRENT)
        self.assertEqual(skill_paths(PLUGIN_SKILLS), CURRENT)
        self.assertEqual(skill_paths(TEMPLATE_SKILLS), CURRENT)
        for name in CURRENT:
            canonical = (SKILLS / name / "SKILL.md").read_bytes()
            self.assertEqual((PLUGIN_SKILLS / name / "SKILL.md").read_bytes(), canonical)
            self.assertEqual((TEMPLATE_SKILLS / name / "SKILL.md").read_bytes(), canonical)

    def test_product_skill_text_does_not_contain_a_renamed_skill_as_prose(self) -> None:
        """The global Skill ID must not leak into ordinary setup instructions."""
        forbidden = ("reuser-setup", "user-setupd", "user-setuping")
        for skill_path in SKILLS.glob("*/SKILL.md"):
            text = skill_path.read_text(encoding="utf-8").lower()
            for value in forbidden:
                self.assertNotIn(value, text, skill_path)

    def test_wiki_lint_routes_source_and_consumer_targets_without_skipping(self) -> None:
        capture = (SKILLS / "knowledge-capture/SKILL.md").read_text(encoding="utf-8")
        maintain = (SKILLS / "knowledge-manage/references/maintenance.md").read_text(encoding="utf-8")
        for text in (capture, maintain):
            normalized = " ".join(text.split())
            self.assertIn("hive knowledge lint --target", normalized)
            self.assertIn(
                "hive knowledge lint --target <home> --user-root <home>",
                normalized,
            )
            self.assertIn("hive source-wiki lint", normalized)
            self.assertIn("hive-source.json", normalized)
            self.assertIn("unregistered", normalized)
        self.assertIn("never skips lint", " ".join(capture.split()))
        self.assertIn("never a reason to skip Wiki lint", " ".join(maintain.split()))

    def test_source_has_directives_not_a_second_skill_inventory(self) -> None:
        source_skills = ROOT / ".agents/skills"
        self.assertEqual(
            {
                path.relative_to(source_skills).as_posix()
                for path in source_skills.rglob("SKILL.md")
            },
            {"autonomous-workflow/SKILL.md", "draft-devlog/SKILL.md", "orchestrator/SKILL.md", "update-summary/SKILL.md"},
        )
        agents = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
        ownership = (ROOT / "docs/architecture/agent-directive-ownership.md").read_text(encoding="utf-8")
        self.assertIn("no separate tracked Skill inventory", " ".join(agents.split()))
        architecture=" ".join(directive_text(".agents/directives/02-architecture.md").split())
        self.assertIn("Source exceptions:",architecture)
        self.assertIn("neither ships. No general source Skill inventory",architecture)
        for name in ["update-summary","draft-devlog","autonomous-workflow","orchestrator"]:
            self.assertIn(f".agents/skills/{name}/",architecture)
        self.assertIn("Source 규칙", ownership)

    def test_source_routes_prompt_and_wiki_work_to_current_product_contracts(self) -> None:
        behavior = directive_text(".agents/directives/01-behavior.md")
        agents = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
        self.assertIn("Prompt-refine requires explicit prompt", behavior)
        self.assertNotIn("Automatically load installed `aigent-hive:prompt-refine`", behavior)
        self.assertIn("Source Wiki lookup", behavior)
        self.assertIn("hive source-wiki query --target", agents)
        self.assertIn("First source action: [installed usage monitor]", agents)
        self.assertIn("07-installed-usage-monitor.md", agents)

    def test_source_binds_unspecified_development_to_the_active_version(self) -> None:
        behavior = directive_text(".agents/directives/01-behavior.md")
        agents = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
        ownership = (ROOT / "docs/architecture/agent-directive-ownership.md").read_text(
            encoding="utf-8"
        )
        normalized = " ".join(agents.split())
        for required in ("active version and next numbered public test", "unless the current user names another", "Never invent a later destination"):
            self.assertIn(required, normalized)
        self.assertIn("03` owns post-test resets", behavior)
        self.assertIn("언어·활성 version·continuation", ownership)

    def test_every_change_reaches_develop_before_main(self) -> None:
        workflow = directive_text(".agents/directives/03-workflow.md")
        guide = (ROOT / "docs/guides/branching-rules.md").read_text(encoding="utf-8")
        self.assertIn("merges to `develop` first", workflow)
        self.assertIn("every `main` pull request has `develop` as its head", workflow)
        self.assertIn("모든 변경 branch는 먼저 `develop`으로 병합", guide)
        self.assertIn("`main` 대상 Pull Request의 head는 항상 `develop`", guide)

    def test_source_directives_continue_agent_owned_work_until_closure(self) -> None:
        behavior = directive_text(".agents/directives/01-behavior.md")
        state = directive_text(".agents/directives/04-documentation-state.md")
        session = directive_text(".agents/directives/06-session-coordination.md")
        agents = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
        fixture = json.loads(
            (ROOT / "tests/fixtures/run/agent-autonomous-continuation.json").read_text(
                encoding="utf-8"
            )
        )
        for required in (
            "all todos",
            "until completion",
            "reports, failures and node stops are not",
            "awaiting-user-authority",
            "awaiting-external-evidence",
        ):
            self.assertIn(required, " ".join(behavior.lower().split()))
        self.assertIn("Final Response Closure Gate", state)
        self.assertIn("Continue execution when any `agent-owned` item remains", state)
        self.assertIn("Remaining Agent-Owned Actions", session)
        self.assertIn("active manifest", session)
        self.assertIn("zero independent agent-owned criteria", " ".join(behavior.split()))
        self.assertIn("Stop only for user cancel/interrupt, exact manual", behavior)
        self.assertIn("Codex restart", behavior)
        self.assertIn("Stable authority is version-specific", behavior)
        self.assertIn("Stable tags, protected main integration", agents)
        self.assertEqual(fixture["terminal_instruction"], "Proceed until all todos are complete.")
        self.assertEqual(fixture["expected_state_before_actions"], "active")
        self.assertEqual(
            fixture["agent_owned_actions"],
            ["fix", "verify", "push", "candidate", "publish"],
        )
        self.assertEqual(fixture["allowed_final_status_before_actions"], None)

    def test_consumer_directives_continue_agent_owned_work_until_closure(self) -> None:
        template = (ROOT / "harness/template/AGENTS.md.jinja").read_text(encoding="utf-8")
        harness = (ROOT / "harness/directives/00-project-harness.md").read_text(
            encoding="utf-8"
        )
        common = (ROOT / "crates/hive-cli/src/user_directives.rs").read_text(encoding="utf-8")
        user_install = (ROOT / "crates/hive-cli/src/user_install.rs").read_text(
            encoding="utf-8"
        )
        user_setup = (ROOT / "crates/hive-cli/src/user_setup.rs").read_text(encoding="utf-8")
        self.assertIn("00-project-harness.md", template)
        for required in ("all todos", "awaiting-user-authority", "Codex restart", "Stable tag"):
            self.assertIn(required, harness)
        for required in ("UserDirectiveLanguage::En", "UserDirectiveLanguage::Ko", "Codex restart", "Stable tag"):
            self.assertIn(required, common)
        self.assertIn("work_completion_block", user_install)
        self.assertIn("work_completion_block", user_setup)

    def test_agent_directive_ownership_and_size_gate(self) -> None:
        process = subprocess.run(
            ["python", "scripts/check-agent-directives.py", "--output", "json"],
            cwd=ROOT,
            check=False,
            capture_output=True,
            text=True,
        )
        result = json.loads(process.stdout)
        self.assertEqual(process.returncode, 0, result)
        self.assertEqual(result["failure_count"], 0, result)

    def test_upgrade_contract_static_checks_pass(self) -> None:
        """Upgrade contract U1, U4 and U5 (OV170-088, OV170-090)."""
        for script in ("check-state-registry.py", "check-volatile-identity.py", "check-update-first.py"):
            with self.subTest(script=script):
                process = subprocess.run(
                    ["python", f"scripts/{script}"],
                    cwd=ROOT,
                    check=False,
                    capture_output=True,
                    text=True,
                )
                result = json.loads(process.stdout)
                self.assertEqual(process.returncode, 0, result)
                self.assertEqual(result["status"], "valid", result)

    def test_global_setup_contract_uses_describe_progress_and_conditional_integrations(self) -> None:
        skill = (SKILLS / "user-setup/SKILL.md").read_text(encoding="utf-8")
        skill += "\n".join(path.read_text(encoding="utf-8") for path in
                           sorted((SKILLS / "user-setup/references").glob("*.md")))
        normalized = " ".join(skill.split())
        for required in (
            "--show --summary --output json",
            "hive setup --scope user --user-root <home>",
            "--describe --question <question-id> --output json",
            "--input-channel agent",
            "--resume --review",
            "A hidden tool PTY is not a user terminal",
            "Never regenerate the full YAML after each answer",
            "Optional downloads, external delivery, hooks and monitor interruption retain separate exact consent",
            "inspect status, not to apply again",
        ):
            self.assertIn(required, normalized)
        self.assertNotIn("hive setup --scope user --describe --output json", skill)
        self.assertNotIn("hive usage probe-native", skill)
        self.assertIn("Do not translate `Skill` as `기술`", skill)
        resolver = SKILLS / "user-setup/scripts/resolve-hive.ps1"
        self.assertTrue(resolver.is_file())
        resolver_text = resolver.read_text(encoding="utf-8")
        for required in ("Get-Command hive", "where.exe hive", "npm prefix -g", "--version"):
            self.assertIn(required, resolver_text)

        copier = (ROOT / "copier.yml").read_text(encoding="utf-8")
        threshold = copier.split("usage_stop_remaining_percent:", 1)[1].split(
            "\nelevated_judge_quorum:", 1
        )[0]
        self.assertNotIn("default:", threshold)

    def test_discord_visual_guide_is_shipped_with_the_user_template(self) -> None:
        guide = ROOT / "harness/template/.hive/guides/discord-usage-notifications.html"
        self.assertTrue(guide.is_file())
        text = guide.read_text(encoding="utf-8")
        self.assertIn("HIVE_DISCORD_BOT_TOKEN", text)
        self.assertNotIn("webhook URL", text)
        self.assertIn("raw prompts", text)

    def test_rename_ledger_keeps_old_ids_out_of_live_products(self) -> None:
        ledger = yaml.safe_load((SKILLS / "retired-names.yml").read_text(encoding="utf-8"))
        retired = set(ledger["retired_names"])
        self.assertTrue(retired.isdisjoint(CURRENT))
        self.assertTrue(set(ledger["retired_names"].values()).issubset(CURRENT))
        self.assertTrue(retired.isdisjoint(skill_paths(SKILLS)))

    def test_projection_refresh_purges_only_authenticated_retired_hive_skills(self) -> None:
        user_setup = (ROOT / "crates/hive-cli/src/user_setup.rs").read_text(encoding="utf-8")
        project_upgrade = (ROOT / "crates/hive-cli/src/project_upgrade.rs").read_text(
            encoding="utf-8"
        )
        user_setup_skill = (SKILLS / "user-setup/references/recovery.md").read_text(encoding="utf-8")
        project_refresh = (SKILLS / "project-refresh/SKILL.md").read_text(
            encoding="utf-8"
        )
        for required in (
            "authenticated_retired_user_skill_files",
            "retired_builtin_skill_names",
            "historical_builtin_skills",
            "prune_user_setup_empty_ancestors",
            "directive_text::merge(",
        ):
            self.assertIn(required, user_setup)
        directive_text = (ROOT / "crates/hive-cli/src/user_setup/directive_text.rs").read_text(encoding="utf-8")
        self.assertIn("three_way_merge_hive_directive", directive_text)
        self.assertIn("three_way_merge_hive_directive", project_upgrade)
        self.assertIn("retired-name", user_setup_skill)
        self.assertIn("retired Hive Skill", project_refresh)

    def test_new_universal_skill_boundaries_are_present(self) -> None:
        ship = (SKILLS / "ship/SKILL.md").read_text(encoding="utf-8")
        amend = (SKILLS / "amend-directive/SKILL.md").read_text(encoding="utf-8")
        self.assertIn("explicit", ship.lower())
        self.assertIn("foreign", amend.lower())
        self.assertIn("signed", amend.lower())


if __name__ == "__main__":
    unittest.main()
