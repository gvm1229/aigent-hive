"""A real old Hive install moves to this Hive (OV170-089, reviewer decision c).

Each case downloads the published release binary of an old version from GitHub, checks it
against the pinned SHA-256, and in a disposable user root:

1. installs it for a fake Codex host (`hive install --scope user`);
2. runs its real user setup and a real project setup;
3. runs this Hive's update completion (`__complete-user-update`, the program the update
   handoff starts) and one ordinary command.

Then the user root carries the done marker and the project holds only the current structure.
The real user folder is never read: HOME and USERPROFILE point at the disposable root.
Without network access the test skips and says so; every other failure fails.
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import platform
import stat
import subprocess
import sys
import tarfile
import tomllib
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from zipfile import ZipFile

from tests.conformance.support.harness import Phase1CliTestCase, REPOSITORY_ROOT

PRODUCT_VERSION = tomllib.loads(
    (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8")
)["workspace"]["package"]["version"]
RELEASES = "https://github.com/gvm1229/aigent-hive/releases/download"
CACHE = REPOSITORY_ROOT / "tests/work/old-releases"
# Published release assets (each release's own .sha256 file).
PINNED = {
    "0.16.1": {
        "x86_64-pc-windows-msvc": "759b3d62d899d0bb57a6f424f23211529be0ed8821fc99c99874ef12fa819e2e",
        "x86_64-unknown-linux-musl": "bca39d3452ef37a7e2397757008c64e4b0226d3f3e79cb06dd19a2257af8dbbe",
        "aarch64-unknown-linux-musl": "dbfb2b6ad769a10de89c26c2976708d530bbdb93b41cf9aef30f883190e53a7f",
        "x86_64-apple-darwin": "98800569fd4848d1d56153157f2884c48485c369d3abc5735f2a9d7bdd9a40d3",
        "aarch64-apple-darwin": "88c80ec4009063bd3a3849a37b74eb5540a0a563f8c67f67263db82f12e846b8",
    },
    "0.9.1": {
        "x86_64-pc-windows-msvc": "dd26fb425fd389049a7685c28a0951396d87a04bc4f527886d2c4995c955d990",
        "x86_64-unknown-linux-musl": "c320f1ca3faf6d92f1e18a7a14d2d98714f3c959d8f8f6e2ed609148a4bef383",
        "aarch64-unknown-linux-musl": "a931a71ab5424b6423f45a77d9099638610a58521f6cd68ddd7664847773ac4c",
        "x86_64-apple-darwin": "01de966ff5e793e83abee805047c0eab72354e7b381bf57d32740eb335657709",
        "aarch64-apple-darwin": "13b91eb6fa03227e97efdfee6de44a9975c89e71b20303fc24ad3f815250971d",
    },
}
OLD_SETTINGS = (
    ".hive/config/project-base.json",
    ".hive/config/role-seeds.yml",
    ".hive/config/approved-skills.yml",
    ".hive/config/knowledge-scope.yml",
    ".hive/config/approved-hooks.yml",
    ".hive/config/skill-providers.json",
)
USER_ANSWERS = """\
schema_version: 1
interface_language: en
wiki:
  enabled: true
  language: both
profile:
  contexts: [web-developer]
persona:
  id: balanced
selected_hosts: [codex]
skills:
  mode: all
usage_guard:
  enabled: true
  stop_remaining_percent: 20
  codexbar_fallback_enabled: false
"""
# The fake Codex host from the connected setup lifecycle test; the plugin version it reports
# follows the Hive that runs it.
FAKE_CODEX = """\
import json
import os
import sys
from pathlib import Path

arguments = sys.argv[1:]
if arguments == ["--version"]:
    print("codex-cli 0.145.0")
    raise SystemExit(0)
state_path = Path(os.environ["HIVE_TEST_HOST_STATE"])
try:
    state = json.loads(state_path.read_text(encoding="utf-8"))
except FileNotFoundError:
    state = {"marketplace": False, "plugin": False}
user_root = Path(os.environ["HIVE_TEST_USER_ROOT"])
marketplace = user_root / ".hive/marketplaces/codex"
command = " ".join(arguments)
if command.startswith("plugin marketplace add "):
    state["marketplace"] = True
elif command == "plugin add aigent-hive@aigent-hive --json":
    # Like Codex, keep the version the plugin had when it was added: a refresh that never
    # re-adds the plugin keeps reporting the old version.
    manifest = marketplace / "plugins/aigent-hive/.codex-plugin/plugin.json"
    state["plugin"] = True
    state["version"] = json.loads(manifest.read_text(encoding="utf-8"))["version"]
elif command == "plugin remove aigent-hive@aigent-hive --json":
    state["plugin"] = False
elif command == "plugin marketplace remove aigent-hive --json":
    state["marketplace"] = False
state_path.write_text(json.dumps(state), encoding="utf-8")
if command == "plugin marketplace list --json":
    entries = [{"name": "aigent-hive", "root": str(marketplace)}] if state["marketplace"] else []
    print(json.dumps({"marketplaces": entries}))
elif command in {"plugin list --json", "plugin list --json --marketplace aigent-hive"}:
    installed = []
    if state["plugin"]:
        installed.append({
            "pluginId": "aigent-hive@aigent-hive",
            "version": state["version"],
            "enabled": True,
            "source": {"path": str(marketplace / "plugins/aigent-hive")},
            "marketplaceSource": {"source": str(marketplace)},
        })
    print(json.dumps({"installed": installed, "available": []}))
else:
    print("{}")
"""


def target_triple() -> str | None:
    machine = platform.machine().lower()
    arm = machine in {"arm64", "aarch64"}
    if sys.platform == "win32" and machine in {"amd64", "x86_64"}:
        return "x86_64-pc-windows-msvc"
    if sys.platform.startswith("linux"):
        return "aarch64-unknown-linux-musl" if arm else "x86_64-unknown-linux-musl"
    if sys.platform == "darwin":
        return "aarch64-apple-darwin" if arm else "x86_64-apple-darwin"
    return None


class RealOldInstall(Phase1CliTestCase):
    def old_binary(self, version: str) -> Path:
        triple = target_triple()
        if triple is None:
            self.skipTest(f"no published {version} binary for {sys.platform} {platform.machine()}")
        windows = triple.endswith("windows-msvc")
        asset = f"aigent-hive-{version}-{triple}.{'zip' if windows else 'tar.gz'}"
        cached = CACHE / asset
        if cached.is_file() and hashlib.sha256(cached.read_bytes()).hexdigest() == PINNED[version][triple]:
            payload = cached.read_bytes()
        else:
            try:
                with urllib.request.urlopen(f"{RELEASES}/v{version}/{asset}", timeout=60) as response:
                    payload = response.read()
            except urllib.error.HTTPError as error:
                self.fail(f"{asset}: the release server answered {error.code}")
            except (urllib.error.URLError, TimeoutError, OSError) as error:
                message = f"network unavailable, real {version} install not run: {error}"
                print(message, file=sys.stderr)
                self.skipTest(message)
            self.assertEqual(hashlib.sha256(payload).hexdigest(), PINNED[version][triple],
                             f"{asset} differs from the published release")
            CACHE.mkdir(parents=True, exist_ok=True)
            # Another test process may read or write the same file: publish it whole.
            partial = CACHE / f"{asset}.{os.getpid()}"
            partial.write_bytes(payload)
            try:
                os.replace(partial, cached)
            except PermissionError:  # Windows: the other process holds its own verified copy open.
                partial.unlink()
        folder = self.work_root / f"release-{version}"
        folder.mkdir()
        if windows:
            ZipFile(io.BytesIO(payload)).extractall(folder)
        else:
            with tarfile.open(fileobj=io.BytesIO(payload), mode="r:gz") as archive:
                archive.extractall(folder, filter="data")
        name = "hive.exe" if windows else "hive"
        found = [path for path in folder.rglob(name) if path.is_file()]
        self.assertEqual(len(found), 1, f"{asset} holds one {name}")
        found[0].chmod(found[0].stat().st_mode | stat.S_IXUSR)
        return found[0]

    def fake_codex(self, folder: Path) -> None:
        folder.mkdir()
        if os.name == "nt":
            (folder / "codex.py").write_text(FAKE_CODEX, encoding="utf-8")
            (folder / "codex.cmd").write_text(f'@"{sys.executable}" "%~dp0\\codex.py" %*\r\n',
                                              encoding="utf-8")
            return
        executable = folder / "codex"
        executable.write_text(f"#!{sys.executable}\n{FAKE_CODEX}", encoding="utf-8")
        executable.chmod(executable.stat().st_mode | stat.S_IXUSR)

    def run_program(self, binary: Path, environment: dict[str, str], *arguments: str
                    ) -> subprocess.CompletedProcess[str]:
        result = subprocess.run([str(binary), *arguments], cwd=self.work_root, check=False, text=True,
                                encoding="utf-8", capture_output=True, env=environment, timeout=600)
        self.assertEqual(result.returncode, 0,
                         f"{binary.name} {' '.join(arguments[:3])}\n{result.stdout[-2000:]}\n{result.stderr[-2000:]}")
        return result

    def check_version(self, version: str) -> None:
        old = self.old_binary(version)
        case = self.work_root / version
        root, project = case / "home", case / "project"
        root.mkdir(parents=True)
        project.mkdir()
        self.fake_codex(case / "fake-bin")
        environment = {key: value for key, value in os.environ.items() if not key.startswith("HIVE_")}
        environment.update({
            "PATH": str(case / "fake-bin") + os.pathsep + environment.get("PATH", ""),
            "HOME": str(root), "USERPROFILE": str(root), "CODEX_HOME": str(root / ".codex"),
            "HIVE_TEST_USER_ROOT": str(root), "HIVE_TEST_HOST_STATE": str(case / "host.json"),
        })
        answers = case / "user-answers.yml"
        answers.write_text(USER_ANSWERS, encoding="utf-8")
        # 0.9.x reads the user answers as quick answers; 0.10.0 onward as answers.
        answers_option = "--quick-answers" if version.startswith("0.9.") else "--answers"
        self.run_program(old, environment, "install", "--scope", "user", "--host", "codex",
                         "--user-root", str(root), "--apply", "--output", "json")
        self.run_program(old, environment, "setup", "--scope", "user", answers_option, str(answers),
                         "--user-root", str(root), "--apply", "--output", "json")
        self.run_program(old, environment, "setup", "--target", str(project), "--answers",
                         str(REPOSITORY_ROOT / "tests/fixtures/setup/answers-no-role-no-hook.yml"),
                         "--capabilities",
                         str(REPOSITORY_ROOT / "tests/fixtures/setup/capabilities-codex-host-native.json"),
                         "--user-root", str(root), "--apply", "--output", "json")
        self.assertTrue((project / ".hive/config/project-base.json").is_file(), "old project structure")
        self.assertIn(str(project.name), (root / ".hive/config/projects.yml").read_text(encoding="utf-8"))

        host_state = case / "host.json"
        self.assertEqual(json.loads(host_state.read_text(encoding="utf-8"))["version"], version)
        completion = self.run_program(self.hive_binary, environment, "__complete-user-update",
                                      "--user-root", str(root), "--interaction", "non-interactive")
        self.assertIn(f"Hive {PRODUCT_VERSION} first-run migration: 1 project(s) moved", completion.stderr)
        self.assertEqual(json.loads(host_state.read_text(encoding="utf-8"))["version"], PRODUCT_VERSION,
                         "the update re-added the refreshed Codex plugin")
        self.run_program(self.hive_binary, environment, "migration", "guide", "--output", "json")
        markers = root / ".hive/migrations"
        self.assertTrue((markers / f"{PRODUCT_VERSION}.done").is_file(), completion.stderr)
        self.assertFalse((markers / f"{PRODUCT_VERSION}.pending").exists())
        self.assertTrue((project / ".hive/project.toml").is_file())
        self.assertTrue((project / ".hive/project.lock").is_file())
        for path in OLD_SETTINGS:
            self.assertFalse((project / path).exists(), f"{version}: {path} is old structure")
        backups = list((root / "hive-backups").rglob(f"first-run-{PRODUCT_VERSION}/project-*"))
        self.assertTrue(backups, "the project was backed up before it moved")

    def test_real_0161_install_moves_to_this_hive(self) -> None:
        self.check_version("0.16.1")

    def test_real_091_install_moves_to_this_hive(self) -> None:
        self.check_version("0.9.1")


if __name__ == "__main__":
    unittest.main()
