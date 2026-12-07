"""Approval-mention lines must match the reviewed list so related rules are read together."""
import json
import runpy
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
MODULE = runpy.run_path(str(ROOT / "scripts/check-agent-directives.py"))
CHECK = MODULE["check_approval_mentions"]
WRITE = MODULE["write_approval_mentions"]


class ApprovalMentionTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / ".agents/directives/references").mkdir(parents=True)
        self.agents = self.root / "AGENTS.md"
        self.agents.write_text(
            "# Router\n- Stable tags need maintainer approval; numbered tests run without asking.\n"
            "- Keep the task small.\n", encoding="utf-8")
        self.reference = self.root / ".agents/directives/references/ci.md"
        self.reference.write_text("Ask only for a structural question.\n", encoding="utf-8")
        WRITE(self.root)

    def codes(self):
        return [failure["code"] for failure in CHECK(self.root)]

    def test_reviewed_list_passes(self):
        self.assertEqual(CHECK(self.root), [])
        data = json.loads((self.root / ".agents/directives/approval-mentions.json").read_text(encoding="utf-8"))
        self.assertEqual([line["path"] for line in data["lines"]],
                         ["AGENTS.md", ".agents/directives/references/ci.md"])

    def test_new_mention_fails_until_list_is_updated(self):
        with self.reference.open("a", encoding="utf-8") as stream:
            stream.write("Publishing needs approval.\n")
        failures = CHECK(self.root)
        self.assertEqual(failures[0]["code"], "approval-mention-drift")
        self.assertEqual(failures[0]["added"][0]["text"], "Publishing needs approval.")
        WRITE(self.root)
        self.assertEqual(CHECK(self.root), [])

    def test_changed_wording_reports_added_and_removed(self):
        self.agents.write_text(
            "# Router\n- Stable tags need maintainer approval.\n- Keep the task small.\n", encoding="utf-8")
        failure = CHECK(self.root)[0]
        self.assertEqual(len(failure["added"]), 1)
        self.assertEqual(len(failure["removed"]), 1)

    def test_source_skills_and_authority_words_are_in_scope(self):
        skill = self.root / ".agents/skills/demo/SKILL.md"
        skill.parent.mkdir(parents=True)
        skill.write_text("Never stop midway to ask.\n", encoding="utf-8")
        failure = CHECK(self.root)[0]
        self.assertEqual(failure["added"][0]["path"], ".agents/skills/demo/SKILL.md")
        WRITE(self.root)
        with self.agents.open("a", encoding="utf-8") as stream:
            stream.write("- Branch exceptions need explicit authority.\n")
        self.assertEqual(self.codes(), ["approval-mention-drift"])

    def test_korean_words_are_mentions(self):
        with self.reference.open("a", encoding="utf-8") as stream:
            stream.write("정식판은 승인 필요.\n")
        self.assertEqual(self.codes(), ["approval-mention-drift"])

    def test_unrelated_change_and_task_word_are_ignored(self):
        with self.agents.open("a", encoding="utf-8") as stream:
            stream.write("- Each task keeps one owner; masks are not asked-for words.\n")
        self.assertEqual(self.codes(), ["approval-mention-drift"])
        self.agents.write_text(
            "# Router\n- Stable tags need maintainer approval; numbered tests run without asking.\n"
            "- Keep the task small and each subtask separate.\n", encoding="utf-8")
        self.assertEqual(CHECK(self.root), [])

    def test_missing_or_corrupt_list_fails(self):
        path = self.root / ".agents/directives/approval-mentions.json"
        for content in ("{", json.dumps({"schema_version": 2, "lines": []}), "[]"):
            path.write_text(content, encoding="utf-8")
            self.assertEqual(self.codes(), ["invalid-approval-mentions"])
        path.unlink()
        self.assertEqual(self.codes(), ["invalid-approval-mentions"])


class ShippedApprovalMentionTests(unittest.TestCase):
    """OV170-076 S14 phase 2: the same reviewed list for guidance Hive ships to users."""

    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / "harness/directives").mkdir(parents=True)
        (self.root / "harness/template").mkdir(parents=True)
        (self.root / "harness/directives/00-project-harness.md").write_text(
            "# Harness\n- Ask before an optional integration is activated.\n", encoding="utf-8")
        (self.root / "harness/template/AGENTS.md.jinja").write_text("# Router\n", encoding="utf-8")
        self.skill = self.root / "harness/skills/demo/SKILL.md"
        self.skill.parent.mkdir(parents=True)
        self.skill.write_text("Proceed without asking for numbered tests.\n", encoding="utf-8")
        WRITE(self.root, "shipped")

    def codes(self):
        return [failure["code"] for failure in CHECK(self.root, "shipped")]

    def test_reviewed_shipped_list_passes_and_names_shipped_files(self):
        self.assertEqual(CHECK(self.root, "shipped"), [])
        data = json.loads((self.root / "harness/approval-mentions.json").read_text(encoding="utf-8"))
        self.assertEqual([line["path"] for line in data["lines"]],
                         ["harness/directives/00-project-harness.md", "harness/skills/demo/SKILL.md"])

    def test_new_shipped_mention_fails_until_the_list_is_updated(self):
        with self.skill.open("a", encoding="utf-8") as stream:
            stream.write("정식판은 승인 필요.\n")
        self.assertEqual(self.codes(), ["shipped-approval-mention-drift"])
        WRITE(self.root, "shipped")
        self.assertEqual(CHECK(self.root, "shipped"), [])

    def test_rule_writing_reference_is_in_scope_and_other_text_is_not(self):
        reference = self.root / "harness/skills/demo/references/rule-writing.md"
        reference.parent.mkdir(parents=True)
        reference.write_text("Stable needs approval.\n", encoding="utf-8")
        self.assertEqual(self.codes(), ["shipped-approval-mention-drift"])
        WRITE(self.root, "shipped")
        other = self.root / "harness/skills/demo/references/notes.md"
        other.write_text("Ask the user.\n", encoding="utf-8")
        with self.skill.open("a", encoding="utf-8") as stream:
            stream.write("Keep the task small.\n")
        self.assertEqual(CHECK(self.root, "shipped"), [])


if __name__ == "__main__":
    unittest.main()
