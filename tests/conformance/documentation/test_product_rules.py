"""Hive product rules moved out of user knowledge must stay in the repository."""
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RULES = ROOT / ".agents/directives/references/product-rules.md"

REQUIRED = {
    RULES: (
        "never gods (신)",
        "never a proctor",
        "must also work in Codex",
        "one fixed name everywhere",
        "stable beta",
        "Moving only the npm dist-tag is not a promotion",
        "50% of the 1 MiB limit",
        "dedicated test root",
        "macOS is checked on the maintainer's Mac before a stable release",
        "date-only display bug",
        "only finished, verified user features",
        "never promotes source-private claims",
        "never fails `hive update`",
        "keeps knowledge and saved preferences",
        "falls back to user-root and\n  shared knowledge",
    ),
    ROOT / ".agents/directives/02-architecture.md": ("(references/product-rules.md)",),
    ROOT / "docs/architecture/subfunction-ownership.md": (
        "## 하위 기능 알림",
        "Codex·Antigravity",
        "Hades 소속",
        "매주 원본 동기화",
    ),
    ROOT / "harness/skills/design-curate/SKILL.md": (
        "SVG image",
        "visible toggle button",
        "16:9 horizontal monitor",
        "Aphrodite already includes them",
    ),
    ROOT / "harness/skills/knowledge-capture/SKILL.md": (
        "wording overlaps a stored rule",
        "this\n   project only, or both",
    ),
    ROOT / "harness/skills/knowledge-manage/SKILL.md": ("periodic or requested cleanup run",),
    ROOT / "harness/skills/user-setup/references/questions.md": (
        "going back to the previous",
    ),
}


class ProductRuleTests(unittest.TestCase):
    def test_migrated_rules_are_present(self):
        for path, phrases in REQUIRED.items():
            text = path.read_text(encoding="utf-8")
            for phrase in phrases:
                with self.subTest(path=path.relative_to(ROOT).as_posix(), phrase=phrase):
                    self.assertIn(phrase, text)


if __name__ == "__main__":
    unittest.main()
