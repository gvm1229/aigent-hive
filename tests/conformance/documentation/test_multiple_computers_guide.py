"""The guide for several computers names only commands the CLI help has (OV170-282).

The screens of the guide, and following it to a second connected computer, are checked by
crates/hive-cli/src/knowledge/cloud/guide_tests.rs. The help comes from help.snap, which the
Rust help tests compare with the real help, and from the text `hive setup --scope user --help`
prints.
"""
import importlib.util
import re
import unittest
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
GUIDES = {
    "ko": ROOT / "docs/guides/multiple-computers.md",
    "en": ROOT / "docs/guides/multiple-computers.en.md",
}
HELP = ROOT / "crates/hive-cli/src/cli_help/help.snap"
SETUP_HELP = ROOT / "crates/hive-cli/src/user_setup.rs"
SPEC = importlib.util.spec_from_file_location("website_build", ROOT / "website/build.py")
assert SPEC and SPEC.loader
BUILD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUILD)

FENCE = re.compile(r"^```(\w+)\n(.*?)\n```$", re.MULTILINE | re.DOTALL)


def commands(text: str) -> list[str]:
    """Every `hive` command: to copy, inside a screen, or quoted in a sentence."""
    found = [line.strip() for line in text.splitlines() if re.match(r"\s*hive [a-z-]", line)]
    outside = FENCE.sub("", text)
    screens = "\n".join(body for _, body in FENCE.findall(text))
    for part in (outside, screens):
        found += re.findall(r"`(hive [a-z][^`\n]*)`", part)
    return found


def usage_lines(snapshot: str) -> list[str]:
    """Usage entries of the help, each joined over its wrapped lines."""
    entries: list[str] = []
    for line in snapshot.splitlines():
        if line.lstrip().startswith("hive ") and len(line) - len(line.lstrip()) <= 4:
            entries.append(line.strip())
        elif entries and line.startswith("     "):
            entries[-1] += " " + line.strip()
        elif entries:
            entries.append("")
    return [entry for entry in entries if entry]


def in_help(command: str, usage: list[str]) -> bool:
    words = command.split()
    path = []
    for word in words:
        if word.startswith("--"):
            break
        path.append(word)
    options = [word for word in words if word.startswith("--")]
    # `auto off` is written `auto on|off` in the help.
    def names(entry: str) -> bool:
        given = entry.split()[: len(path)]
        return len(given) == len(path) and all(
            word in shown.strip("[]()").split("|") for word, shown in zip(path, given)
        )

    def value_known(entry: str) -> bool:
        for option, value in zip(words, words[1:]):
            if not option.startswith("--") or value.startswith("--"):
                continue
            shown = re.search(re.escape(option) + r" (\[?[^\s\]]+)", entry)
            listed = shown.group(1).strip("[]()") if shown else ""
            if "<" not in listed and "|" in listed and value not in listed.split("|"):
                return False
        return True

    return any(
        names(entry)
        and all(re.search(re.escape(option) + r"(?![\w-])", entry) for option in options)
        and value_known(entry)
        for entry in usage
    )


class Page(HTMLParser):
    def __init__(self, language: str) -> None:
        super().__init__()
        self.language = language
        self.inside = False
        self.copied: list[str] = []
        self.ids: list[str] = []
        self.links: list[str] = []
        self.reading = False

    def handle_starttag(self, tag, attrs) -> None:
        values = dict(attrs)
        if "id" in values:
            self.ids.append(values["id"])
        if tag == "article":
            self.inside = values.get("lang") == self.language
        if self.inside and tag == "code" and "data-copy" in values:
            self.reading = True
            self.copied.append("")
        if tag == "a":
            self.links.append(values.get("href", ""))

    def handle_endtag(self, tag) -> None:
        if tag == "code":
            self.reading = False

    def handle_data(self, data) -> None:
        if self.reading:
            self.copied[-1] += data


class MultipleComputersGuideTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.text = {language: path.read_text(encoding="utf-8") for language, path in GUIDES.items()}
        setup = SETUP_HELP.read_text(encoding="utf-8").split("const USER_SETUP_USAGE: &str = ", 1)[1]
        cls.usage = usage_lines(HELP.read_text(encoding="utf-8")) + usage_lines(setup.split('\n";', 1)[0])

    def test_every_command_is_in_the_help(self) -> None:
        for language, text in self.text.items():
            found = commands(text)
            self.assertGreater(len(found), 20)
            for command in sorted(set(found)):
                with self.subTest(language=language, command=command):
                    self.assertTrue(in_help(command, self.usage))

    def test_the_check_notices_a_wrong_command(self) -> None:
        for command in (
            "hive knowledge cloud conect --provider neon",
            "hive knowledge cloud connect --provder neon",
            "hive knowledge cloud connect --provider dropbox",
            "hive knowledge cloud status --undo yes",
            "hive knowledge cloud auto maybe",
            "hive setup --joining neon",
        ):
            with self.subTest(command=command):
                self.assertFalse(in_help(command, self.usage))

    def test_a_step_gives_one_command_and_both_languages_the_same(self) -> None:
        given = {}
        for language, text in self.text.items():
            fences = FENCE.findall(text)
            self.assertEqual({kind for kind, _ in fences}, {"console", "text"})
            given[language] = [body for kind, body in fences if kind == "console"]
            for step in re.split(r"^#{2,3} ", text, flags=re.MULTILINE):
                self.assertLessEqual(step.count("```console"), 1, step.splitlines()[0])
        self.assertEqual(given["ko"], given["en"])
        self.assertTrue(all("\n" not in command and "<" not in command for command in given["ko"]))

    def test_the_website_page_is_the_guide(self) -> None:
        built = BUILD.computers_page()
        self.assertNotIn("{{", built)
        self.assertNotIn("```", built)
        for language, text in self.text.items():
            page = Page(language)
            page.feed(built)
            self.assertEqual(
                page.copied, [body for kind, body in FENCE.findall(text) if kind == "console"]
            )
            self.assertEqual(len(page.ids), len(set(page.ids)))
            for link in page.links:
                self.assertRegex(link, r"^(https://|#|index\.html)")
                if link.startswith("#"):
                    self.assertIn(link[1:], page.ids)


if __name__ == "__main__":
    unittest.main()
