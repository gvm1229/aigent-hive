"""Every text that points to the npx rescue gives the full command (OV170-089, reviewer decision d).

An agent copies the command it reads. A command without `--confirm` stops at the approval
question an agent cannot answer, so the rescue never runs.
"""
import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
FULL = "npx -y aigent-hive@latest update --confirm"
SELF = "tests/conformance/documentation/test_rescue_command.py"
MENTION = re.compile(r"aigent-hive@latest update(?! --confirm)")


class RescueCommandTests(unittest.TestCase):
    def test_every_rescue_mention_carries_confirm(self) -> None:
        tracked = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, check=True,
                                 capture_output=True).stdout.decode("utf-8").split("\0")
        found = []
        missing = []
        for name in filter(None, tracked):
            path = ROOT / name
            # This file names the pattern it looks for.
            if name.startswith("vendor/") or name == SELF or not path.is_file():
                continue
            try:
                text = path.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            for number, line in enumerate(text.splitlines(), 1):
                if "aigent-hive@latest update" in line:
                    found.append(name)
                    if MENTION.search(line):
                        missing.append(f"{name}:{number}: {line.strip()}")
        self.assertIn("crates/hive-cli/src/upgrade.rs", found, "the rescue constant exists")
        self.assertEqual(missing, [], f"each mention must read `{FULL}`")

    def test_the_constant_is_the_full_command(self) -> None:
        source = (ROOT / "crates/hive-cli/src/upgrade.rs").read_text(encoding="utf-8")
        self.assertIn(f'RESCUE_COMMAND: &str = "{FULL}";', source)


if __name__ == "__main__":
    unittest.main()
