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
    # Agents here run the installed test build 28, which still has the old command.
    r"\.agents/directives/07-installed-usage-guard\.md$": "until test build 29 is installed",
}
ALLOWED = re.compile("|".join(f"(?:{pattern})" for pattern in EXCEPTIONS))

# File names that still carry an old name; a link to one is not a feature description.
LINKED_FILES = re.compile(r"07-installed-usage-guard\.md|usage-guard-approvals\.md")
# "강제 중단" and similar words of the imported Korean style guide are unrelated.
SUFFIXES = (".md", ".md.jinja", ".html", ".snap", ".yml", ".toml")
DATA = re.compile(r"harness/skills/(?:retired-names|historical-builtins)\.yml$")


def named_lines(relative: str, text: str) -> list[str]:
    if ALLOWED.match(relative) or DATA.match(relative):
        return []
    return [
        f"{relative}:{number}: {match.group(0)}"
        for number, line in enumerate(text.splitlines(), 1)
        if (match := REMOVED.search(LINKED_FILES.sub("", line)))
    ]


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
                     "hive usage enforce", "Usage Protection", "disable-reset-guard"):
            with self.subTest(name=name):
                self.assertTrue(named_lines("docs/guides/example.md", f"text {name} text"))
                self.assertTrue(named_lines("harness/template/.claude/skills/x/SKILL.md", name))
                self.assertEqual(named_lines("docs/decisions/ADR-0032-usage-monitor-only.md", name), [])
                self.assertEqual(named_lines("harness/project-bases/0.9.5/skills/x/SKILL.md", name), [])
        for text in ("route: desktop-stop-session", "사용량 모니터", "hive usage check",
                     "[지침](../../.agents/directives/07-installed-usage-guard.md)"):
            with self.subTest(text=text):
                self.assertEqual(named_lines("docs/guides/example.md", text), [])

    def test_every_exception_still_matches_a_file(self) -> None:
        listed = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, check=True, capture_output=True)
        paths = listed.stdout.decode("utf-8").split("\0")
        for pattern in EXCEPTIONS:
            with self.subTest(pattern=pattern):
                self.assertTrue(any(re.match(pattern, path) for path in paths))


if __name__ == "__main__":
    unittest.main()
