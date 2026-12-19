"""Linux legacy update bridge: an unregistered Hive updater parent is never treated as no parent."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest

from tests.conformance.support.harness import Phase1CliTestCase


@unittest.skipUnless(sys.platform.startswith("linux"), "reads the parent process through /proc")
class UnregisteredHiveParentConformance(Phase1CliTestCase):
    """#407 defect 3: a Hive parent running `update` whose image is not registered (0.9.5-0.13.0)
    is an unproved Hive parent. The child finishes the update itself (`parent_check`
    `hive-parent-unproved`) instead of refreshing the hosts alone (U7)."""

    def run_child(self, parent: Path, root: Path) -> dict:
        script = self.work_root / "update"
        script.write_text(
            "#!/bin/sh\n"
            f"'{self.hive_binary}' update --scope user --host codex --apply --user-root '{root}' --output json\n",
            encoding="utf-8",
        )
        # `parent` runs the script as `<parent> update`, so its argv is the legacy updater's.
        process = subprocess.run([str(parent), "update"], cwd=self.work_root, capture_output=True, text=True,
                                 encoding="utf-8", timeout=60,
                                 env={**os.environ, "PATH": "/usr/bin:/bin", "HIVE_TEST_USER_ROOT": str(root)})
        return json.loads(process.stdout)

    def test_an_unregistered_hive_parent_is_an_unproved_hive_parent(self):
        shell = Path(shutil.which("sh") or "/bin/sh").resolve()
        named = self.work_root / "legacy/bin/hive"
        named.parent.mkdir(parents=True)
        shutil.copy2(shell, named)
        root = self.work_root / "legacy-root"
        root.mkdir()
        result = self.run_child(named, root)
        self.assertEqual((result.get("data") or {}).get("parent_check"), "hive-parent-unproved", result)

    def test_a_parent_that_is_not_hive_keeps_the_ordinary_path(self):
        shell = Path(shutil.which("sh") or "/bin/sh").resolve()
        other = self.work_root / "other/bin/sh"
        other.parent.mkdir(parents=True)
        shutil.copy2(shell, other)
        root = self.work_root / "ordinary-root"
        root.mkdir()
        result = self.run_child(other, root)
        self.assertIsNone((result.get("data") or {}).get("parent_check"), result)


if __name__ == "__main__":
    unittest.main()
