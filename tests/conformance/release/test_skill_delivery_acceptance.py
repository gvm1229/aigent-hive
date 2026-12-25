"""The Skill delivery acceptance of a public test, run before anything is published (OV170-352).

The published binary alone ran this script, so a compact project that lost its Skills with the
host plugin was found only after publishing.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys

from tests.conformance.support.harness import Phase1CliTestCase, REPOSITORY_ROOT


class SkillDeliveryAcceptance(Phase1CliTestCase):
    def test_the_acceptance_script_passes_with_this_build(self) -> None:
        shown = subprocess.run([str(self.hive_binary), "--version"], capture_output=True,
                               text=True, encoding="utf-8", check=True).stdout
        version = re.search(r"AIgent Hive v(\S+(?: #\d+)?) ", shown)
        self.assertIsNotNone(version, shown)
        package = version[1].replace("-test #", "-test.")
        output = self.work_root / "report.json"
        process = subprocess.run(
            [sys.executable, str(REPOSITORY_ROOT / "scripts/qualify-skill-delivery-public-test.py"),
             "--binary", str(self.hive_binary), "--product-version", package.split("-")[0],
             "--package-version", package, "--output", str(output)],
            cwd=REPOSITORY_ROOT, capture_output=True, text=True, encoding="utf-8", timeout=600)
        self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
        self.assertEqual(json.loads(output.read_text(encoding="utf-8"))["status"], "passed")
