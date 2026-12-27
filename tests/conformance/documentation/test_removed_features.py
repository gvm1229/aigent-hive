"""Documents and guides must not name a removed feature (ADR-0032, UM-8 and UM-9)."""
import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]

# A PR that removes a feature adds the feature's names here.
REMOVED = re.compile(
    "|".join((
        # ADR-0032: stopping sessions and refusing requested work.
        r"hard[-_ ]cap(?!_enforced)",
        r"desktop[-_]stop(?!-session)",
        r"codex-ipc",
        r"turn/interrupt",
        r"(?:zero-quota|reset)-guard",
        r"confirm-session-interruption",
        r"hive\.usage-(?:reset|quota-exhausted)\b",
        r"usage halt",
        r"고정 하한",
        r"(?:초기화|소진|0%) ?보호",
        r"중간 중단 감시",
        # OV170-255: names that promised more than the feature does.
        r"usage[-_ ]guard",
        r"usage[- ]protection",
        r"usage[- ]enforce",
        r"enforcement_enabled",
        r"사용량 보호",
    )),
    re.IGNORECASE,
)

# OV170-433: `hive loop` and its refusal codes. `hive-loop-engineering` is a retired Skill name
# and `hive.loop-removed` is the code that answers the removed command today.
REMOVED_LOOP = re.compile(r"hive[ _-]loop(?!-engineering)|hive\.loop-(?!removed)", re.IGNORECASE)

# Records that may still name `hive loop`. Every other removed name stays refused in them.
LOOP_EXCEPTIONS = {
    r"docs/research/": "research records say what was run at that time",
    r"docs/archive/": "archived plans",
    r"docs/plans/active/0\.17\.0-trusted-workflow\.md$": "the plan that defines the removal",
    r"docs/plans/active/0\.17\.0-autonomous-loop\.md$": "the plan that built the removed commands",
    r"docs/plans/active/0\.17\.0-loop-resume-rename\.md$": "history of a rename inside the removed commands",
    r"docs/plans/active/0\.17\.0-orchestrator-skill\.md$": "closed item of the disk check that named the loop",
    r"docs/plans/active/0\.17\.0-skills-browser\.md$": "closed item that kept the loop commands at that time",
    r"docs/plans/active/0\.17\.0-usage-auto\.md$": "closed item about how the loop used the usage advice",
    r"docs/plans/details/score-driven-improvement/03-workflow\.md$": "workflow of an earlier plan",
    r"docs/plans/orchestrator-skill-design\.md$": "design record written before the removal",
    r"docs/plans/overclock-mode-design\.md$": "design record written before the removal",
    r"docs/plans/persistent-mode\.md$": "plan written before the removal, its loop items are excluded",
}
LOOP_ALLOWED = re.compile("|".join(f"(?:{pattern})" for pattern in LOOP_EXCEPTIONS))
# The statement that it was removed, as the state documents write it.
LOOP_REMOVAL_NOTE = re.compile(r"`hive loop` 삭제|ADR-0037-remove-hive-loop\.md")

# The only paths that may keep a removed name, and why.
EXCEPTIONS = {
    r"docs/decisions/": "decision records explain what was removed and why",
    r"harness/(?:project-bases|user-bases|release)/": "bytes and guides that earlier installs need",
    r"harness/upstream/": "third-party source",
    r"vendor/": "third-party source",
    r"tests/": "fixtures and test records",
    r"docs/releases/": "release notes of published versions; 0.17.0 names old commands for updates",
    r"docs/plans/0\.1[0-6]\.": "release records of published versions",
    r"docs/research/(?!overhaul/)[^/]*0\.(?:9|1[0-6])(?:\.\d+)?[-.]": "test records of published versions",
    r"docs/research/overhaul/stage-4-command-coverage\.md$": "command output record of 0.15",
    r"docs/research/overhaul/OV170-255\.md$": "table of old and new names for the settings migration",
    r"docs/research/overhaul/OV170-test29-local\.md$": "record of the update that renamed the setting and its folder",
    r"docs/plans/active/0\.17\.0-usage-monitor\.md$": "the plan that defines the removal",
}
ALLOWED = re.compile("|".join(f"(?:{pattern})" for pattern in EXCEPTIONS))

# A decision record that keeps its old name; a link to it is not a feature description.
LINKED_FILES = re.compile(r"usage-guard-approvals\.md")
# "강제 중단" and similar words of the imported Korean style guide are unrelated.
SUFFIXES = (".md", ".md.jinja", ".html", ".snap", ".yml", ".toml")
DATA = re.compile(r"harness/skills/(?:retired-names|historical-builtins)\.yml$")


def named_lines(relative: str, text: str) -> list[str]:
    if ALLOWED.match(relative) or DATA.match(relative):
        return []
    loop_allowed = LOOP_ALLOWED.match(relative)
    found = []
    for number, line in enumerate(text.splitlines(), 1):
        match = REMOVED.search(LINKED_FILES.sub("", line))
        if not match and not loop_allowed:
            match = REMOVED_LOOP.search(LOOP_REMOVAL_NOTE.sub("", line))
        if match:
            found.append(f"{relative}:{number}: {match.group(0)}")
    return found


class RemovedFeatureTests(unittest.TestCase):
    def test_no_document_names_a_removed_feature(self) -> None:
        listed = subprocess.run(
            ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
            cwd=ROOT, check=True, capture_output=True,
        ).stdout.decode("utf-8")
        found = []
        for relative in sorted(filter(None, listed.split("\0"))):
            path = ROOT / relative
            if relative.endswith(SUFFIXES) and path.is_file():
                found += named_lines(relative, path.read_text(encoding="utf-8"))
        self.assertEqual(found, [], "describe a removed feature only in docs/decisions/")

    def test_the_search_finds_a_name_and_respects_the_exceptions(self) -> None:
        for name in ("`hard-cap`", "--desktop-stop on", "hive usage-guard set", "사용량 보호", "0% 보호",
                     "hive usage enforce", "Usage Protection", "disable-reset-guard",
                     "[지침](../../.agents/directives/07-installed-usage-guard.md)"):
            with self.subTest(name=name):
                self.assertTrue(named_lines("docs/guides/example.md", f"text {name} text"))
                self.assertTrue(named_lines("harness/template/.claude/skills/x/SKILL.md", name))
                self.assertEqual(named_lines("docs/decisions/ADR-0032-usage-monitor-only.md", name), [])
                self.assertEqual(named_lines("harness/project-bases/0.9.5/skills/x/SKILL.md", name), [])
        for text in ("route: desktop-stop-session", "사용량 모니터", "hive usage check",
                     "[지침](../../.agents/directives/07-installed-usage-monitor.md)",
                     "[승인](../decisions/usage-guard-approvals.md)"):
            with self.subTest(text=text):
                self.assertEqual(named_lines("docs/guides/example.md", text), [])

    def test_the_removed_loop_is_refused_outside_its_records(self) -> None:
        for name in ("`hive loop status`", "run hive loop", "HIVE_LOOP", "hive.loop-decision-holding",
                     "`hive loop` 사용", "../decisions/hive-loop.md"):
            with self.subTest(name=name):
                self.assertTrue(named_lines("docs/guides/example.md", name))
                self.assertTrue(named_lines("docs/plans/active/0.17.0-release.md", name))
                self.assertEqual(named_lines("docs/plans/persistent-mode.md", name), [])
        for text in ("`hive-loop-engineering`", "hive.loop-removed", "결함 수정과 `hive loop` 삭제",
                     "[ADR](../decisions/ADR-0037-remove-hive-loop.md)"):
            with self.subTest(text=text):
                self.assertEqual(named_lines("docs/guides/example.md", text), [])
        self.assertTrue(named_lines("docs/plans/persistent-mode.md", "hard-cap"))

    def test_every_exception_still_matches_a_file(self) -> None:
        listed = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, check=True, capture_output=True)
        paths = listed.stdout.decode("utf-8").split("\0")
        for pattern in (*EXCEPTIONS, *LOOP_EXCEPTIONS):
            with self.subTest(pattern=pattern):
                self.assertTrue(any(re.match(pattern, path) for path in paths))


if __name__ == "__main__":
    unittest.main()
