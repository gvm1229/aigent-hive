"""The separate MongoDB program of Hive's cloud copy (OV170-285).

The program has its own workspace, so the normal Rust jobs leave it out. This module checks and
tests it, on Linux CI also against a real, disposable MongoDB. A missing server or tool fails
there instead of skipping. Elsewhere set HIVE_TEST_MONGODB_PORT to the local port of a replica
set without sign-in; its database `hive_knowledge` is deleted.
"""
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import time
import tomllib
import unittest
import uuid

ROOT = Path(__file__).resolve().parents[3]
PROGRAM = ROOT / "crates/hive-cloud-mongodb"
PLATFORMS = ("darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64", "win32-x64")
# mongo:8.0, the major version of the free Atlas cluster.
IMAGE = "mongo@sha256:409c6c0c62512e19f2b24460e17d5114ed147d555ef4b782d72c902cb816c81c"
MUST_RUN = sys.platform.startswith("linux") and os.environ.get("CI") == "true"
PORT = "HIVE_TEST_MONGODB_PORT"


def cargo(*arguments: str, **environment: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["cargo", *arguments], cwd=PROGRAM, capture_output=True, text=True, encoding="utf-8", timeout=1200,
        env={**os.environ, "CARGO_TARGET_DIR": str(ROOT / "target/cloud-mongodb"), **environment})


class SeparateProgram(unittest.TestCase):
    def test_hive_itself_holds_no_mongodb_driver(self):
        """SB-53: what the lock file does not name cannot be in the Hive binary."""
        lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
        names = {package["name"] for package in lock["package"]}
        self.assertIn("hive-cli", names)
        self.assertEqual({name for name in names if re.match(r"mongo|bson|hickory|hive-cloud|aws-lc", name)}, set())
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]
        self.assertIn("crates/hive-cloud-mongodb", workspace["exclude"])
        own = tomllib.loads((PROGRAM / "Cargo.lock").read_text(encoding="utf-8"))
        self.assertIn("mongodb", {package["name"] for package in own["package"]})

    def test_the_release_builds_the_program_first_and_publishes_every_platform(self):
        build = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        steps = [step for step in build.split("\n      - ") if "AIGENT_HIVE_CLOUD_MONGODB_SHA256=" in step]
        self.assertEqual(len(steps), 2)
        for step in steps:
            order = [step.index(text) for text in (
                "crates/hive-cloud-mongodb/Cargo.toml", "AIGENT_HIVE_CLOUD_MONGODB_SHA256=$(",
                "export AIGENT_HIVE_CLOUD_MONGODB_SHA256", "--bin hive\n" if "--bin hive\n" in step else "--bin hive")]
            self.assertEqual(order, sorted(order))
        # macOS signing changes the file, so it stands before the digest.
        self.assertLess(steps[0].index("codesign --force"), steps[0].index("AIGENT_HIVE_CLOUD_MONGODB_SHA256=$("))
        publish = (ROOT / ".github/workflows/release-publish.yml").read_text(encoding="utf-8")
        source = (ROOT / "crates/hive-cli/src/knowledge/cloud/mongodb_program.rs").read_text(encoding="utf-8")
        for platform in PLATFORMS:
            self.assertIn(f'"aigent-hive-cloud-mongodb-{platform}-$PACKAGE_VERSION', publish)
            self.assertIn(f'"{platform}"', source)
        self.assertEqual(publish.count("dist/aigent-hive-cloud-mongodb-*"), 2)


@unittest.skipUnless(shutil.which("cargo") or MUST_RUN, "no cargo")
class ProgramTests(unittest.TestCase):
    def test_the_program_is_formatted_and_has_no_warning(self):
        for arguments in (("fmt", "--check"),
                          ("clippy", "--all-targets", "--locked", "--", "-D", "warnings")):
            done = cargo(*arguments)
            self.assertEqual(done.returncode, 0, (done.stdout + done.stderr)[-4000:])

    def test_its_own_tests_pass_with_a_real_server_on_linux(self):
        environment = {}
        if PORT not in os.environ and MUST_RUN:
            environment[PORT] = self.start_server()
        done = cargo("test", "--locked", **environment)
        self.assertEqual(done.returncode, 0, (done.stdout + done.stderr)[-6000:])
        self.assertIn("a_real_server_keeps_every_promise ... ok", done.stdout)

    def start_server(self) -> str:
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = str(probe.getsockname()[1])
        name = f"hive-test-{uuid.uuid4().hex[:12]}"
        self.addCleanup(subprocess.run, ["docker", "rm", "--force", name], capture_output=True)
        subprocess.run(["docker", "run", "--detach", "--name", name, "--publish", f"127.0.0.1:{port}:{port}", IMAGE,
                        "--replSet", "rs0", "--bind_ip_all", "--port", port],
                       check=True, timeout=300, stdout=subprocess.DEVNULL)
        # The program finds the server again under the name in this list, so the ports are equal.
        group = json.dumps({"_id": "rs0", "members": [{"_id": 0, "host": f"127.0.0.1:{port}"}]})
        script = (f"try {{ rs.status() }} catch (error) {{ rs.initiate({group}) }}; "
                  "if (!db.hello().isWritablePrimary) quit(1)")
        answer = ""
        for _ in range(60):
            done = subprocess.run(["docker", "exec", name, "mongosh", "--quiet", "--port", port, "--eval", script],
                                  capture_output=True, text=True, timeout=60)
            if done.returncode == 0:
                return port
            answer = (done.stdout + done.stderr)[-500:]
            time.sleep(1)
        self.fail(f"the MongoDB server did not start: {answer}")


if __name__ == "__main__":
    unittest.main()
