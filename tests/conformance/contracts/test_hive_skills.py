"""Current product Skill identity and projection contracts for v0.9."""

from __future__ import annotations

import hashlib
import re
import unittest
from pathlib import Path

import yaml


ROOT = Path(__file__).resolve().parents[3]
SKILL_ROOT = ROOT / "harness/skills"
PLUGIN_ROOT = ROOT / "harness/plugins/aigent-hive/skills"
TEMPLATE_ROOT = ROOT / "harness/template/.agents/skills"
CLAUDE_TEMPLATE_ROOT = ROOT / "harness/template/.claude/skills"
SOURCE_SKILL_ROOT = ROOT / ".agents/skills"

EXPECTED_SKILLS = frozenset(
    {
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
        "quick-answer",
        "project-setup",
        "ai-slop-cleaner",
        "design-curate",
        "humanize-kor",
        "custom-subagent-create",
        "autonomous-workflow",
        "knowledge-manage",
        "knowledge-capture",
        "prompt-refine",
        "research-best-practices",
        "knowledge-recall",
        "usage-monitor",
        "ship",
        "amend-directive",
        "user-setup",
        "project-transition",
        "product-update",
        "project-refresh",
        "advisor",
        "orchestrator",
        "orchestrator-cloud",
        "overclock",
        "wrap-up",
    }
)


# OV170-292: the one sentence both orchestrator Skills carry, word for word.
ORCHESTRATOR_SINGLE_DIFFERENCE = (
    "orchestrator and orchestrator-cloud differ in one thing only: orchestrator gives every task to a local "
    "worker; orchestrator-cloud gives each task that can run in the cloud to a cloud worker."
)
# A citation of an orchestrator section in orchestrator-cloud: the exact heading in double quotes.
SECTION_CITATION = re.compile(r'"(\d+\. [^"]+)"')

# OV170-434: the one line that turns on an app's goal mode carries one command, one result and one turn limit.
GOAL_LINE = re.compile(
    r"/goal (?P<command>.+) exits 0, or stop after (?:<N>|[1-9]\d*) turns\.(?: (?:<document>|[\w./-]+) describes the work\.)?"
)


def one_condition(line: str) -> bool:
    match = GOAL_LINE.fullmatch(line)
    return match is not None and not re.search(r" exits \d|, | and | or ", match["command"])


def flat_skill(root: Path, name: str) -> str:
    return " ".join((root / name / "SKILL.md").read_text(encoding="utf-8").split())


def numbered_sections(root: Path, name: str) -> list[str]:
    text = (root / name / "SKILL.md").read_text(encoding="utf-8")
    return re.findall(r"^## (\d+\. .+)$", text, flags=re.MULTILINE)


def restated_runs(cloud: str, orchestrator: str, *, words: int = 6) -> list[str]:
    """Runs of `words` consecutive words of orchestrator-cloud that orchestrator also holds.

    The shared single-difference sentence and the quoted section headings are references, not
    restatements, so both are left out.
    """
    own = SECTION_CITATION.sub(" | ", cloud.replace(ORCHESTRATOR_SINGLE_DIFFERENCE, " | ")).split()
    other = orchestrator.replace(ORCHESTRATOR_SINGLE_DIFFERENCE, " | ")
    runs = (" ".join(own[index:index + words]) for index in range(len(own) - words + 1))
    return [run for run in runs if "|" not in run and run in other]


def skill_names(root: Path) -> set[str]:
    return {path.parent.name for path in root.glob("*/SKILL.md")}



def upstream_source_path(source_root: Path, relative: Path) -> Path:
    """The vendored source of a shipped upstream file; `UPSTREAM-SKILL.md` ships `SKILL.md`."""
    if relative.name == "UPSTREAM-SKILL.md":
        relative = relative.with_name("SKILL.md")
    return source_root / relative

class V09HiveSkillProjectionTests(unittest.TestCase):
    def test_current_product_inventory_is_exact_with_source_only_exceptions(self) -> None:
        self.assertEqual(skill_names(SKILL_ROOT), EXPECTED_SKILLS)
        self.assertEqual(skill_names(PLUGIN_ROOT), EXPECTED_SKILLS)
        self.assertEqual(skill_names(TEMPLATE_ROOT), EXPECTED_SKILLS)
        self.assertEqual(skill_names(CLAUDE_TEMPLATE_ROOT), EXPECTED_SKILLS)
        self.assertEqual(
            skill_names(SOURCE_SKILL_ROOT),
            {"autonomous-workflow", "draft-devlog", "orchestrator", "update-summary"},
        )
        for name in ("draft-devlog", "update-summary"):
            source_skill = (SOURCE_SKILL_ROOT / name / "SKILL.md").read_text(
                encoding="utf-8"
            )
            self.assertIn("source-project-only", source_skill)
            self.assertTrue(
                "never enters `harness/`" in source_skill
                or "Do not add it to `harness/`" in source_skill
            )

    def test_each_current_product_skill_is_byte_identical_in_all_projections(self) -> None:
        for name in EXPECTED_SKILLS:
            canonical = (SKILL_ROOT / name / "SKILL.md").read_bytes()
            self.assertEqual(
                (PLUGIN_ROOT / name / "SKILL.md").read_bytes(), canonical, name
            )
            self.assertEqual(
                (TEMPLATE_ROOT / name / "SKILL.md").read_bytes(), canonical, name
            )
            self.assertEqual(
                (CLAUDE_TEMPLATE_ROOT / name / "SKILL.md").read_bytes(), canonical, name
            )

    def test_all_hive_skill_descriptions_start_with_the_canonical_id(self) -> None:
        catalog = yaml.safe_load((SKILL_ROOT / "catalog.yml").read_text(encoding="utf-8"))
        descriptions = {entry["name"]: entry["description"] for entry in catalog["skills"]}
        self.assertEqual(set(descriptions), EXPECTED_SKILLS)
        for name in EXPECTED_SKILLS:
            expected = f"({name})"
            with self.subTest(name=name):
                self.assertTrue(descriptions[name].startswith(expected))
                text = (SKILL_ROOT / name / "SKILL.md").read_text(encoding="utf-8")
                description = next(
                    line.removeprefix("description: ")
                    for line in text.splitlines()
                    if line.startswith("description: ")
                )
                self.assertTrue(description.strip('"').startswith(expected))
                metadata = yaml.safe_load(
                    (SKILL_ROOT / name / "agents" / "openai.yaml").read_text(
                        encoding="utf-8"
                    )
                )
                self.assertTrue(
                    metadata["interface"]["short_description"].startswith(expected)
                )

    def test_catalog_schema_and_ledger_emit_current_names_only(self) -> None:
        catalog = yaml.safe_load((SKILL_ROOT / "catalog.yml").read_text(encoding="utf-8"))
        self.assertEqual({item["name"] for item in catalog["skills"]}, EXPECTED_SKILLS)

        schema = yaml.safe_load(
            (ROOT / "schemas/user-setup.schema.json").read_text(encoding="utf-8")
        )
        self.assertEqual(
            set(schema["$defs"]["skill_name"]["enum"]), EXPECTED_SKILLS
        )

        ledger = yaml.safe_load((SKILL_ROOT / "retired-names.yml").read_text(encoding="utf-8"))
        retired = ledger["retired_names"]
        self.assertTrue(set(retired).isdisjoint(EXPECTED_SKILLS))
        self.assertTrue(set(retired.values()).issubset(EXPECTED_SKILLS))
        self.assertTrue(set(retired).isdisjoint(skill_names(SKILL_ROOT)))

    def test_short_names_keep_the_aigent_hive_provider_namespace(self) -> None:
        for name in EXPECTED_SKILLS:
            text = (SKILL_ROOT / name / "SKILL.md").read_text(encoding="utf-8")
            self.assertIn(f"name: {name}", text)
            self.assertNotIn("name: hive-", text)
        catalog = (ROOT / "docs/skills.md").read_text(encoding="utf-8")
        self.assertIn("$aigent-hive:<Skill 이름>", catalog)

    def test_user_setup_keeps_the_bilingual_response_language_contract(self) -> None:
        text = (SKILL_ROOT / "user-setup/references/language.md").read_text(encoding="utf-8")
        for expected in (
            "## Response language contract",
            "ASD-STE100 Simplified Technical English",
            "Translate meaning rather than English word order.",
            "mixed Korean-English compounds",
            "benign한 source claim ID",
            "원본 지식 항목 식별자",
        ):
            self.assertIn(expected, text)

    def test_skills_check_before_reporting_a_missing_source(self) -> None:
        """OV170-183 (decision 36): orchestrator and usage-monitor name the paths checked before a "missing"."""
        orchestrator = " ".join((SKILL_ROOT / "orchestrator/SKILL.md").read_text(encoding="utf-8").split())
        self.assertIn("Before calling a source or capability missing, check host tools (deferred too), "
                      "CLI help, hook and status-line fields and docs; name them.", orchestrator)
        control = " ".join((SKILL_ROOT / "usage-monitor/references/control.md").read_text(encoding="utf-8").split())
        boundaries = control.split("## Boundaries detail", 1)[1]
        self.assertIn("Before reporting that a usage source or capability is missing, check host tools", boundaries)
        self.assertIn("report the result's `basis` as given.", boundaries)
        for root in (ROOT / "harness/plugins/aigent-hive/skills",
                     ROOT / "harness/template/.claude/skills",
                     ROOT / "harness/template/.agents/skills"):
            for relative in ("orchestrator/SKILL.md", "usage-monitor/references/control.md"):
                self.assertEqual((root / relative).read_bytes(), (SKILL_ROOT / relative).read_bytes(),
                                 f"{root}/{relative}")

    def test_usage_monitor_core_stays_short_and_names_its_detail_sections(self) -> None:
        # OV160-008: whitespace word count of the whole SKILL.md, as `wc -w` measures it.
        core = (SKILL_ROOT / "usage-monitor/SKILL.md").read_text(encoding="utf-8")
        self.assertLessEqual(len(core.split()), 500)
        details = (SKILL_ROOT / "usage-monitor/references/control.md").read_text(encoding="utf-8")
        headings = {line[3:] for line in details.splitlines() if line.startswith("## ")}
        for section in (
            "Target and policy",
            "Automatic-dispatch preflight",
            "Setup and manual inspection",
            "Boundaries detail",
            "Windows midway monitor",
        ):
            self.assertIn(f"*{section}*", core)
            self.assertIn(section, headings)
        for rule in (
            "Never guess a percentage",
            "Never install a fallback without explicit current-action acceptance",
            "never raw prompts or credentials",
            "never stops a session or refuses work the user asked for",
        ):
            self.assertIn(rule, " ".join(core.split()))

    def test_setup_routers_use_one_cli_state_and_no_duplicate_questionnaire(self) -> None:
        for name in ("user-setup", "project-setup"):
            text = (SKILL_ROOT / name / "SKILL.md").read_text(encoding="utf-8")
            self.assertIn("--show", text)
            self.assertIn("--summary --output json", text)
            self.assertIn("hidden tool", text.lower())
            self.assertIn("user terminal", text.lower())
            self.assertIn("--input-channel agent", text)
            self.assertNotIn("## Setup Question Sequence", text)
            self.assertNotIn("## Required order", text)
            self.assertIn("you, the AI agent", text)
            self.assertIn("optional", text)
            self.assertNotIn("give this one command", text)
            self.assertNotIn("repeated AI questions", text)
        project = (SKILL_ROOT / "project-setup/SKILL.md").read_text(encoding="utf-8")
        for required in ("--scope user --user-root", "one question per message", "scan before deciding",
                         "ask the user to confirm with your evidence", "--input-channel agent --apply",
                         "No capability file is needed", "never fabricate one", "Never invent roles"):
            self.assertIn(required, " ".join(project.split()))
        self.assertNotIn("--capabilities <trusted-capabilities-file>", project)
        self.assertIn("never skips this interview", " ".join(project.split()))
        self.assertNotIn('"set it up for me"', project)
        self.assertIn("project_state", project)
        user = (SKILL_ROOT / "user-setup/SKILL.md").read_text(encoding="utf-8")
        self.assertIn("one personal preference per message", " ".join(user.split()))
        self.assertIn("never invent them", " ".join(user.split()))
        questions = (SKILL_ROOT / "user-setup/references/questions.md").read_text(encoding="utf-8")
        self.assertIn("--question", questions)
        self.assertNotIn("Enabled (recommended)", questions)
        self.assertNotIn("Expedited setup enables protection", questions)
        for reference in ("advanced-setup.md", "directive-recovery.md", "structured-choices.md"):
            source = (SKILL_ROOT / "project-setup/references" / reference).read_bytes()
            for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
                self.assertEqual((destination / "project-setup/references" / reference).read_bytes(), source)
        recovery = (SKILL_ROOT / "project-setup/references/directive-recovery.md").read_text(encoding="utf-8")
        self.assertIn("exact preview", recovery)
        self.assertIn("Antigravity context recovery is unavailable", recovery)
        self.assertIn("4,096 UTF-8 byte limit", recovery)

    def test_a_discord_question_is_named_and_is_never_an_approval(self) -> None:
        # OV170-417: both Skills say when to ask on Discord and that its answer approves nothing.
        for name, limit in (("autonomous-workflow", "answer never approves anything"),
                            ("orchestrator", "Its answer is no approval")):
            text = " ".join((SKILL_ROOT / name / "SKILL.md").read_text(encoding="utf-8").split())
            self.assertIn("`hive discord ask`", text)
            self.assertIn("`hive discord wait`", text)
            self.assertIn(limit, text)

    def test_autonomous_workflow_product_body_matches_the_source_project_copy(self) -> None:
        source = (ROOT / ".agents/skills/autonomous-workflow/SKILL.md").read_bytes()
        self.assertEqual((SKILL_ROOT / "autonomous-workflow" / "SKILL.md").read_bytes(), source)
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertEqual((destination / "autonomous-workflow" / "SKILL.md").read_bytes(), source)
        text = source.decode("utf-8")
        for rule in ("Never stop midway to ask", "Ask once, at the end", "Approval-required actions stay"):
            self.assertIn(rule, text)
        flat = " ".join(text.split())
        for rule in (
            "Never wait without a wake-up.",
            "start one background command that blocks until that job ends",
            "so its end wakes this session again, and never poll.",
            "rerun jobs the host cancelled for lack of capacity, start a new watch and wait again",
            "When everything passes or only the user can unblock it, end the stage as rule 4 says.",
        ):
            self.assertIn(rule, flat)

    def test_a_returning_user_can_open_the_questions_before_the_end(self) -> None:
        """OV170-460: "ask me" asks at once, "show me" only lists, and neither stops the work."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            body = " ".join((root / "autonomous-workflow/SKILL.md").read_text(encoding="utf-8").split())
            for rule in (
                "Only their own explicit words count",
                '**"Ask me the questions": ask at once**',
                "every question open at that moment, workers' questions too",
                "start what they unblock, and go on alone as before",
                '**"Show me the questions": only list them**',
                "Do not call the question tool, wait for an answer or stop working",
                "is not asked again at the end",
                "a user who asks for the open questions (rule 4)",
            ):
                self.assertIn(rule, body)
            orchestrator = " ".join((root / "orchestrator/SKILL.md").read_text(encoding="utf-8").split())
            self.assertIn("or the user tells you to ask or show the open questions", orchestrator)

    def test_autonomous_workflow_sets_one_end_condition_and_uses_the_goal_mode_of_the_app(self) -> None:
        """OV170-434: sentences only; what an agent really does is checked by the runs of OV170-439."""
        roots = (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT)
        relative = "autonomous-workflow/references/goal-mode.md"
        details = (SOURCE_SKILL_ROOT / relative).read_bytes()
        for root in roots:
            self.assertEqual((root / relative).read_bytes(), details, root)
        body = (SKILL_ROOT / "autonomous-workflow/SKILL.md").read_text(encoding="utf-8")
        flat = " ".join(body.split())
        start = flat.split("## Then set the end condition and goal mode", 1)[1].split("## Rules", 1)[0]
        rules = flat.split("## Rules", 1)[1].split("## Limits autonomy does not remove", 1)[0]
        reference = " ".join(details.decode("utf-8").split())
        for text, rule in (
            # The end condition.
            (start, "Before the first change, write one line: **one check command, its expected result and a turn "
                    "limit** (default 20)."),
            (start, "Join several checks into one command; no wide condition"),
            (start, "If no check fits, propose a small one first."),
            (start, "[details](references/goal-mode.md)); without one, these rules alone apply"),
            # Each app.
            (start, "**Codex:** call `create_goal` yourself; if an unfinished goal exists, check that one instead."),
            (start, "**Claude Code:** you cannot turn it on. In your first reply show this line for the user to send "
                    "once, and keep working even if they never do:"),
            (start, "**Antigravity:** show the same line, only in a conversation a person opened."),
            (reference, "It fails while an unfinished goal exists: read that one with `get_goal`."),
            (reference, "the desktop app is documented but unconfirmed"),
            (reference, "Documented only, never seen in a run."),
            (reference, "Goal mode changes no permission"),
            # Questions and failed Hive commands.
            (rules, "while a goal runs it only wastes turns and can end the goal as `blocked`"),
            (rules, "If a required Hive command fails, log it, go on with all that does not depend on it and report "
                    "it at the end; secret, safety and approval rules get no exception."),
            # A blocked goal.
            (rules, 'A `blocked` goal is never "done": finish the rest in the turn that brings the answer, and say '
                    "that only the user can turn automatic continuation back on."),
            (reference, "Codex `blocked` means unfinished, even when `codex exec` exits 0."),
            # The last check.
            (rules, "After your last change run the check command yourself and report its exit code; an older result "
                    "or the app's own verdict proves nothing."),
            (rules, 'If you would still do something in scope were the user to say only "continue", do it first.'),
            (rules, "At the turn limit, report the work as unfinished."),
            (rules, "the exit code from rule 7, and all that failed or is undone, skipped or unverified;"),
            # Waiting.
            (rules, "Then write one line: what you wait for and your next action."),
            (reference, "| Claude Code | A background command that ends with the job, or `/loop`"),
            (reference, "| Codex | A foreground command that blocks until the job ends |"),
            (reference, "| Antigravity | Only the waiting the app itself offers |"),
        ):
            with self.subTest(rule=rule):
                self.assertIn(rule, text)

    def test_the_prepared_goal_line_has_exactly_one_condition(self) -> None:
        """OV170-434: a line with a second condition kept the judge refusing after the check had passed."""
        body = (SKILL_ROOT / "autonomous-workflow/SKILL.md").read_text(encoding="utf-8")
        prepared = re.findall(r"`(/goal [^`]+)`", body)
        self.assertEqual(
            prepared, ["/goal <command> exits 0, or stop after <N> turns. <document> describes the work."]
        )
        self.assertTrue(one_condition(prepared[0]))
        reference = (SKILL_ROOT / "autonomous-workflow/references/goal-mode.md").read_text(encoding="utf-8")
        good, bad = reference.split("\nGood:\n", 1)[1].split("\n## ", 1)[0].split("\nBad, ", 1)
        good_lines, bad_lines = (re.findall(r"^- `(/goal [^`]+)`$", part, flags=re.MULTILINE) for part in (good, bad))
        self.assertEqual((len(good_lines), len(bad_lines)), (2, 3))
        for line in good_lines:
            with self.subTest(good=line):
                self.assertTrue(one_condition(line))
        for line in (
            *bad_lines,
            "/goal python check.py exits 0.",
            "/goal python check.py exits 0, or stop after 20 turns. TASK.md describes the work and its rules hold.",
        ):
            with self.subTest(bad=line):
                self.assertFalse(one_condition(line))

    def test_autonomous_workflow_decides_logs_and_asks_only_at_the_end_of_the_stage(self) -> None:
        """OV170-290: obvious choices are taken and logged, the rest waits for the end, one question channel."""
        text = " ".join((SKILL_ROOT / "autonomous-workflow" / "SKILL.md").read_text(encoding="utf-8").split())
        for rule in (
            # Three classes of decision, and what "obvious" means.
            "**Obvious: choose it, record it, continue.**",
            "one option is clearly best and it is reversible, inside the rules, costs no money, touches no "
            "security boundary and is not marked approval-required",
            "**The user's decision, but other work remains: postpone it to the end of the stage.**",
            "every choice about money, security, an irreversible step or an approval-required action",
            "Take a safe provisional path if one exists, and keep doing everything that does not depend on the answer",
            "**A serious blocker: ask now.** Only a blocker that stops all later work counts.",
            # OV170-327: self-check before a question, and one approval covers its repeats.
            "**Check yourself right before every question.**",
            "The question tool halts the whole session until the user answers, so mid-stage call it only for this, the request check above, and a user who asks for the open questions (rule 4).",
            "it is a decision, not a question: decide and log it",
            "never makes money, security, irreversible steps or product direction yours to decide",
            "**An approval covers its repeats:**",
            "for the same purpose, on the same target, at equal or lower risk",
            "Ask again when the action, target or risk changes.",
            "approve per version, such as a stable release, is never a repeat",
            # OV170-339: the repeat rule belongs to this Skill alone and needs the user's own words.
            "only while this Skill is active, when the user already approved an action in this session, in their own "
            "message or answer",
            "observed quota exhaustion, unless the user says to go on",
            # Four-part decision log that survives compaction, with a place on every host.
            "four things: the question, the options, the option chosen and why",
            "the scratchpad folder Claude Code names, the conversation's artifact folder in Antigravity, or, in "
            "Codex and any host that names no such folder, a new folder for this task in the system temporary folder",
            "read it again after a compaction, never commit it, and put no secret in it",
            # End-of-stage timing, once.
            "runs from a clear request until nothing is left that you can do alone",
            "the decision log, one line per choice with its four parts",
            "Show the log and the full questions once, not every turn",
            # Question tool only.
            "**Ask only through the host's question tool.**",
            "Claude Code `AskUserQuestion`, Codex `request_user_input` or Antigravity `ask_question`",
            "A question written as closing text, or placed only in a host's end-of-turn summary box or buttons, "
            "does not count",
            "Only when the host offers no question tool in this session, write numbered options",
            "Give two to four concrete options per question, recommended option first",
            "Each question stands alone",
            # Persistence and unclear goals.
            "Be persistent by default: work until the goal is met",
            "first do your own remaining work",
            'only reports "waiting" or "nothing new" is not a valid stop unless a wake-up is armed and none of '
            "your own work remains",
            "keep asking until it is clear, and offer two to four candidate goals as options",
            # Approval stays gated but follows the same timing.
            "ask for each approval as a choice question at the end of the stage, or at once when it blocks all later work",
        ):
            with self.subTest(rule=rule):
                self.assertIn(rule, text)
        orchestrator = " ".join((SKILL_ROOT / "orchestrator" / "SKILL.md").read_text(encoding="utf-8").split())
        for rule in (
            "In the Claude desktop app a turn started by an automated event (worker notice) cannot start a session, "
            "and Remote Control hides the fallback card",
            "in user-started turns start every ready task up to the cap; leave no slot for later",
            "If nothing needs the user, send only that line.",
            "an approval-required step goes in its report as a choice question",
            "Workers report choices and postponed questions; show both once at the end",
        ):
            with self.subTest(rule=rule):
                self.assertIn(rule, orchestrator)
        rust = (ROOT / "crates/hive-cli/src/user_directives.rs").read_text(encoding="utf-8")
        self.assertIn("ask for approval right away (in autonomous work, once nothing else is left to do alone)", rust)
        self.assertIn("바로(자율 진행 중에는 혼자 할 일이 끝난 뒤) 선택형 질문으로", rust)
        for path in ("harness/directives/00-project-harness.md", "harness/template/.agents/directives/00-project-harness.md"):
            directive = " ".join((ROOT / path).read_text(encoding="utf-8").split())
            self.assertIn("In autonomous work ask when nothing else is left to do alone, or at once if it blocks "
                          "all later work.", directive, path)
            self.assertIn("or as numbered options only when the host has none", directive, path)

    def test_orchestrator_product_body_matches_the_source_copy_and_carries_worker_rules(self) -> None:
        """OV170-158: one orchestrator body for the product and this source repository."""
        source = (SOURCE_SKILL_ROOT / "orchestrator" / "SKILL.md").read_bytes()
        self.assertEqual((SKILL_ROOT / "orchestrator" / "SKILL.md").read_bytes(), source)
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertEqual((destination / "orchestrator" / "SKILL.md").read_bytes(), source)
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT):
            self.assertEqual(
                {path.relative_to(root / "orchestrator").as_posix() for path in (root / "orchestrator").rglob("*") if path.is_file()},
                {"SKILL.md", "agents/openai.yaml", "references/worker-sessions.md"},
            )
        self.assertEqual(
            sorted(path.name for path in (CLAUDE_TEMPLATE_ROOT / "orchestrator").iterdir()), ["SKILL.md", "references"]
        )
        details = (SOURCE_SKILL_ROOT / "orchestrator/references/worker-sessions.md").read_bytes()
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertEqual((root / "orchestrator/references/worker-sessions.md").read_bytes(), details, root)
        flat = " ".join(source.decode("utf-8").split())
        brief = flat.split("## 4. Brief", 1)[1].split("## 5.", 1)[0]
        for rule in (
            "Every brief also carries the wake rule",
            "a background command that blocks until the job ends is armed",
            "reruns jobs cancelled for lack of capacity",
            "Every brief also carries the no-delegation rule",
            "\"you are a worker; launch no workers\"",
        ):
            self.assertIn(rule, brief)
        for rule in ("hive session slot", "hive roster models", "terms-unverified", "No Hive envelope, receipt or exactly-once claim"):
            self.assertIn(rule, flat)
        self.assertLessEqual(len(source.splitlines()), 120)

    def test_orchestrator_checks_the_fit_before_it_starts_workers(self) -> None:
        """OV170-462: no blind parallel work; a poor fit is advised against and asked once."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            body = " ".join((root / "orchestrator/SKILL.md").read_text(encoding="utf-8").split())
            self.assertLess(body.index("**Check the fit first, also when the user calls this Skill by name.**"),
                            body.index("## 2. What you do yourself"))
            self.assertIn("start nothing yet: say that you advise against `orchestrator` here and why, then ask once", body)
            self.assertIn("references/worker-sessions.md#fit-check", body)
            details = (root / "orchestrator/references/worker-sessions.md").read_text(encoding="utf-8")
            section = " ".join(details.split("## Fit check", 1)[1].split("\n## ", 1)[0].split())
            for rule in (
                "Judge this before `takeover`, a claim or a start",
                "need no result of each other and do not rewrite the same code",
                "the cap is a limit, not a goal",
                "also while `autonomous-workflow` is active",
                "Options: work in this one session (recommended); use `orchestrator` anyway",
                "the user did not call this Skill, just work alone; ask nothing",
                "are not asked again",
            ):
                self.assertIn(rule, section)

    def test_one_open_question_never_stops_the_other_work(self) -> None:
        """OV170-466: "nothing is ready" is a checked number, and an away user's question holds no session."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            texts = {
                name: " ".join((root / name).read_text(encoding="utf-8").split())
                for name in ("orchestrator/SKILL.md", "orchestrator/references/worker-sessions.md",
                             "autonomous-workflow/SKILL.md", "autonomous-workflow/references/goal-mode.md")
            }
            for name, rule in (
                ("orchestrator/SKILL.md", "stops only its own item, and only their words end it"),
                ("orchestrator/SKILL.md", "references/worker-sessions.md#stop-conditions"),
                ("orchestrator/references/worker-sessions.md", "Words alone hold nothing back."),
                ("orchestrator/references/worker-sessions.md", "**It outranks every general rule and wish**"),
                ("orchestrator/references/worker-sessions.md", "Your announcement changes nothing, and silence is no consent."),
                ("orchestrator/references/worker-sessions.md", "**It stops only its own item.**"),
                ("orchestrator/references/worker-sessions.md", "Work you can do yourself is never refused: do it."),
                ("autonomous-workflow/references/goal-mode.md", "work you can do yourself is never refused"),
                ("orchestrator/references/worker-sessions.md", "A general wish that came later does not end it"),
                ("orchestrator/references/worker-sessions.md", "Write `- problem <id>: <what was found>` for each problem"),
                ("orchestrator/references/worker-sessions.md", "After each compaction Hive tells how many it counted"),
                ("orchestrator/references/worker-sessions.md", "Put off nothing in the decision log alone"),
                ("autonomous-workflow/SKILL.md", "**A stop condition the user set outranks these rules**, also the self-check below."),
                ("orchestrator/SKILL.md", "references/worker-sessions.md#open-work-record"),
                ("orchestrator/SKILL.md", "references/worker-sessions.md#questions-while-the-user-is-away"),
                ("orchestrator/SKILL.md", "open no question tool; it blocks messages"),
                ("orchestrator/references/worker-sessions.md", "## Open work record"),
                ("orchestrator/references/worker-sessions.md", "A question holds only the items that name it."),
                ("orchestrator/references/worker-sessions.md", "a tidier order is no such condition"),
                ("orchestrator/references/worker-sessions.md", "hive run open-work --plan <plan file or folder> --record <file>"),
                ("orchestrator/references/worker-sessions.md", "neither you nor the guide session"),
                ("orchestrator/references/worker-sessions.md", "Ask only after the checks a question rests on have ended."),
                ("autonomous-workflow/SKILL.md", "let a command and not your memory decide what is left"),
                ("autonomous-workflow/SKILL.md", "with a plan file, `hive run open-work` must exit 0"),
                ("autonomous-workflow/SKILL.md", "**An open question tool cuts the session off**"),
                ("autonomous-workflow/SKILL.md", "open the tool with all of them as soon as the user writes"),
                ("autonomous-workflow/references/goal-mode.md", "hive run open-work --plan <file or folder> --record <file>"),
                ("autonomous-workflow/references/goal-mode.md", "The user is away and nothing can arrive any more"),
            ):
                with self.subTest(root=root, rule=rule):
                    self.assertIn(rule, texts[name])

    def test_a_long_command_hands_over_to_one_independent_session(self) -> None:
        """OV170-458: automatic handover, a top-level session, and never two commanders at once."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            body = " ".join((root / "orchestrator/SKILL.md").read_text(encoding="utf-8").split())
            self.assertIn("After 10 compactions [hand command over](references/worker-sessions.md#handing-over-command) "
                          "unasked, at a calm point, to a new independent session, never a side session of yours; "
                          "it archives the old ones.", body)
            self.assertIn("reuse it; only a handover replaces it", body)
            self.assertIn("[time limit](references/worker-sessions.md#long-background-jobs)", body)
            details = (root / "orchestrator/references/worker-sessions.md").read_text(encoding="utf-8")
            jobs = " ".join(details.split("## Long background jobs", 1)[1].split("\n## ", 1)[0].split())
            for rule in ("at most 60 minutes unless the brief names a longer one", "quiet for 40 minutes gets one look"):
                self.assertIn(rule, jobs)
            section = " ".join(details.split("## Handing over command", 1)[1].split("\n## ", 1)[0].split())
            steps = [
                "Start the new session at the top level, not as a side session of yours",
                "call `detach_session` with its ID",
                "starts its own guide session",
                'sends you "read" with its first three tasks',
                'Answer "handed over"',
                "runs `takeover` with `--previous-owner-ended`",
                "Only when none is missing it tells the old guide session to stop",
                "Then it archives the old guide session, the old command session",
            ]
            places = [section.index(step) for step in steps]
            self.assertEqual(places, sorted(places), root)
            for rule in (
                "Two sessions never command at once",
                "no worker runs and no merge, release or installation is half done",
                "it writes nothing before step 4",
                "Never claim a worker slot for it",
                "the line `hive-slot: read-only`",
                'No "handed over" means you still command',
                "Do not retry, word it differently or ask another session to do it",
                "Hosts that cannot open a session of its own",
                "never an approval",
                "From the 8th on, start no new worker. From the 10th on, hand over",
                "to tell, shown, answered, passed on",
                "corrects it with `set_session_title`",
                "one that runs, waits for the user or has unsaved or unpushed work in its folder stays",
                "never delete one, and leave sessions of other projects and other commanders alone",
                "Hive cannot archive for them",
            ):
                self.assertIn(rule, section)

    def test_orchestrator_keeps_workers_local_and_cloud_work_needs_orchestrator_cloud(self) -> None:
        """OV170-236: orchestrator never starts cloud sessions; orchestrator-cloud is explicit-only."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            orchestrator = " ".join((root / "orchestrator" / "SKILL.md").read_text(encoding="utf-8").split())
            for rule in (
                "as local sessions on this computer",
                "`start_session` with a local target",
                "never a cloud session, cloud scheduled task or cloud-agent issue",
                "the user calls `orchestrator-cloud` for those",
                # OV170-262, amended 2026-12-24: every turn ends with progress as a percentage.
                "End every turn, wake-up turns and turns with no merge too, by reporting plan progress as "
                '"63% (24/38)" and the biggest item left.',
                # OV170-265: the commanding session coordinates every other live session of the project.
                "When another live session commands, ask the user once whether command moves here; if not, work alone",
                "it confirmed it stopped commanding; then send its workers their new tickets",
                "Message each live session of this project outside the record: you coordinate now; ask its task, branch and files",
                "Agree scopes so no two edit the same files; merges and new tasks go through you",
                "its user's words win: never stop, archive or edit it",
                "keep workers off its files and tell the user",
                # OV170-266: a background command, not the model, looks for new sessions.
                "keep a background `hive session slot watch` armed: it looks every 60 seconds without model use",
                "run `--once` each pass",
                # OV170-263 (OT-6), OV170-386: the desktop app keeps its own title, so the takeover's
                # answer tells the session to rename itself; the Skill points at that answer.
                "The answer of `takeover` (section 5) says what to do about your session title (`next_action`, "
                "`data.session_title`): in the Claude desktop app put `[orchestrator] ` first with the tool it "
                "names, before any other step. A short name for the work may follow",
                "Run `status`, then `takeover`, and do the title step in its answer at once",
                # OV170-333: a name the user set changes only with the app's approval.
                "The app asks the user before replacing a name they set; if refused, never retry",
                # OV170-247: the Claude hook refuses a worker start without a ticket; claim and retry.
                "A worker's brief must carry its ticket; one that writes nothing, the line `hive-slot: read-only`",
                "refuses a start with neither (`hive.slot-ticket-required`): claim, add the ticket, start again",
            ):
                self.assertIn(rule, orchestrator)
        body = (SKILL_ROOT / "orchestrator-cloud" / "SKILL.md").read_bytes()
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertEqual((destination / "orchestrator-cloud" / "SKILL.md").read_bytes(), body)
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT):
            self.assertEqual(
                {path.relative_to(root / "orchestrator-cloud").as_posix() for path in (root / "orchestrator-cloud").rglob("*") if path.is_file()},
                {"SKILL.md", "agents/openai.yaml"},
            )
        self.assertEqual([path.name for path in (CLAUDE_TEMPLATE_ROOT / "orchestrator-cloud").iterdir()], ["SKILL.md"])
        metadata = (SKILL_ROOT / "orchestrator-cloud" / "agents" / "openai.yaml").read_bytes()
        self.assertIn(b"allow_implicit_invocation: false", metadata)
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT):
            self.assertEqual((destination / "orchestrator-cloud" / "agents" / "openai.yaml").read_bytes(), metadata)
        flat = " ".join(body.decode("utf-8").split())
        for rule in (
            "Use only when the user explicitly calls orchestrator-cloud or asks for cloud workers in the current message",
            "never infer it from parallel work, speed, or a large backlog",
            # OV170-292: the explicit call stays the only way in, for one run.
            "Start only when the user explicitly called `orchestrator-cloud` or asked for cloud workers in the "
            "current message",
            "A request to orchestrate, to work in parallel or to hurry is not such a call",
            "The call covers this run only. The next orchestration request is local again.",
            "a worker starts no worker, local or cloud",
            "follow every section there",
            "`start_session` with `target: \"cloud\"`",
            "Cloud and local workers share one slot record and one cap",
            "Never fall back silently",
        ):
            self.assertIn(rule, flat)
        # OV170-292 raised the bound from 60: the body now holds what a cloud worker cannot do.
        self.assertLessEqual(len(body.splitlines()), 70)

    def test_orchestrator_cloud_cites_every_orchestrator_section_by_its_exact_heading(self) -> None:
        """OV170-292: a renamed, removed or added orchestrator section fails until orchestrator-cloud follows."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            with self.subTest(root=root.relative_to(ROOT).as_posix()):
                headings = numbered_sections(root, "orchestrator")
                self.assertGreaterEqual(len(headings), 7)
                self.assertEqual(len(headings), len(set(headings)))
                cloud = flat_skill(root, "orchestrator-cloud")
                self.assertIn("Read [orchestrator](../orchestrator/SKILL.md) now and follow every section there as written", cloud)
                cited = set(SECTION_CITATION.findall(cloud))
                # A heading orchestrator-cloud refers to must still exist in orchestrator, letter for letter.
                self.assertEqual(cited - set(headings), set())
                # A section added to orchestrator must be cited too, so none applies only by chance.
                self.assertEqual(set(headings) - cited, set())

    def test_orchestrator_cloud_differs_from_orchestrator_only_in_the_launch_place(self) -> None:
        """OV170-292: orchestrator-cloud refers to orchestrator rules; it never restates or contradicts them."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            self.assertIn(ORCHESTRATOR_SINGLE_DIFFERENCE, flat_skill(root, "orchestrator"), root)
        orchestrator = flat_skill(SKILL_ROOT, "orchestrator")
        details = " ".join(
            (SKILL_ROOT / "orchestrator/references/worker-sessions.md").read_text(encoding="utf-8").split()
        )
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            with self.subTest(root=root.relative_to(ROOT).as_posix()):
                cloud = flat_skill(root, "orchestrator-cloud")
                self.assertIn(ORCHESTRATOR_SINGLE_DIFFERENCE, cloud)
                # Its own sections cover the launch place only; a section for slots, models, briefs,
                # usage, merges or retries would be a second copy of an orchestrator rule.
                text = (root / "orchestrator-cloud" / "SKILL.md").read_text(encoding="utf-8")
                self.assertEqual(
                    re.findall(r"^## (.+)$", text, flags=re.MULTILINE),
                    ["When this applies", "Cloud first", "Cloud launch", "What a cloud worker cannot do", "No cloud route"],
                )
                # No copied wording.
                self.assertEqual(restated_runs(cloud, orchestrator), [])
                self.assertEqual(restated_runs(cloud, details), [])
                # No orchestrator command, option, result code or tool name: a code span the two bodies
                # share is a restated rule, except the two Skill names and the session tool.
                spans = set(re.findall(r"`([^`]+)`", cloud))
                shared = spans & set(re.findall(r"`([^`]+)`", orchestrator))
                self.assertEqual(shared - {"orchestrator", "orchestrator-cloud", "start_session"}, set())
                self.assertEqual({span for span in spans if span.startswith(("hive ", "hive.", "--"))}, set())
                # No number of its own: caps, percentages, waits and retry counts belong to orchestrator.
                self.assertEqual(re.findall(r"\S*\d\S*", SECTION_CITATION.sub(" ", cloud)), [])
                # No sentence that sets itself above orchestrator or drops local workers.
                for claim in ("not on this computer", "instead of orchestrator", "replaces orchestrator",
                              "overrides orchestrator", "no local worker", "never a local worker"):
                    self.assertNotIn(claim, cloud.casefold())
                for rule in (
                    "This Skill repeats none of those rules, so it cannot fall behind them",
                    "If a line here seems to disagree with orchestrator on anything else, orchestrator wins",
                    "give it to a local worker in the same run, started exactly as orchestrator says",
                    "Such a task then runs on a local worker only when orchestrator allows a local worker for it now",
                ):
                    self.assertIn(rule, cloud)

    def test_orchestrator_cloud_restatement_check_catches_a_copied_rule(self) -> None:
        """OV170-292: the check itself fails on a copied orchestrator sentence."""
        orchestrator = flat_skill(SKILL_ROOT, "orchestrator")
        cloud = flat_skill(SKILL_ROOT, "orchestrator-cloud")
        copied = cloud + " After a merge the documentation worker goes first."
        self.assertEqual(restated_runs(cloud, orchestrator), [])
        self.assertNotEqual(restated_runs(copied, orchestrator), [])

    def test_orchestrator_collects_worker_questions_and_decides_only_under_autonomous_workflow(self) -> None:
        """OV170-293: the user answers in the commanding session; the commander answers only in autonomous mode."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            text = flat_skill(root, "orchestrator")
            duties = text.split("## 2. What you do yourself", 1)[1].split("## 3.", 1)[0]
            brief = text.split("## 4. Brief", 1)[1].split("## 5.", 1)[0]
            for rule in (
                # Watching: every wake looks at questions and stopped workers, not only progress.
                "At every wake check each worker for open questions and for a stop waiting for input, not only progress.",
                "Answer pure fact lookups (a file's place, a PR's state) yourself: they are not decisions.",
                "If the host cannot message a worker, answer in its next brief.",
                # Default mode: the user decides, in one place, through the question tool.
                "Default, manual control: never decide for the user, who manages only this session.",
                "Make each question stand alone, name its worker and task, and batch all workers' questions in one "
                "question tool call (`AskUserQuestion`, `request_user_input`, `ask_question`; else numbered options)",
                "at once if a worker can do nothing without the answer, else when the user next speaks. Relay answers.",
                # Autonomous mode: only together with autonomous-workflow, with every answer logged.
                "Only while `autonomous-workflow` is also active, answer them yourself by its three classes; "
                "otherwise the default applies.",
                "What it keeps for the user waits for the end of the stage unless it blocks all later work or the user tells you to ask or show the open questions.",
                "Log each answer: worker and task, question, options, choice, reason.",
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, duties)
            for rule in (
                "Every brief also carries the question rule: never ask the user or open a question tool in the "
                "worker session; it blocks where nobody looks.",
                "Send the question, options and own pick to the commander (message, else report) and continue on a "
                "safe provisional path.",
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, brief)
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            self.assertIn(
                "A worker session puts both in its report to the commanding session instead. It sends a serious "
                "blocker there at once and never asks the user itself.",
                flat_skill(root, "autonomous-workflow"),
            )
        workflow = " ".join(
            (ROOT / ".agents/directives/references/development-workflow.md").read_text(encoding="utf-8").split()
        )
        self.assertIn("sends its questions to the commanding session, never to the user", workflow)
        self.assertNotIn("asks its questions in its own session", workflow)

    def test_orchestrator_cloud_titles_sessions_and_takes_questions_from_pull_request_comments(self) -> None:
        """OV170-293: a cloud session is recognizable by its title and is answered on its PR."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            text = flat_skill(root, "orchestrator-cloud")
            launch = text.split("## Cloud launch", 1)[1].split("## What a cloud worker cannot do", 1)[0]
            limits = text.split("## What a cloud worker cannot do", 1)[1].split("## No cloud route", 1)[0]
            with self.subTest(root=root.relative_to(ROOT).as_posix()):
                self.assertIn("always a title that begins with `[cloud] `", launch)
                self.assertIn("A message may not reach it, and its report may never arrive.", limits)
                self.assertIn("It posts each question, with options and its own pick, and its full report as PR "
                              "comments, and goes on with a safe choice meanwhile.", limits)
                self.assertIn("At every wake read the PR, its checks and comments yourself, never wait for a "
                              'notice, and answer in a PR comment by "2. What you do yourself".', limits)

    def test_orchestrator_fills_every_free_slot_from_a_computed_ready_set(self) -> None:
        """OV170-294 (rules C, E, F): the ready set is computed, slots never stay empty on a guess, and it shows."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            text = flat_skill(root, "orchestrator")
            duties = text.split("## 2. What you do yourself", 1)[1].split("## 3.", 1)[0]
            slots = text.split("## 5. Slots and ledger", 1)[1].split("## 6.", 1)[0]
            for section, rule in (
                # C: every open item is sorted from the plan files, with one exact meaning of "ready".
                (slots, 'at start, every wake and before any rest or "waiting 0", `hive run open-work` computes it '
                        "from the plan files, not memory: an item is ready unless a condition it can check holds"),
                (slots, "Report its numbers, not yours. No rest without exit 0, unless all that is left needs a worker you were refused."),
                (slots, "Fill every free slot up to the cap with ready tasks at once, overclock on or off"),
                (slots, "Tasks that unblock others go first."),
                # C: the closed list of reasons; a possible file conflict is not on it.
                (slots, "While a slot is free, a ready task waits only for these reasons, stated each time: a running "
                        "task heavily rewrites the same core logic; another live session keeps its files; a measured "
                        "disk or usage limit or spent run budget; the host cannot start a session in this turn."),
                (slots, '"Files might conflict" is no reason: settle at merge or stack PRs.'),
                # E: a measured worker folder, never an estimate; the floor and the unmeasured stop stay.
                (slots, "Measure, never estimate: keep at least 10% of the drive free by the real size of a built "
                        "worker folder."),
                (slots, "If unmeasurable, say so and add workers one by one."),
                (slots, "Free space unmeasured: start nothing, say why (`hive.disk-floor`, "
                        "`hive.disk-unmeasured`)."),
                # OV170-329: only measured usage holds a worker back.
                (slots, "Usage unmeasured never blocks: just `claim`."),
                # F: the every-turn line carries the counts, and waiting work stands out.
                (duties, 'Add the counts of `hive run open-work` (section 5).'),
                (duties, "Ready work that does not run goes first, bold, with the refusal that holds it."),
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, section)

    def test_orchestrator_keeps_user_only_steps_in_one_guide_session(self) -> None:
        """OV170-294 (maintainer, 2026-12-24): hands-on steps go to one reused session, decisions stay."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            duties = flat_skill(root, "orchestrator").split("## 2. What you do yourself", 1)[1].split("## 3.", 1)[0]
            for rule in (
                "Steps only the user can do (a login, a key, a check on another computer or app): never write that "
                "guide here; it clutters this chat and your updates push it out of sight.",
                "Keep one session titled `> USER HERE <` (brief line `hive-slot: read-only`) and reuse it; "
                "only a handover replaces it.",
                "It writes the guide in easy steps, takes the user's results and passes them to you; it never has a "
                "secret (key, token) pasted into chat.",
                "Decisions and worker questions stay here.",
                "If the host cannot start a session, write the guide to one file and give its path.",
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, duties)

    def test_orchestrator_gives_each_worker_session_one_task_and_revives_only_for_the_same_task(self) -> None:
        """OV170-294, OV170-310 (maintainer, 2026-12-25): one task per session; reviving is for the same task only."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            retries = flat_skill(root, "orchestrator").split("## 6. Retries and documents", 1)[1].split("## 7.", 1)[0]
            details = " ".join(
                (root / "orchestrator/references/worker-sessions.md").read_text(encoding="utf-8").split()
            )
            for text, rule in (
                (retries, "One worker session does one task. Another task always starts in a new session, never a "
                          "finished or idle one: a mix breaks context, branch and slot record."),
                (retries, "Revive a session only for its same task (plan item ID, branch and PR), and then before a new "
                          "one."),
                (retries, "No new session possible this turn: claim the slot, tell the user in one line, start next "
                          "user turn."),
                (retries, "[Details, retry rules](references/worker-sessions.md)"),
                (details, "They apply to local and cloud workers alike."),
                (details, "All three match, or it is a different task."),
                (details, "A new defect or follow-up item that a task brings up gets its own task ID, so it gets a "
                          "new session"),
                (details, "Revive it to resume a stopped worker, to fix or extend the same task, to update its PR or "
                          "to work in review comments."),
                (details, "Revive it first, even stopped, archived or at a usage limit (after the reset): message or "
                          "unarchive it; for a cloud worker, send a session message."),
                (details, "Start a new session for the same task only once you confirm the old one cannot be reached "
                          "or revived; say why."),
                (details, "## The only exception The guide session `> USER HERE <` (`hive-slot: read-only`)"),
                (details, "It does no task: it explains steps and passes results on."),
                (details, "Do not hand the task to another session, whatever its state."),
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, text)
            # The unbounded wording that let a finished worker take the next task must not come back.
            self.assertNotIn("fewer sessions are better", retries + details)
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertIn(
                'A cloud session, too, holds a single task: follow "6. Retries and documents".',
                flat_skill(root, "orchestrator-cloud"),
            )
        workflow = " ".join(
            (ROOT / ".agents/directives/references/development-workflow.md").read_text(encoding="utf-8").split()
        )
        self.assertIn("A session never gets a second task, finished or idle; it is revived only for its own task", workflow)
        self.assertIn("never give the task to another session instead", workflow)

    def test_a_refused_session_start_waits_unless_the_user_invoked_autonomous_workflow(self) -> None:
        """OV170-365 (maintainer, 2026-12-26): one owner section with two cases; other files only point to it."""
        anchor = "references/worker-sessions.md#no-new-session-in-this-turn"
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            details = " ".join(
                (root / "orchestrator/references/worker-sessions.md").read_text(encoding="utf-8").split()
            )
            section = details.split("## No new session in this turn", 1)[1].split("## Retries", 1)[0]
            waits, subagent = section.split("**Invoked: a subagent may do that one task.**", 1)
            for text, rule in (
                (waits, "It changes nothing where workers already are subagents (Codex) or where you work alone "
                        "(Antigravity)."),
                (waits, "they called the Skill or asked for it in a message. A project instruction that makes it the "
                        "default does not count."),
                (waits, "**Not invoked: wait.** This wins over rules 1 and 6 of `autonomous-workflow`"),
                (waits, "Claim the slot and keep it reserved for this task."),
                (waits, "Start the new session in the next turn the user starts."),
                (subagent, "Only in a turn where the host refused the session start"),
                (subagent, "You pass the model and the effort explicitly: tier 2 or lower, medium effort. If the tool "
                           "cannot take a model, do not start; wait as above."),
                # OV170-369 (maintainer, 2026-12-26): the real model is checked after the start.
                (subagent, "It never runs on tier 1, and a subagent that is given no model inherits yours. So right "
                           "after the start, confirm the model it really runs on, as [Models](#models) says (the "
                           "subagent's own record counts too); if that is tier 1 or cannot be confirmed, stop it at "
                           "once and wait as above."),
                (subagent, "the same `claim` and `confirm-launch`, its own worktree and branch, one task per worker, "
                           "revived only for its own task."),
                (subagent, "You log each such start in the decision log, and your first reply after the user returns "
                           "lists the tasks started as subagents."),
                (subagent, "In a turn the user started, always use a session. A running subagent stays one; do not "
                           "move it."),
                (subagent, "Reason: a subagent is missing from the app's session list and stops when the commanding "
                           "session stops"),
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, text)
            self.assertIn(f"[Exception]({anchor})", flat_skill(root, "orchestrator"))
        workflow = " ".join(
            (ROOT / ".agents/directives/references/development-workflow.md").read_text(encoding="utf-8").split()
        )
        self.assertIn("Agent tool subagents serve only small helper work, except when the host refuses a session start "
                      "and the user invoked `autonomous-workflow`", workflow)
        self.assertEqual(workflow.count(anchor), 2)
        self.assertNotIn("proposal card", workflow)
        self.assertIn("How to check, after every subagent start too (2026-12-26): "
                      "[models](../../skills/orchestrator/references/worker-sessions.md#models)", workflow)

    def test_the_worker_sessions_reference_carries_the_progress_report(self) -> None:
        """OV170-366 (maintainer, 2026-12-26): the report stays findable after a context compaction."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            details = " ".join(
                (root / "orchestrator/references/worker-sessions.md").read_text(encoding="utf-8").split()
            )
            report = details.split("## Progress report", 1)[1].split("## Same task or a different one", 1)[0]
            for rule in (
                "At the end of every turn, wake-up turns and turns without a merge included, report to the user the "
                "closed items over all items of the current plan or version, as a whole percent with the counts: "
                '"63% (24/38)".',
                "Name the largest thing left in plain words, and say when items were added since the last report.",
                "Take the numbers from the plan files, never from session memory, and re-read this section after a "
                "context compaction.",
                "If the project has its own rule for this report, that rule's details win.",
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, report)
            self.assertNotIn(".agents/directives", report)
            self.assertIn("[Details, retry rules](references/worker-sessions.md), progress report too.",
                          flat_skill(root, "orchestrator"))
        workflow = (ROOT / ".agents/directives/references/development-workflow.md").read_text(encoding="utf-8")
        self.assertIn("skills/orchestrator/references/worker-sessions.md#progress-report", workflow)

    def test_only_the_commanding_session_may_run_on_a_tier_1_model(self) -> None:
        """OV170-310 (maintainer, 2026-12-25): every other session, local or cloud, runs on tier 2 or lower."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT, SOURCE_SKILL_ROOT):
            models = flat_skill(root, "orchestrator").split("## 3. Models", 1)[1].split("## 4.", 1)[0]
            details = " ".join(
                (root / "orchestrator/references/worker-sessions.md").read_text(encoding="utf-8").split()
            )
            for text, rule in (
                (models, "Only you may run on tier 1 (`tier` below). All others (cloud, guide, read-only) run on tier "
                         "2 or lower, except a pre-stable review [with a permit]"
                         "(references/worker-sessions.md#pre-stable-review)."),
                # OV170-387 (maintainer, 2026-12-27): allowed, never required.
                (models, "Your model is the user's choice; the table's `orchestrator` answer is only the default. "
                         "Tier 1 is allowed for you, never required: do not ask for it or switch to it."),
                (details, "Only the commanding session may run on tier 1, and it does not have to: the user picks its "
                          "model, and tier 2 is the default."),
                (details, "never write it as needed in a handoff or start prompt for the next commanding session."),
                (details, "The only exception: the one review round right before a stable release, when the project's "
                          "own rules ask for a tier 1 reviewer. Every other helper, worker and guide session stays at "
                          "tier 2 or lower."),
                (models, "Use no route that takes no model or may ignore it."),
                (models, "Right after a start [check the model](references/worker-sessions.md#models). Tier 1: stop "
                         "it at once, move its task to tier 2 or lower. Unreadable: tell the user, give it no new "
                         "work."),
                (models, "inherit the session model only if `--session-model` answers with tier 2 or lower (it refuses "
                         "tier 1)"),
                (details, "one retry a tier up with `--hard`, but never on tier 1. A task that already ran on tier 2 "
                          "gets that retry on tier 2."),
                (details, "The command refuses tier 1 for every role but `orchestrator` "
                          "(`hive.model-inherit-top-tier`) and names what to use instead, and `claim --model` refuses "
                          "it too (`hive.slot-model-top-tier`). An answer without `tier` means the inherited model is "
                          "unknown: start nothing by that route. Only the pre-stable review adds "
                          "`--pre-stable-review` to `--role advisor`, with the permit's `--review-permit` and "
                          "`--product-version`."),
                (details, "It starts only with a [permit](#pre-stable-review)."),
                (details, "the user approved this version's review in their own message or answer. Never approve it "
                          "yourself"),
                (details, "A worker or subagent never records one."),
                (details, "A permit covers one start, one version and one hour, and one is open at a time."),
                (details, "Codex and Antigravity: no hook sees the start, so `claim` spends the permit."),
                (details, "## Usage answers"),
            ):
                with self.subTest(root=root.relative_to(ROOT).as_posix(), rule=rule):
                    self.assertIn(rule, text)
            # Tiers only: a model name in the Skill would go stale with the next model table.
            self.assertIsNone(re.search(r"\b(fable|opus|sonnet|haiku|astra|gemini)\b", models + details, re.IGNORECASE))
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertIn(
                "The top model tier is barred here as well. If the cloud start tool takes no model or ignores it, "
                "start nothing in the cloud, tell the user why and ask whether the task should run locally.",
                flat_skill(root, "orchestrator-cloud"),
            )

    def test_overclock_gives_every_ready_task_a_worker_right_after_on(self) -> None:
        """OV170-294 (rule D): turning overclock on is followed by filling, held back only by measured limits."""
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            text = flat_skill(root, "overclock")
            with self.subTest(root=root.relative_to(ROOT).as_posix()):
                for rule in (
                    "Right after `on`, in the same turn, give every ready task a worker.",
                    '"Ready" and the launch steps are in section 5 of the orchestrator Skill.',
                    "Only measured limits (usage, disk, model) and the reasons listed there hold a task back; never a "
                    "guess about usage or disk, and never a worker count of your own.",
                    "Report each ready task you did not start with its reason.",
                ):
                    self.assertIn(rule, text)
                # The step follows the one that turns overclock on and comes before renewing it.
                order = [text.index(step) for step in ("run `hive overclock on --user-root", "Right after `on`",
                                                       "run `hive overclock renew`")]
                self.assertEqual(order, sorted(order))

    def test_wrap_up_finishes_running_work_and_ends_with_one_verdict(self) -> None:
        """OV170-253: one wrap-up body everywhere; it never cuts running work off or claims new authority."""
        body = (SKILL_ROOT / "wrap-up" / "SKILL.md").read_bytes()
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertEqual((destination / "wrap-up" / "SKILL.md").read_bytes(), body)
        metadata = (SKILL_ROOT / "wrap-up" / "agents" / "openai.yaml").read_bytes()
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT):
            self.assertEqual((destination / "wrap-up" / "agents" / "openai.yaml").read_bytes(), metadata)
        flat = " ".join(body.decode("utf-8").split())
        for rule in (
            "Finish what is already running; never cut it off",
            "Calling this Skill grants no new authority",
            "Observed quota exhaustion outranks it unless the user says to go on",
            "also when it carries the full handoff",
            "Start no new plan item, worker, loop pass or scheduled task",
            "Never stop, kill or time out a running task to close sooner",
            "only the user may choose to cut it off",
            "Never discard, stash or overwrite changes",
            "hive run auto-handoff save --target <folder>",
            "Never write secrets, raw conversation or tool output into a handoff",
            "**Safe to close:**",
            "**Not safe to close yet:**",
            # OV170-261: every wrap-up ends with a prompt the user sends to the new session.
            "Give every wrap-up one copy-ready prompt in a fenced code block",
            "Only the notice from section 9 follows it. Give it with either verdict",
            "Write the prompt in English unless the user asks for another language",
            "Tell the new session to check the recorded state first",
            "The prompt grants no new authority",
            "Include no secret and no raw conversation",
            # OV170-267: the reply ends with one notice about turning the whole computer off.
            "only the prompt and the power-off notice below follow",
            "End every wrap-up with this notice, after the prompt. Nothing follows it",
            "never message, stop or close another session",
            "Another AI session or worker on this computer is working",
            "A scheduled run on this computer",
            "Scheduled runs cannot be listed, another AI app is open whose sessions you cannot see, "
            "or any check failed or did not run | Check first",
            '"not yet" wins over "check first", and either one wins over yes',
            "Red means yes and nothing else",
            "Never answer yes from memory or a guess",
            "# 🔴 <yes: the PC can be turned off now> 🔴",
            "# 🟡 <not yet: keep the PC on> 🟡",
            "# 🟡 <check first, then turn off the PC> 🟡",
            # OV170-322: the handoff and the notice use the user's language; no English banner to copy.
            "Write the handoff text and the pointer's `--summary` and `--next` in the user's language",
            "Write this whole notice, banner included, in the user's language",
            "replace it with one short sentence in the user's language and never print it as it stands",
        ):
            self.assertIn(rule, flat)
        self.assertNotIn("It is the last item of the reply", flat)
        self.assertNotRegex(flat, r"# [🔴🟡] [^<]")
        text = body.decode("utf-8")
        headings = [line for line in text.splitlines() if line.startswith("## ")]
        self.assertTrue(headings[-2].startswith("## 8."))
        self.assertTrue(headings[-1].startswith("## 9."))
        self.assertEqual(text.count("# 🔴"), 1)
        self.assertEqual(text.count("# 🟡"), 2)

    def test_overclock_copies_match_and_only_an_explicit_request_turns_it_on(self) -> None:
        """OV170-197 (OC-24): one overclock body in four places; agents never turn it on themselves."""
        body = (SKILL_ROOT / "overclock" / "SKILL.md").read_bytes()
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertEqual((destination / "overclock" / "SKILL.md").read_bytes(), body)
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT):
            self.assertEqual(
                {path.relative_to(root / "overclock").as_posix() for path in (root / "overclock").rglob("*") if path.is_file()},
                {"SKILL.md", "agents/openai.yaml"},
            )
        self.assertEqual([path.name for path in (CLAUDE_TEMPLATE_ROOT / "overclock").iterdir()], ["SKILL.md"])
        metadata = (SKILL_ROOT / "overclock" / "agents" / "openai.yaml").read_bytes()
        self.assertIn(b"allow_implicit_invocation: false", metadata)
        # Projects keep overclock explicit-only too (EXPLICIT_ONLY_SKILLS), so every copy matches.
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT):
            self.assertEqual((destination / "overclock" / "agents" / "openai.yaml").read_bytes(), metadata)
        flat = " ".join(body.decode("utf-8").split())
        for rule in (
            "Use only when the user explicitly asks for overclock in the current message",
            "never infer it from urgency, speed, or a large backlog",
            "Never turn it on yourself, never renew an ended one",
            "It never lifts the usage monitor or the disk floor",
            "Never retry with other options to get around a refusal",
            "run `hive overclock renew` at least every 10 minutes",
            "Antigravity does not start automatic workers yet",
        ):
            self.assertIn(rule, flat)
        self.assertLessEqual(len(body.splitlines()), 40)
        sentence = (
            "Never run `hive overclock on`; only the overclock Skill does, at the user's explicit "
            "request. While it is on, renew the lease as the overclock Skill says."
        )
        for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            orchestrator = " ".join((root / "orchestrator" / "SKILL.md").read_text(encoding="utf-8").split())
            self.assertIn(sentence, orchestrator)

    def test_no_user_delegation_rule_reaches_every_guidance_surface(self) -> None:
        """OV170-203: steps the agent can run are never handed to the user (PR #363's four git commands)."""

        def flat(path: str) -> str:
            return " ".join((ROOT / path).read_text(encoding="utf-8").split())

        for path in (
            "harness/skills/autonomous-workflow/SKILL.md",
            "harness/plugins/aigent-hive/skills/autonomous-workflow/SKILL.md",
            "harness/template/.agents/skills/autonomous-workflow/SKILL.md",
            "harness/template/.claude/skills/autonomous-workflow/SKILL.md",
            ".agents/skills/autonomous-workflow/SKILL.md",
        ):
            text = flat(path)
            self.assertIn("the steps waiting on those answers, which you do yourself once answered.", text, path)
            self.assertIn("Never end with steps for the user to run that you could run", text, path)
            self.assertIn("do the step yourself once approved; never leave it in a plan or notes unasked.", text, path)
            self.assertNotIn("list them at the end instead of doing them", text, path)
            # OV170-427: a refused step is never handed over; OV170-426: a reversal is always asked.
            self.assertIn("that you could run or that a guard refused", text, path)
            self.assertIn("covers every later message too", text, path)
            self.assertIn('reverse an earlier decision of the user are never "obvious"', text, path)
            self.assertIn("change it, keep it or make an exception just this time", text, path)
            self.assertIn("only for this, the request check above, and a user who asks for the open questions", text, path)
        for path in ("harness/directives/00-project-harness.md", "harness/template/.agents/directives/00-project-harness.md"):
            text = flat(path)
            self.assertIn("Never hand the user a step you can do yourself", text, path)
            self.assertIn("never park it in a plan or notes", text, path)
            self.assertIn("A step waiting only for a merge is your own follow-up", text, path)
            self.assertIn("A step a safety check refused is no exception: never bypass the check", text, path)
            self.assertIn('or offer "you run it" in any option', text, path)
            self.assertIn("name the rule that refused and its file", text, path)
            self.assertIn("try again before calling it blocked", text, path)
        brief = flat(".agents/skills/orchestrator/SKILL.md").split("## 4. Brief", 1)[1].split("## 5.", 1)[0]
        self.assertIn("Every brief also carries the no-delegation rule", brief)
        self.assertIn("its report lists no commands for the user", brief)
        workflow = flat(".agents/directives/references/development-workflow.md")
        self.assertIn("Never hand the user a step you can run", workflow)
        self.assertIn("A step a safety check refused is no exception: follow [that rule]", workflow)
        rust = (ROOT / "crates/hive-cli/src/user_directives.rs").read_text(encoding="utf-8")
        english = [line for line in rust.splitlines() if line.startswith("- Never hand the user a step you can do yourself")]
        korean = [line for line in rust.splitlines() if line.startswith("- 사용자에게 넘기기 과잉 금지")]
        self.assertEqual((len(english), len(korean)), (1, 1))
        for words in (("2FA", "2단계 인증"), ("GUI you cannot drive", "조작 못 하는 화면"),
                      ("approval-required", "승인 필요"), ("choice question", "선택형 질문"),
                      ("never park an approval", "묻어 두기 금지"),
                      ("your own follow-up after the merge", "병합 뒤 Agent의 후속 작업")):
            self.assertIn(words[0], english[0])
            self.assertIn(words[1], korean[0])

        def lines(*starts: str) -> list[str]:
            found = [[line for line in rust.splitlines() if start in line] for start in starts]
            self.assertEqual([len(each) for each in found], [1, 1], starts)
            return [each[0] for each in found]

        # OV170-427: a refused step has its own line, so no agent recommends "you run it".
        refused = lines("- When a permission rule, hook or safety check refuses a step", "안전장치가 막은 단계는 우회 금지")
        for words in (("never bypass it", "우회 금지"),
                      ('never offer \\"you run it\\" in any option', '어느 선택지에도 \\"사용자가 직접 실행\\"'),
                      ("`! <command>`", "`! <명령>`"),
                      ("First find and name the rule that refused and its file", "거부한 규칙과 그 파일을 먼저 찾아 밝히고"),
                      ("(recommended) the lasting fix", "근본 해결을 승인 뒤 Agent가 실행(권장)"),
                      ("leave the step undone", "또는 하지 않음"),
                      ("try again before calling it blocked", "막혔다고 말하기 전 재시도")):
            for word, line in zip(words, refused):
                self.assertIn(word, line)
        # OV170-426: the request check asks before an earlier decision is reversed, also in autonomous work.
        intake = lines("- Take every request with a grain of salt", "- 요청은 실행 전에 걸러 들음")
        for words in (("seems to reverse an earlier user decision, however obvious", "이전 결정을 뒤집는 듯하면 뻔해 보여도"),
                      ("ask before changing anything", "바꾸기 전에 질문"),
                      ("dated if known", "알면 날짜"),
                      ("change it, keep it, or exception just this time", "바꿈·유지·이번만 예외"),
                      ("go on with work the answer does not affect", "답과 무관한 일은 계속"),
                      ("wins over `autonomous-workflow`", "`autonomous-workflow` 같은 무질문 규칙보다 우선")):
            for word, line in zip(words, intake):
                self.assertIn(word, line)

    def test_wake_rule_reaches_the_source_orchestrator_brief_and_directive(self) -> None:
        orchestrator = " ".join((ROOT / ".agents/skills/orchestrator/SKILL.md").read_text(encoding="utf-8").split())
        brief = orchestrator.split("## 4. Brief", 1)[1].split("## 5.", 1)[0]
        self.assertIn("Every brief also carries the wake rule", brief)
        self.assertIn("a background command that blocks until the job ends is armed", brief)
        self.assertIn("reruns jobs cancelled for lack of capacity", brief)
        workflow = " ".join(
            (ROOT / ".agents/directives/references/development-workflow.md").read_text(encoding="utf-8").split()
        )
        self.assertIn("unless a wake-up is armed", workflow)
        self.assertIn("`gh pr checks <PR> --watch --interval 60; gh pr checks <PR>`", workflow)
        self.assertIn('reruns macOS jobs cancelled with "job was not acquired by Runner"', workflow)
        ledger = yaml.safe_load((SKILL_ROOT / "retired-names.yml").read_text(encoding="utf-8"))
        self.assertEqual(ledger["retired_names"]["verified-workflow"], "autonomous-workflow")
        self.assertFalse((SKILL_ROOT / "verified-workflow").exists())
        for root in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            self.assertFalse((root / "verified-workflow").exists())

    def test_ai_slop_cleaner_has_target_checklists_and_exact_upstream_copies(self) -> None:
        skill = SKILL_ROOT / "ai-slop-cleaner"
        body = (skill / "SKILL.md").read_text(encoding="utf-8")
        header = yaml.safe_load(body.split("---", 2)[1])
        self.assertIn("code-polish", header["description"])
        self.assertIn("say the new name `ai-slop-cleaner`", body)
        for rule in ("Plan first; confirm before editing", "autonomous-workflow", "Review mode"):
            self.assertIn(rule, body)
        self.assertNotIn("http", body, "source links stay out of SKILL.md")
        for name in ("code.md", "writing.md", "design.md", "hive-overrides.md"):
            source = (skill / "references" / name).read_bytes()
            for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
                self.assertEqual((destination / "ai-slop-cleaner/references" / name).read_bytes(), source)
        upstream = ROOT / "harness/upstream"
        for vendored in ("omc-ai-slop-cleaner", "hallmark"):
            projected = skill / "references/upstream" / vendored
            self.assertTrue((projected / "LICENSE").is_file())
            for path in projected.rglob("*"):
                if path.is_file():
                    relative = path.relative_to(projected)
                    source = upstream_source_path(upstream / vendored, relative)
                    self.assertEqual(path.read_bytes(), source.read_bytes(), str(relative))
                    for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
                        copy = destination / "ai-slop-cleaner/references/upstream" / vendored / relative
                        self.assertEqual(copy.read_bytes(), path.read_bytes(), str(copy))
        ledger = yaml.safe_load((SKILL_ROOT / "retired-names.yml").read_text(encoding="utf-8"))
        self.assertEqual(ledger["retired_names"]["code-polish"], "ai-slop-cleaner")
        self.assertEqual(ledger["retired_names"]["clean-ai-slop"], "ai-slop-cleaner")
        self.assertNotIn("ai-slop-cleaner", ledger["retired_names"])
        self.assertFalse((SKILL_ROOT / "code-polish").exists())

    def test_design_curate_bundles_exact_sources_and_names_only_real_ones(self) -> None:
        import json
        skill = SKILL_ROOT / "design-curate"
        body = (skill / "SKILL.md").read_text(encoding="utf-8")
        self.assertNotIn("http", body, "source links stay out of SKILL.md")
        lock = json.loads((ROOT / "harness/upstream/UPSTREAM.lock").read_text(encoding="utf-8"))
        bundled = sorted(s["name"] for s in lock["sources"] if "design-curate" in s["used_by"])
        self.assertEqual(bundled, ["frontend-design", "hallmark", "impeccable", "web-artifacts-builder"])
        for name in bundled:
            self.assertIn(f"`{name}`", body)
            projected = skill / "references/upstream" / name
            # OV170-079: the vendored Skill file ships renamed so hosts never list it as a Skill.
            self.assertTrue((projected / "UPSTREAM-SKILL.md").is_file())
            self.assertFalse((projected / "SKILL.md").exists())
            licenses = [path.name for path in projected.iterdir() if path.name.startswith("LICENSE")]
            self.assertTrue(licenses, name)
            for path in projected.rglob("*"):
                if path.is_file():
                    relative = path.relative_to(projected)
                    source = upstream_source_path(ROOT / "harness/upstream" / name, relative)
                    self.assertEqual(path.read_bytes(), source.read_bytes())
                    for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
                        copy = destination / "design-curate/references/upstream" / name / relative
                        self.assertEqual(copy.read_bytes(), path.read_bytes(), str(copy))
        self.assertTrue((skill / "references/upstream/impeccable/NOTICE.md").is_file())
        conflicts = (skill / "references/conflicts.md").read_text(encoding="utf-8")
        cited = set()
        for line in conflicts.splitlines()[2:]:
            cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
            if len(cells) == 5 and cells[0] not in ("Topic", "---"):
                cited.update(name.strip() for name in cells[2].split(","))
        self.assertTrue(cited)
        self.assertLessEqual(cited, set(bundled), "conflict rulings may cite only bundled sources")
        cases = json.loads((ROOT / "tests/fixtures/skills/invocation/design-curate.json").read_text(encoding="utf-8"))
        description = yaml.safe_load(body.split("---", 2)[1])["description"].casefold()
        for term in cases["trigger_terms"][:1]:
            self.assertIn(term, description)
        for case in cases["cases"]:
            hit = any(term.casefold() in case["prompt"].casefold() for term in cases["trigger_terms"])
            self.assertEqual(hit, case["invoke"], case["prompt"])

    def test_humanize_kor_carries_the_exact_upstream_rulebook_and_guides_drafting(self) -> None:
        # OV170-270: im-not-ai is vendored, refreshed weekly and used for every Korean text.
        import json
        lock = json.loads((ROOT / "harness/upstream/UPSTREAM.lock").read_text(encoding="utf-8"))
        source = next(s for s in lock["sources"] if s["name"] == "im-not-ai")
        self.assertEqual(source["repo"], "epoko77-ai/im-not-ai")
        self.assertEqual(source["used_by"], ["humanize-kor"])
        vendored = ROOT / "harness/upstream/im-not-ai"
        for relative in ("LICENSE", "references/quick-rules.md"):
            for skills in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
                copy = skills / "humanize-kor/references/upstream/im-not-ai" / relative
                self.assertEqual(copy.read_bytes(), (vendored / relative).read_bytes(), str(copy))
        body = (SKILL_ROOT / "humanize-kor/SKILL.md").read_text(encoding="utf-8")
        self.assertIn("references/upstream/im-not-ai/references/quick-rules.md", body)
        self.assertIn("the basis for all Korean writing under Hive", body)
        directive = (ROOT / "harness/directives/04-korean-language.md").read_text(encoding="utf-8")
        self.assertIn("references/upstream/im-not-ai/references/quick-rules.md", directive)

    def test_visual_requests_default_to_aphrodite_design_curate_with_html_first(self) -> None:
        # OV170-064: a visual PDF request must reach design-curate without naming Aphrodite and
        # must build the HTML page before the PDF; the Aphrodite entry itself stays name-gated.
        body = (SKILL_ROOT / "design-curate/SKILL.md").read_text(encoding="utf-8")
        description = yaml.safe_load(body.split("---", 2)[1])["description"]
        self.assertIn("even when the user does not name Aphrodite", description)
        for kind in ("visual guide", "visual PDF", "designed document"):
            self.assertIn(kind, description)
        section = body.split("## Visual deliverables", 1)[1].split("\n## ", 1)[0]
        self.assertIn("Assume HTML", section)
        self.assertIn("never author it directly", section)
        self.assertIn("then convert that page to PDF", section)
        self.assertLess(section.index("HTML page"), section.index("convert that page to PDF"))
        self.assertIn("| Visual guide, visual PDF or designed document | `web-artifacts-builder` |", body)
        for destination in (PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
            copy = (destination / "design-curate/SKILL.md").read_text(encoding="utf-8")
            self.assertEqual(copy.split("---", 2)[2], body.split("---", 2)[2], str(destination))
        entry = (SKILL_ROOT / "aphrodite/SKILL.md").read_text(encoding="utf-8")
        self.assertIn("Use this entry only when the user names aphrodite", entry)
        catalog = (SKILL_ROOT / "catalog.yml").read_text(encoding="utf-8")
        self.assertIn("visual PDFs (HTML first)", catalog)

    def test_rename_ledger_is_stable_and_complete_for_the_last_public_inventory(self) -> None:
        ledger = yaml.safe_load((SKILL_ROOT / "retired-names.yml").read_text(encoding="utf-8"))
        retired = ledger["retired_names"]
        for retired_name in (
            "auto-setup-project",
            "configure",
            "manage-usage",
            "manage-wiki",
            "refine-prompt",
            "search-knowledge",
            "setup-project",
            "hive-usage-guard",
            "setup-harness",
        ):
            self.assertIn(retired_name, retired)
        merged = {
            "knowledge-maintain": "knowledge-manage",
            "knowledge-promote": "knowledge-manage",
            "knowledge-transfer": "knowledge-manage",
            "knowledge-scan": "knowledge-capture",
            "adversarial-judge": "advisor",
            "judge-evidence": "advisor",
        }
        events = {event["retired_name"]: event for event in ledger["lifecycle"]}
        self.assertEqual(retired["judge"], "advisor")
        self.assertEqual(events["judge"]["removed_in"], "0.17.0")
        self.assertEqual(events["judge"]["replacement"], "advisor")
        self.assertEqual(events["judge"]["transition_kind"], "rename")
        for old_name, current_name in merged.items():
            self.assertEqual(retired[old_name], current_name)
            self.assertEqual(events[old_name]["removed_in"], "0.16.0")
            self.assertEqual(events[old_name]["replacement"], current_name)
            self.assertEqual(events[old_name]["transition_kind"], "merge")
            self.assertFalse((SKILL_ROOT / old_name).exists())
            body = (SKILL_ROOT / current_name / "SKILL.md").read_text(encoding="utf-8")
            header = yaml.safe_load(body.split("---", 2)[1])
            self.assertIn(old_name, header["description"])
            self.assertIn(f"`{old_name}`", body)
            self.assertIn(f"say the new name `{current_name}`", body)
            for root in (PLUGIN_ROOT, TEMPLATE_ROOT):
                self.assertFalse((root / old_name).exists())
                self.assertEqual(
                    (root / current_name / "SKILL.md").read_bytes(),
                    (SKILL_ROOT / current_name / "SKILL.md").read_bytes(),
                )
        for current_name in set(merged.values()):
            self.assertNotIn(current_name, retired)
        # OV170-238: Skills the user never calls were retired into the Skill that owns the work.
        for old_name, owner in {
            "team-execution": "orchestrator", "multi-goal": "orchestrator", "run": "athena",
        }.items():
            self.assertEqual(retired[old_name], owner)
            self.assertEqual(events[old_name]["removed_in"], "0.17.0")
            self.assertEqual(events[old_name]["replacement"], owner)
            for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
                self.assertFalse((root / old_name).exists())
        for old_name in ("run-checkpoint", "run-handoff", "run-resume"):
            self.assertEqual(retired[old_name], "athena")
        self.assertEqual(
            hashlib.sha256((SKILL_ROOT / "retired-names.yml").read_bytes()).hexdigest(),
            hashlib.sha256((SKILL_ROOT / "retired-names.yml").read_bytes()).hexdigest(),
        )

    def test_retired_skill_procedures_moved_to_athena_and_poseidon(self) -> None:
        """OV170-238: `hive run`, `hive role handoff`, `hive msg` and `hive stop` keep a procedure."""
        moved = {
            "athena": {"checkpoint.md": "hive run checkpoint", "handoff.md": "hive role handoff",
                       "resume.md": "hive run resume", "policy-review.md": "hive run policy-review"},
            "poseidon": {"mediation.md": "hive msg claim"},
        }
        for skill, references in moved.items():
            for root in (SKILL_ROOT, PLUGIN_ROOT, TEMPLATE_ROOT, CLAUDE_TEMPLATE_ROOT):
                body = (root / skill / "SKILL.md").read_text(encoding="utf-8")
                folder = root / skill / "references"
                self.assertEqual({path.name for path in folder.iterdir()}, set(references))
                for name, command in references.items():
                    self.assertIn(f"(references/{name})", body)
                    self.assertIn(command, (folder / name).read_text(encoding="utf-8"))
                    self.assertEqual((folder / name).read_bytes(),
                                     (SKILL_ROOT / skill / "references" / name).read_bytes())
        poseidon = (SKILL_ROOT / "poseidon/SKILL.md").read_text(encoding="utf-8")
        self.assertIn("hive usage authorize --kind lane|retry|advisor", poseidon)


if __name__ == "__main__":
    unittest.main()
