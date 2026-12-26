"""The npm publication waits for late registry tags and moves the umbrella tag last (OV170-379)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import yaml

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts/check-npm-tags.py"
WORKFLOW = ROOT / ".github/workflows/release-publish.yml"
VERSION = "0.17.0-test.35"
OLD = "0.17.0-test.34"
PLATFORMS = ("darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64", "win32-x64")
PACKAGES = [f"@aigent-hive/{platform}" for platform in PLATFORMS] + ["aigent-hive"]
# Records calls and shows each version only from the second tag read on. FAKE_STUCK never appears.
FAKE_NPM = """#!/usr/bin/env python3
import json, os, sys, tarfile
from pathlib import Path
state = Path(os.environ["FAKE_STATE"])
data = json.loads(state.read_text()) if state.exists() else {"log": [], "reads": {}}
args = sys.argv[1:]
output, code = "", 0
if args[0] == "publish":
    with tarfile.open(args[1]) as archive:
        name = json.load(archive.extractfile("package/package.json"))["name"]
    assert args[2:] == ["--access", "public", "--provenance", "--tag", "test"], args
    data["log"].append(f"publish {name}")
    data["reads"][name] = 0
elif args[-1] == "version":
    code = 0 if args[1] in os.environ.get("FAKE_EXISTING", "").split() else 1
else:
    name, field = args[-2:]
    if field == "dist-tags.latest":
        output = "0.16.0"
    else:
        reads = data["reads"][name] = data["reads"].get(name, 0) + 1
        output = os.environ["PACKAGE_VERSION"] if reads > 1 and name != os.environ.get("FAKE_STUCK") else "old"
        data["log"].append(f"read {name} {output}")
state.write_text(json.dumps(data))
print(output)
sys.exit(code)
"""


def load():
    spec = importlib.util.spec_from_file_location("check_npm_tags", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def step(name: str) -> str:
    steps = yaml.safe_load(WORKFLOW.read_text(encoding="utf-8"))["jobs"]["publish"]["steps"]
    return next(item["run"] for item in steps if item.get("name") == name)


class Registry:
    """A registry that shows each package's new tag from a given second on, with a fake clock."""

    def __init__(self, visible_at: dict[str, float]):
        self.visible_at, self.time, self.reads, self.sleeps = visible_at, 0.0, [], []

    def read(self, package: str, tag: str) -> str:
        self.reads.append(package)
        return VERSION if self.time >= self.visible_at.get(package, 0) else OLD

    def sleep(self, seconds: float) -> None:
        self.sleeps.append(seconds)
        self.time += seconds

    def now(self) -> float:
        return self.time


class NpmTagWaitTests(unittest.TestCase):
    def wait(self, registry: Registry, deadline: float = 1200) -> dict[str, str]:
        with contextlib.redirect_stdout(io.StringIO()):
            return load().wait(PACKAGES, "test", VERSION, deadline, registry.read, registry.sleep, registry.now)

    def test_a_tag_later_than_the_old_six_minute_limit_passes(self) -> None:
        registry = Registry({"@aigent-hive/win32-x64": 700, "aigent-hive": 30})
        self.assertEqual(self.wait(registry), {})
        self.assertGreaterEqual(registry.time, 700)
        self.assertEqual(registry.reads.count("@aigent-hive/darwin-arm64"), 1, "seen packages are not read again")
        self.assertEqual(registry.sleeps[:4], [10, 20, 40, 60])
        self.assertEqual(max(registry.sleeps), 60)

    def test_one_limit_covers_all_packages(self) -> None:
        registry = Registry(dict.fromkeys(PACKAGES, float("inf")))
        self.assertEqual(self.wait(registry), dict.fromkeys(PACKAGES, OLD))
        self.assertEqual(registry.time, 1200)

    def test_a_passed_deadline_still_reads_once(self) -> None:
        self.assertEqual(self.wait(Registry({}), deadline=-1), {})

    def test_a_stuck_tag_fails_with_the_package_and_the_recovery_run(self) -> None:
        module, output = load(), io.StringIO()
        with mock.patch.object(module, "wait", return_value={"@aigent-hive/win32-x64": OLD}), \
                contextlib.redirect_stdout(output):
            code = module.main(["--tag", "test", "--version", VERSION, "--deadline", "0", *PACKAGES])
        self.assertEqual(code, 6)
        self.assertIn(f"@aigent-hive/win32-x64 test tag did not reach {VERSION} (npm shows {OLD})", output.getvalue())
        self.assertIn("recover_published_packages=true", output.getvalue())
        self.assertNotIn("darwin", output.getvalue())

    def test_a_failed_registry_read_counts_as_late(self) -> None:
        module = load()
        failed = subprocess.CompletedProcess([], 1, stdout=VERSION, stderr="E500")
        with mock.patch.object(module.subprocess, "run", return_value=failed):
            self.assertEqual(module.read_tag("aigent-hive", "test"), "")
        with mock.patch.object(module.subprocess, "run", side_effect=subprocess.TimeoutExpired("npm", 60)):
            self.assertEqual(module.read_tag("aigent-hive", "test"), "")


class PublicationWorkflowTests(unittest.TestCase):
    def test_both_waits_share_the_limit_and_the_safety_checks_stay(self) -> None:
        validate = step("Validate existing npm versions and recovery boundary")
        self.assertIn("test -f scripts/check-npm-tags.py", validate)
        self.assertIn("already exists", validate)
        self.assertIn('test "$actual" = "$expected"', validate)
        publish = step("Publish npm package family through trusted publishing")
        self.assertEqual(publish.count("+ 1200"), 1)
        verify = step("Verify npm channel tags")
        for text in (publish, verify):
            self.assertIn('--deadline "$NPM_TAG_DEADLINE"', text)
        for package in PACKAGES:
            self.assertIn(f'"{package}"', verify)
        self.assertIn('--registry-latest-file "$RUNNER_TEMP/latest-after.tsv"', verify)
        unchanged = step("Verify stable tags remain unchanged for test publication")
        self.assertIn('test "$latest_after" = "$latest_before"', unchanged)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the publication job runs only on Linux and needs jq")
    def run_publish(self, **extra: str) -> tuple[subprocess.CompletedProcess, list[str], str]:
        with tempfile.TemporaryDirectory(prefix="hive-npm-tags-") as temporary:
            root = Path(temporary)
            for folder in ("bin", "dist", "scripts"):
                (root / folder).mkdir()
            (root / "bin/npm").write_text(FAKE_NPM, encoding="utf-8")
            (root / "bin/npm").chmod(0o755)
            # The real script with a short first delay, so that the test does not wait 10 seconds.
            source = SCRIPT.read_text(encoding="utf-8").replace("FIRST_DELAY = 10", "FIRST_DELAY = 0.01")
            (root / "scripts/check-npm-tags.py").write_text(source, encoding="utf-8")
            for package in PACKAGES:
                name = package.replace("@aigent-hive/", "aigent-hive-")
                payload = json.dumps({"name": package, "version": VERSION}).encode()
                with tarfile.open(root / f"dist/{name}-{VERSION}.tgz", "w:gz") as archive:
                    member = tarfile.TarInfo("package/package.json")
                    member.size = len(payload)
                    archive.addfile(member, io.BytesIO(payload))
            (root / "env").touch()
            limit = extra.pop("limit", "1200")
            env = {**os.environ, "PATH": f"{root / 'bin'}:{os.environ['PATH']}", "FAKE_STATE": str(root / "state.json"),
                   "GITHUB_ENV": str(root / "env"), "PACKAGE_VERSION": VERSION, "NPM_TAG": "test",
                   "RECOVER_PUBLISHED_PACKAGES": "false", **extra}
            script = step("Publish npm package family through trusted publishing").replace("+ 1200", f"+ {limit}")
            result = subprocess.run(["bash", "-e", "-c", script], cwd=root, env=env, capture_output=True, text=True,
                                    timeout=60, check=False)
            log = json.loads((root / "state.json").read_text(encoding="utf-8"))["log"]
            return result, log, (root / "env").read_text(encoding="utf-8")

    def test_the_umbrella_is_published_after_every_platform_tag_is_visible(self) -> None:
        result, log, exported = self.run_publish()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(log[:5], [f"publish {package}" for package in PACKAGES[:5]])
        self.assertEqual(log[-1], "publish aigent-hive")
        for package in PACKAGES[:5]:
            self.assertIn(f"read {package} old", log)
            self.assertIn(f"read {package} {VERSION}", log)
        self.assertRegex(exported, r"^NPM_TAG_DEADLINE=\d+\n$")

    def test_a_stuck_platform_tag_keeps_the_umbrella_unpublished(self) -> None:
        result, log, _ = self.run_publish(FAKE_STUCK="@aigent-hive/win32-x64", limit="1")
        self.assertEqual(result.returncode, 6, result.stdout + result.stderr)
        self.assertIn("@aigent-hive/win32-x64 test tag did not reach", result.stdout)
        self.assertNotIn("publish aigent-hive", log)

    def test_recovery_publishes_only_the_missing_packages(self) -> None:
        existing = " ".join(f"{package}@{VERSION}" for package in PACKAGES[:5])
        result, log, _ = self.run_publish(RECOVER_PUBLISHED_PACKAGES="true", FAKE_EXISTING=existing)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual([line for line in log if line.startswith("publish")], ["publish aigent-hive"])


if __name__ == "__main__":
    unittest.main()
