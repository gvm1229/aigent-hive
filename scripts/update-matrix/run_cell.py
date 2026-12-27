#!/usr/bin/env python3
"""Run one update-matrix job: one old version on one hosted operating system.

For each planned (path, install kind, state) the driver builds a fresh temporary user root,
installs the old version from https://registry.npmjs.org, sets up the user root and one
registered project with that old version, applies the stale state, points npm at the
candidate registry, runs the update path, and checks the result:

- exit 0 (a design-blocked old updater must leave everything intact and the rescue must pass)
- no question: every command runs without a terminal and with closed input
- user bytes and the user's own project answers unchanged
- the installed program is the candidate and the host stand-in still holds the Hive plugin
- a host the update could not refresh (locked or removed) is left pending, and the next ordinary
  command refreshes it once the host is usable again (upgrade contract U6)
- only the 0.17.0 structure remains in the user root and in every registered project

Real public binaries run here, so execution is refused outside a GitHub-hosted runner or, with
`--place local-vm`, a proven disposable macOS virtual machine (place.py).
How to run and read results: docs/architecture/update-matrix.md.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agent_replay  # noqa: E402
import identity  # noqa: E402
import matrix  # noqa: E402
import place  # noqa: E402
import registry as local_registry  # noqa: E402
import stale_state  # noqa: E402
import structure  # noqa: E402

import yaml  # noqa: E402

ROOT = HERE.parents[1]
PUBLIC = "https://registry.npmjs.org"
PROJECT_ANSWERS = ROOT / "tests/fixtures/setup/answers-no-role-no-hook.yml"
PROJECT_CAPABILITIES = {
    "antigravity": ROOT / "tests/fixtures/setup/capabilities-antigravity-absent.json",
    "codex": ROOT / "tests/fixtures/setup/capabilities-codex-host-native.json",
    "claude": ROOT / "tests/fixtures/setup/capabilities-claude-host-native.json",
}
HOST_STUB = ROOT / "tests/fixtures/native-orchestration/agy-stub.py"
PLUGIN_HOST_STUB = ROOT / "tests/fixtures/native-orchestration/plugin-host-stub.py"
# Host CLI program name per selected host.
HOST_PROGRAMS = {"antigravity": "agy", "codex": "codex", "claude": "claude"}
HOST_STATES = set(matrix.PENDING_STATES)
PENDING_RECORD = ".hive/install/pending-host-refresh.json"
# An ordinary command (first_run `Kind::Run`) refreshes a pending host once it is usable again;
# the same command proves it in test_update_interaction.py.
RECOVERY_COMMAND = ("knowledge", "subjects", "list")
TAIL = 2000



# The 0.16.1 refusal an agent sees when it runs `hive update` without a terminal.
APPROVAL_REFUSAL = "Software update approval is required. Run in a terminal or pass --confirm"

class ArrangeFailed(Exception):
    pass


class NotApplicable(Exception):
    pass


def user_answers(version: str, *, update_check: bool = False, host: str = matrix.DEFAULT_HOST,
                 language: str = matrix.DEFAULT_LANGUAGE) -> dict:
    """Quick user answers the old version accepts. judge_invocation exists from 0.9.3."""
    answers = {"schema_version": 1, "interface_language": language, "selected_hosts": [host],
               "wiki": {"enabled": True, "language": "en", "backend": "markdown"},
               "profile": {"contexts": ["non-developer"]}, "persona": {"id": "balanced"},
               "skills": {"mode": "all"}, "update_check": {"enabled": update_check},
               "usage_guard": {"enabled": False, "stop_remaining_percent": 20,
                               "codexbar_fallback_enabled": False, "discord": {"enabled": False}}}
    if matrix.bundle(version) == "T" or matrix.parse(version) >= (0, 9, 3):
        answers["judge_invocation"] = "explicit"
    return answers


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Cell:
    def __init__(self, args):
        self.args = args
        self.windows = os.name == "nt"
        arch = "arm64" if platform.machine().lower() in {"arm64", "aarch64"} else "x64"
        self.platform_package = ("win32" if self.windows else sys.platform) + "-" + arch
        self.executable = "hive.exe" if self.windows else "hive"
        self.node = Path(shutil.which("node")).resolve()
        npm = Path(shutil.which("npm.cmd" if self.windows else "npm")).absolute()
        npm_bin = npm.parent / "node_modules/npm/bin" if self.windows else npm.resolve().parent
        self.npm_js, self.npx_js = npm_bin / "npm-cli.js", npm_bin / "npx-cli.js"
        self.tag = "latest" if args.registry == "verdaccio" else "test"
        self.registry_url = local_registry.URL if args.registry == "verdaccio" else PUBLIC
        self.candidate: dict = {}

    def tool_versions(self) -> dict:
        def version(*command):
            return subprocess.run([str(self.node), *map(str, command), "--version"], stdin=subprocess.DEVNULL,
                                  capture_output=True, text=True, timeout=60, check=True).stdout.strip()
        return {"node": version(), "npm": version(self.npm_js), "python": platform.python_version()}

    # ---- environment -------------------------------------------------------------------
    def environment(self, work: Path) -> dict:
        user = work / "home"
        env = {"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "PYTHONUTF8": "1", "PYTHONNOUSERSITE": "1",
               "NPM_CONFIG_AUDIT": "false", "NPM_CONFIG_FUND": "false", "NPM_CONFIG_UPDATE_NOTIFIER": "false",
               "NPM_CONFIG_REGISTRY": PUBLIC, "NPM_CONFIG_CACHE": str(self.args.npm_cache),
               "HIVE_TEST_HOST_LOG": str(work / "host.jsonl"), "HIVE_PUBLIC_FIXTURE_ROOT": str(work),
               "HIVE_BROWSER_DETECT": "off",
               # A candidate has the published bytes; this keeps it inside the cell (OV170-323).
               "HIVE_USER_ROOT_FENCE": str(work)}
        for key, relative in {"HOME": "home", "USERPROFILE": "home", "APPDATA": "home/AppData/Roaming",
                              "LOCALAPPDATA": "home/AppData/Local", "CODEX_HOME": "home/.codex",
                              "CLAUDE_CONFIG_DIR": "home/.claude", "GEMINI_CLI_HOME": "home",
                              "XDG_CONFIG_HOME": "home/.config", "XDG_DATA_HOME": "home/.local/share",
                              "XDG_CACHE_HOME": "home/.cache", "TEMP": "tmp", "TMP": "tmp",
                              "NPM_CONFIG_PREFIX": "npm-prefix"}.items():
            (work / relative).mkdir(parents=True, exist_ok=True)
            env[key] = str(work / relative)
        for key, name in {"NPM_CONFIG_USERCONFIG": "user.npmrc", "NPM_CONFIG_GLOBALCONFIG": "global.npmrc"}.items():
            (work / name).write_text("", encoding="utf-8")
            env[key] = str(work / name)
        system = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
        if self.windows:
            env.update({k: os.environ[k] for k in ("SystemRoot", "WINDIR", "COMSPEC", "PATHEXT") if k in os.environ})
            system = [str(Path(os.environ["SystemRoot"]) / r) for r in ("System32", "System32/WindowsPowerShell/v1.0")]
        prefix = work / "npm-prefix"
        global_bin = prefix if self.windows else prefix / "bin"
        env["PATH"] = os.pathsep.join(dict.fromkeys([str(work / "fake-bin"), str(global_bin), str(work / "direct/bin"),
                                                     str(self.node.parent), str(self.npm_js.parent), *system]))
        assert user.is_dir()
        return env

    def install_host_stub(self, fake_bin: Path, host: str = matrix.DEFAULT_HOST) -> None:
        """The Antigravity stand-in is always present, as before the host axis; a Codex or Claude
        run adds only its own host, so the Antigravity cells see the same PATH as before."""
        fake_bin.mkdir(parents=True, exist_ok=True)
        stubs = {"agy": HOST_STUB}
        if host != matrix.DEFAULT_HOST:
            stubs[HOST_PROGRAMS[host]] = PLUGIN_HOST_STUB
        for program, source in stubs.items():
            text = source.read_text(encoding="utf-8")
            # The plugin stand-in picks its host from the program name, so the .py keeps it.
            (fake_bin / f"{program}.py").write_text(text, encoding="utf-8")
            if self.windows:
                (fake_bin / f"{program}.cmd").write_text(f'@"{sys.executable}" "%~dp0{program}.py" %*\r\n',
                                                         encoding="utf-8")
            else:
                launcher = fake_bin / program
                launcher.write_text(f"#!{sys.executable}\n" + text, encoding="utf-8")
                launcher.chmod(0o755)

    # ---- process helpers ---------------------------------------------------------------
    def invoke(self, record, command, env, cwd, *, timeout=900, expected=None):
        started = time.monotonic()
        try:
            result = subprocess.run(list(map(str, command)), env=env, cwd=cwd, stdin=subprocess.DEVNULL,
                                    capture_output=True, timeout=timeout)
            code, out, err = result.returncode, result.stdout, result.stderr
        except subprocess.TimeoutExpired as error:
            code, out, err = None, error.stdout or b"", (error.stderr or b"") + b"\n[timed out: a command that waits for input asked a question]"
        record["events"].append({"command": list(map(str, command)), "exit_code": code,
                                 "elapsed_seconds": round(time.monotonic() - started, 2),
                                 "stdout_tail": out.decode(errors="replace")[-TAIL:],
                                 "stderr_tail": err.decode(errors="replace")[-TAIL:]})
        if expected is not None and code not in expected:
            raise ArrangeFailed(f"{Path(str(command[1] if len(command) > 1 else command[0])).name} "
                                f"{' '.join(map(str, command[2:6]))} exited {code}")
        return code, out.decode(errors="replace"), err.decode(errors="replace")

    def npm(self, record, env, cwd, *flags, expected=(0,)):
        return self.invoke(record, [self.node, self.npm_js, *flags], env, cwd, timeout=900, expected=expected)

    # ---- arrange -----------------------------------------------------------------------
    def npm_root(self, prefix: Path) -> Path:
        return prefix / "node_modules" if self.windows else prefix / "lib/node_modules"

    def arrange(self, run, work, record):
        version = self.args.version
        env = self.environment(work)
        user, project, prefix = work / "home", work / "project", work / "npm-prefix"
        project.mkdir()
        self.install_host_stub(work / "fake-bin", run.host)
        native = None
        if run.install == "npm":
            self.npm(record, env, work, "install", "--global", "--prefix", prefix, f"aigent-hive@{version}",
                     "--registry", PUBLIC)
            package = self.npm_root(prefix) / "aigent-hive"
            entry = [self.node, package / "bin/hive.cjs"]
            native = package / "node_modules/@aigent-hive" / self.platform_package / "bin" / self.executable
        else:
            pack = work / "pack"
            pack.mkdir()
            self.npm(record, env, pack, "pack", f"aigent-hive@{version}", "--registry", PUBLIC)
            archive = next(pack.glob("aigent-hive-*.tgz"))
            installer_name = "install.ps1" if self.windows else "install.sh"
            with tarfile.open(archive, "r:gz") as tar:
                try:
                    member = tar.getmember("package/" + installer_name)
                except KeyError:
                    raise NotApplicable(f"{version} shipped no {installer_name} direct installer") from None
                (pack / installer_name).write_bytes(tar.extractfile(member).read())
            installer, direct = pack / installer_name, work / "direct"
            if self.windows:
                powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
                self.invoke(record, [powershell, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
                                     installer, "-Version", version.split("-")[0], "-PackageVersion", version,
                                     "-Prefix", direct], env, work, expected=(0,))
            else:
                self.invoke(record, ["/bin/sh", installer], {**env, "AIGENT_HIVE_VERSION": version.split("-")[0],
                            "AIGENT_HIVE_PACKAGE_VERSION": version, "AIGENT_HIVE_PREFIX": str(direct)}, work, expected=(0,))
            native = direct / "bin" / self.executable
            entry = [native]
        if not native.is_file():
            raise ArrangeFailed(f"old native binary missing at {native}")
        answers = work / "user-answers.json"
        answers.write_text(json.dumps(user_answers(version, host=run.host, language=run.language)), encoding="utf-8")
        started = time.monotonic()
        self.invoke(record, [*entry, "setup", "--scope", "user", "--user-root", user, "--quick-answers", answers,
                             "--apply", "--output", "json"], env, work, expected=(0,))
        setup_seconds = time.monotonic() - started
        project_answers = yaml.safe_load(PROJECT_ANSWERS.read_text(encoding="utf-8"))
        project_answers["primary_host"] = run.host
        project_file = work / "project-answers.yml"
        project_file.write_text(yaml.safe_dump(project_answers, sort_keys=False), encoding="utf-8")
        self.invoke(record, [*entry, "setup", "--target", project, "--answers", project_file,
                             "--capabilities", PROJECT_CAPABILITIES[run.host], "--user-root", user, "--apply", "--output", "json"],
                    env, work, expected=(0,))
        registered = {p.resolve() for p in structure.registered_projects(user)}
        if project.resolve() not in registered:
            raise ArrangeFailed("old version did not register the project in ~/.hive/config/projects.yml")
        record["old_version_text"] = self.invoke(record, [*entry, "--version"], env, work, expected=(0,))[1].strip()
        if run.language != matrix.DEFAULT_LANGUAGE and "released" in record["old_version_text"]:
            raise ArrangeFailed(f"old version does not answer in {run.language}: {record['old_version_text'][:200]}")
        return {"env": env, "user": user, "project": project, "prefix": prefix, "entry": entry, "native": native,
                "answers": answers, "setup_seconds": setup_seconds, "host": run.host}

    def apply_state(self, state, ctx, work, record):
        user, project = ctx["user"], ctx["project"]
        if state == matrix.CLEAN:
            return None
        if state in {"tampered-progress", "completed-progress"}:
            if stale_state.find_progress(user) is None and matrix.parse(self.args.version) >= (0, 11, 0):
                # Save a real progress record with the old version's own command first.
                self.invoke(record, [*ctx["entry"], "setup", "--progress", "save", "--scope", "user", "--step",
                                     "update-matrix", "--quick-answers", ctx["answers"], "--user-root", user,
                                     "--output", "json"], ctx["env"], work)
            transform = stale_state.tamper_progress if state == "tampered-progress" else stale_state.complete_progress
            return stale_state.rewrite_progress(user, transform)
        if state == "crash-leftovers":
            toggled = work / "user-answers-toggled.json"
            interrupted = 0
            for index, delay in enumerate(stale_state.kill_delays(ctx["setup_seconds"])):
                toggled.write_text(json.dumps(user_answers(self.args.version, update_check=index % 2 == 0,
                                                           host=ctx["host"])), encoding="utf-8")
                process = subprocess.Popen([str(ctx["native"]), "setup", "--scope", "user", "--user-root", str(user),
                                            "--quick-answers", str(toggled), "--apply", "--output", "json"],
                                           env=ctx["env"], cwd=work, stdin=subprocess.DEVNULL,
                                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                time.sleep(delay)
                if process.poll() is None:
                    process.kill()
                    interrupted += 1
                process.wait()
            record["crash_interruptions"] = interrupted
            return None if interrupted else "every write finished before its kill point"
        if state == "host-lock":
            if not self.windows:
                return "mandatory file locks exist only on Windows"
            if ctx["host"] != "antigravity":
                return "Hive detects a held plugin folder only for the Antigravity stage"
            target = user / ".gemini/config/plugins/aigent-hive/skills/product-update/SKILL.md"
            if not target.is_file():
                raise ArrangeFailed("host stand-in holds no Hive plugin file to lock")
            ctx["lock"] = target
            return None
        if state == "crlf-checkout":
            return stale_state.apply_crlf(project)
        if state == "host-removed":
            return stale_state.apply_host_removed(work / "fake-bin", HOST_PROGRAMS[ctx["host"]])
        if state == "dev-ledger-done":
            return stale_state.apply_dev_ledger_done(user, project, self.args.product_version)
        raise ValueError(state)

    def sentinels(self, user, project) -> dict[Path, bytes]:
        files = {user / "README.txt": b"Synthetic user bytes.\r\n",
                 user / "Documents/notes.txt": "사용자 메모\n".encode(),
                 user / ".hive/knowledge/update-matrix-claim.md": b"# Update matrix claim\n\nPreserve this body.\n",
                 project / "README.md": b"# User project\n",
                 project / "src/main.py": b"print('user code')\n",
                 project / ".hive/team/roles/user-note.md": b"# User role note\nPreserve this body.\n"}
        for path, data in files.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            if not path.exists():
                path.write_bytes(data)
        return {path: path.read_bytes() for path in files}

    # ---- act ---------------------------------------------------------------------------
    def test_candidate(self) -> bool:
        """A numbered test candidate is only offered on the `test` channel, whatever registry
        holds it: without `--channel test` the program reads the stable channel and proposes
        the old stable instead (0.17.0-test.17 verdaccio run 48485717698)."""
        return self.args.registry == "public-test" or "-test" in self.args.package_version

    def channel_args(self) -> list[str]:
        if self.test_candidate() and matrix.supports_channel(self.args.version):
            return ["--channel", "test"]
        return []

    def rescue_command(self) -> list:
        # The rescue runs without a terminal, so it must carry --confirm like the README line.
        extra = ["--channel", "test"] if self.test_candidate() else []
        return [self.node, self.npx_js, "-y", f"aigent-hive@{self.tag}", "update", *extra, "--confirm"]

    def act(self, run, ctx, work, record, env):
        entry, user = ctx["entry"], ctx["user"]
        if run.path == "old-update":
            command = [*entry, "update", *self.channel_args()]
            if matrix.supports_channel(self.args.version):
                # 0.9.5+ accept --confirm and --user-root; bundle A rejects both (HOME is isolated).
                command += ["--confirm", "--user-root", str(user)]
            code, out, err = self.invoke(record, command, env, work)
            if run.state == "crash-leftovers" and (code != 0 or not self.candidate_installed(run, ctx)):
                # Interrupted setup writes can leave the first update on the old version. A user
                # runs `hive update` once more; that second attempt must succeed and leave a clean
                # state (probe run 48505825458: the second attempt passes). Exactly one retry.
                record["update_attempts"] = 2
                code, out, err = self.invoke(record, command, env, work)
            blocked = matrix.expected_old_update_block(self.args.version, run.state)
            stopped = code != 0
            if blocked is None:
                blocked = matrix.old_updater_refused_own_leftovers(run.state, code,
                                                                   self.old_program_kept(run, ctx))
                stopped = blocked is not None
            if stopped and blocked:
                record["blocked_by_design"] = blocked
                damaged = [str(p) for p, data in ctx["sentinels"].items() if not p.is_file() or p.read_bytes() != data]
                if damaged:
                    record["violations"].append(f"blocked old updater changed user bytes: {damaged}")
                code, *_ = self.invoke(record, self.rescue_command(), env, work)
            elif matrix.old_updater_saw_no_host(run.state, code, out + err):
                record["finished_by_next_command"] = True
                code, *_ = self.invoke(record, [*entry, *RECOVERY_COMMAND, "--user-root", str(user),
                                                "--output", "json"], env, work)
            return code
        if run.path == "rescue-npx":
            return self.invoke(record, self.rescue_command(), env, work)[0]
        if run.path == "npm-first-run":
            self.npm(record, env, work, "install", "--global", "--prefix", ctx["prefix"], f"aigent-hive@{self.tag}",
                     expected=None)
            first = [self.node, self.npm_root(ctx["prefix"]) / "aigent-hive/bin/hive.cjs"]
            return self.invoke(record, [*first, "setup", "--scope", "user", "--show", "--output", "json"], env, work)[0]
        if run.path == "agent-replay":
            skill = agent_replay.skill_path(self.args.version)
            if skill is None:
                raise ArrangeFailed("no update Skill for this version in harness/user-bases")

            retried = []

            def execute(argv):
                program = list(entry) if argv[0] == "hive" else [self.node, self.npx_js] if argv[0] == "npx" else None
                if program is None:
                    return 127, f"agent emulation refuses non-Hive program {argv[0]}"
                code, out, err = self.invoke(record, [*program, *argv[1:]], env, work)
                text = out + "\n" + err
                # 0.16.1 refuses an update without a terminal: "Software update approval is
                # required. Run in a terminal or pass --confirm; no update was installed." An agent
                # following that line passes --confirm. Retry exactly once, only on that refusal.
                if (code != 0 and not retried and "update" in argv and "--confirm" not in argv
                        and APPROVAL_REFUSAL in text):
                    retried.append(argv)
                    record["agent_confirm_retry"] = True
                    code, out, err = self.invoke(record, [*program, *argv[1:], "--confirm"], env, work)
                    text = out + "\n" + err
                return code, text

            def readme():
                # The registry serves a README only for the `latest` version, so `npm view` is
                # empty under the `test` tag. An agent reading the package page then sees the
                # README packed in the tarball; read that one (OV170-116).
                text = self.npm(record, env, work, "view", f"aigent-hive@{self.tag}", "readme", expected=None)[1]
                if text.strip():
                    return text
                pack = work / "readme-pack"
                pack.mkdir(exist_ok=True)
                code, out, _ = self.npm(record, env, work, "pack", f"aigent-hive@{self.tag}",
                                        "--pack-destination", pack, "--json", expected=None)
                if code != 0:
                    return ""
                archive = pack / json.loads(out)[0]["filename"]
                with tarfile.open(archive, "r:gz") as bundle:
                    member = bundle.extractfile("package/README.md")
                    return member.read().decode("utf-8", errors="replace") if member else ""

            receipt = agent_replay.replay(skill.read_text(encoding="utf-8"), execute, tag=self.tag,
                                          channel_args=self.channel_args(), readme=readme,
                                          followup_channel_args=self.rescue_command()[5:])
            record["agent_steps"] = receipt["steps"]
            return receipt["exit_code"]
        raise ValueError(run.path)

    def old_program_kept(self, run, ctx) -> bool:
        """The old release is still the installed program: no candidate bytes replaced it."""
        if run.install == "npm":
            manifest = self.npm_root(ctx["prefix"]) / "aigent-hive/package.json"
            if not manifest.is_file() or json.loads(manifest.read_text(encoding="utf-8")).get("version") != self.args.version:
                return False
        native = ctx["native"]
        if run.install == "npm":
            native = (self.npm_root(ctx["prefix"]) / "aigent-hive/node_modules/@aigent-hive" / self.platform_package
                      / "bin" / self.executable)
        return native.is_file() and sha(native) != self.candidate["binary_sha256"]

    def candidate_installed(self, run, ctx) -> bool:
        if run.install != "npm":
            # A direct install has no package manifest: the program file itself tells. An old
            # updater can exit 0 after it only finished its own interrupted setup (run
            # 51515288829, linux 0.16.1 old-update.direct.crash-leftovers).
            native = ctx["native"]
            return native.is_file() and sha(native) == self.candidate["binary_sha256"]
        manifest = self.npm_root(ctx["prefix"]) / "aigent-hive/package.json"
        if not manifest.is_file():
            return False
        return json.loads(manifest.read_text(encoding="utf-8")).get("version") == self.args.package_version

    # ---- assert ------------------------------------------------------------------------
    def check(self, run, ctx, work, record, env, code):
        problems = record["violations"]
        product = self.args.product_version
        # Read before any command runs: an ordinary command would already retry the host.
        pending_after_update = structure.pending_refresh_hosts(ctx["user"])
        if code != 0:
            problems.append(f"update path exit code {code}, expected 0")
        if run.install == "npm":
            manifest = self.npm_root(ctx["prefix"]) / "aigent-hive/package.json"
            installed = json.loads(manifest.read_text(encoding="utf-8")).get("version") if manifest.is_file() else None
            if installed != self.args.package_version:
                problems.append(f"npm global package is {installed}, expected {self.args.package_version}")
            entry = [self.node, self.npm_root(ctx["prefix"]) / "aigent-hive/bin/hive.cjs"]
            locked_version, locked_integrity = identity.lockfile_integrity(self.npm_root(ctx["prefix"]))
            tree = identity.installed_tree_sha256(self.npm_root(ctx["prefix"]) / "aigent-hive")
            record["installed_package_version"] = locked_version or installed
            record["installed_integrity"] = locked_integrity
            record["installed_tree_sha256"] = tree
            if record["installed_package_version"] != self.candidate["package_version"]:
                problems.append(f"installed npm package {record['installed_package_version']} is not the candidate "
                                f"{self.candidate['package_version']}")
            if locked_integrity is not None and locked_integrity != self.candidate["umbrella_integrity"]:
                problems.append(f"installed npm integrity {locked_integrity} is not the candidate "
                                f"{self.candidate['umbrella_integrity']}")
            if tree != self.candidate["umbrella_tree_sha256"]:
                problems.append(f"installed npm package files {tree} are not the candidate tarball files "
                                f"{self.candidate['umbrella_tree_sha256']}")
            native = (self.npm_root(ctx["prefix"]) / "aigent-hive/node_modules/@aigent-hive" / self.platform_package
                      / "bin" / self.executable)
        else:
            entry = [ctx["native"]]
            native = ctx["native"]
        record["installed_binary_sha256"] = sha(native) if native.is_file() else None
        if record["installed_binary_sha256"] != self.candidate["binary_sha256"]:
            problems.append(f"installed binary {record['installed_binary_sha256']} is not the candidate binary "
                            f"{self.candidate['binary_sha256']}")
        version_code, version_text, _ = self.invoke(record, [*entry, "--version"], env, work)
        if version_code != 0 or f"v{product}" not in version_text:
            problems.append(f"installed program reports {version_text.strip()[:200]!r}, expected v{product}")
        for path, data in ctx["sentinels"].items():
            if not path.is_file() or path.read_bytes() != data:
                problems.append(f"user bytes changed: {path.relative_to(work).as_posix()}")
        moved = structure.moved_settings_differences(ctx["answers_before"], ctx["project"],
                                                     normalize_newlines=run.state == "crlf-checkout")
        problems += [f"project answer not carried unchanged: {p}" for p in moved]
        show_code, show_text, _ = self.invoke(record, [*entry, "setup", "--scope", "user", "--user-root", ctx["user"],
                                                    "--show", "--output", "json"], env, work)
        try:
            stored = json.loads(show_text)["data"]["stored"]
        except (ValueError, KeyError, TypeError):
            stored = None
        if show_code != 0 or stored is None:
            problems.append("user settings cannot be shown after the update")
        else:
            expected = user_answers(self.args.version, host=run.host, language=run.language)
            keys = ["interface_language", "selected_hosts", "wiki", "profile", "persona", "skills"]
            if run.state != "crash-leftovers":
                keys.append("update_check")
            problems += [f"user setting changed: {key}" for key in keys if stored.get(key) != expected[key]]
        if run.state not in HOST_STATES:
            problems += self.host_problems(work, ctx["user"], product, run.host)
        else:
            problems += self.recovery_problems(run, ctx, work, record, env, entry, pending_after_update)
        for scope, found in structure.violations(ctx["user"], product, self.args.version).items():
            problems += [f"{'user root' if scope == 'user-root' else 'project ' + Path(scope).name}: {f}" for f in found]
        record["pending_questions_deferred"] = (ctx["user"] / ".hive/config/pending-questions.yml").is_file()

    def recovery_problems(self, run, ctx, work, record, env, entry, pending_after_update):
        """A locked or removed host is left pending, then refreshed by the next ordinary command
        once the lock is gone (`act` already closed it) or the host program is back (U6)."""
        host, product = run.host, self.args.product_version
        record["pending_after_update"] = sorted(pending_after_update)
        if host not in pending_after_update:
            return [f"no pending host refresh record for {host} after the update ({PENDING_RECORD})"]
        if run.state == "host-removed":
            self.install_host_stub(work / "fake-bin", host)
        self.invoke(record, [*entry, *RECOVERY_COMMAND, "--user-root", ctx["user"], "--output", "json"], env, work)
        still = structure.pending_refresh_hosts(ctx["user"])
        record["pending_after_recovery"] = sorted(still)
        problems = [f"pending host refresh for {host} remains after the host is usable again"] if host in still else []
        problems += [f"after recovery: {problem}" for problem in self.host_problems(work, ctx["user"], product, host)]
        return problems

    def host_problems(self, work, user, product, host=matrix.DEFAULT_HOST):
        if host != matrix.DEFAULT_HOST:
            return self.plugin_host_problems(work, user, product, host)
        problems = []
        state_file = work / "host.jsonl.antigravity.state"
        state = json.loads(state_file.read_text(encoding="utf-8")) if state_file.is_file() else {}
        stage = Path(str(state.get("stage", "")))
        if not state.get("plugin") or not state.get("stage") or not stage.is_dir():
            return ["host stand-in has no Hive plugin after the update"]
        if not (stage / "skills/product-update/SKILL.md").is_file():
            problems.append("host plugin lacks the product-update Skill")
        # The Antigravity and Claude plugin manifests carry the package version (OV170-238), so
        # every numbered test is a distinct plugin version; the Codex manifest keeps the product.
        package = self.args.package_version
        for manifest in (stage / "plugin.json", stage / ".claude-plugin/plugin.json"):
            if manifest.is_file():
                version = json.loads(manifest.read_text(encoding="utf-8")).get("version")
                if version is not None and version != package:
                    problems.append(f"host plugin {manifest.relative_to(stage).as_posix()} is {version}, expected {package}")
        return problems

    def plugin_host_problems(self, work, user, product, host):
        """Codex or Claude stand-in: the plugin is added from Hive's marketplace copy, reports the
        candidate version (Claude: package version, Codex: product version), and that copy
        carries the product-update Skill."""
        state_file = work / f"host.jsonl.{host}.state"
        state = json.loads(state_file.read_text(encoding="utf-8")) if state_file.is_file() else {}
        if not state.get("marketplace") or not state.get("plugin"):
            return [f"{host} stand-in has no Hive marketplace and plugin after the update"]
        problems = []
        copy = user / ".hive/marketplaces" / host / "plugins/aigent-hive"
        if not (copy / "skills/product-update/SKILL.md").is_file():
            problems.append(f"{host} plugin copy lacks the product-update Skill")
        expected = self.args.package_version if host == "claude" else product
        if state.get("version") != expected:
            problems.append(f"{host} plugin reports {state.get('version')}, expected {expected}")
        return problems

    # ---- one run -----------------------------------------------------------------------
    def run_one(self, run, index):
        work = self.args.work / f"{index:02d}-{run.id}"
        work.mkdir(parents=True)
        record = {"id": run.id, **run.__dict__, "status": "fail", "reason": None, "events": [], "violations": []}
        started = time.monotonic()
        try:
            if not matrix.provable(run.path, self.args.registry):
                record.update(status="unprovable", reason="old release binaries read registry.npmjs.org over bundled "
                              "TLS roots; this path needs --registry public-test")
                return record
            ctx = self.arrange(run, work, record)
            reason = self.apply_state(run.state, ctx, work, record)
            if reason:
                record.update(status="not-applicable", reason=reason)
                return record
            ctx["sentinels"] = self.sentinels(ctx["user"], ctx["project"])
            ctx["answers_before"] = {p: (ctx["project"] / p).read_bytes() for p in structure.user_answer_paths()
                                     if (ctx["project"] / p).is_file()}
            env = {**ctx["env"], "NPM_CONFIG_REGISTRY": self.registry_url}
            if ctx.get("lock"):
                with stale_state.HostLock(ctx["lock"]):
                    code = self.act(run, ctx, work, record, env)
            else:
                code = self.act(run, ctx, work, record, env)
            self.check(run, ctx, work, record, env, code)
            record["status"] = "pass" if not record["violations"] else "fail"
        except NotApplicable as error:
            record.update(status="not-applicable", reason=str(error))
        except ArrangeFailed as error:
            record.update(status="arrange-failed", reason=str(error))
        except Exception as error:  # noqa: BLE001 - every failure must land in the receipt
            record.update(status="fail", reason=f"{type(error).__name__}: {error}"[:TAIL])
        finally:
            record["elapsed_seconds"] = round(time.monotonic() - started, 1)
        return record


def outcome_lines(record) -> list[str]:
    """Job-log lines for one run: its status, then every violation on its own line."""
    return [f"{record['id']}: {record['status']} {record.get('reason') or ''}".rstrip(),
            *(f"  violation: {violation}" for violation in record["violations"])]


def failure_trace(record, work: Path, limit: int = 400) -> list[str]:
    """Job-log lines for a failed run: every command with its exit number and the end of its
    output. The receipt holds the same; a session that cannot download artifacts reads these."""
    lines = [f"  {key}: {record[key]}" for key in ("update_attempts", "blocked_by_design") if key in record]
    for event in record["events"]:
        command = " ".join(Path(part).name if "/" in part or "\\" in part else part for part in event["command"])
        tail = (event["stderr_tail"].strip() or event["stdout_tail"].strip())[-limit:]
        for path in (str(work), str(work).replace("\\", "/")):
            tail = tail.replace(path, "<work>")
        lines.append(f"  {command[:200]} -> exit {event['exit_code']}: {tail!r}")
    return lines


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope", choices=matrix.SCOPES, required=True)
    parser.add_argument("--registry", choices=matrix.REGISTRIES, required=True)
    parser.add_argument("--os", choices=tuple(matrix.RUNNERS), required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--package-version", required=True)
    parser.add_argument("--product-version", required=True)
    parser.add_argument("--candidate-dir", type=Path, help="candidate npm archives (verdaccio registry)")
    parser.add_argument("--verdaccio-bin", type=Path, help="node_modules/verdaccio/bin/verdaccio")
    parser.add_argument("--work", type=Path)
    parser.add_argument("--npm-cache", type=Path)
    parser.add_argument("--receipt", type=Path)
    parser.add_argument("--place", choices=place.KINDS, default=place.GITHUB,
                        help="local-vm: a fresh clone started by local_vm.py; refused on every other machine")
    parser.add_argument("--clone-nonce", help="one-time value of the clone (local-vm only)")
    parser.add_argument("--plan-only", action="store_true", help="print planned runs; run nothing")
    args = parser.parse_args(argv)
    if not (matrix.STABLE.match(args.product_version) and
            (args.package_version == args.product_version or args.package_version.startswith(args.product_version + "-test."))):
        parser.error("package version must be the product version or its numbered test")
    runs = matrix.runs_for(args.scope, args.os, args.version, args.registry)
    if args.plan_only:
        print(json.dumps([run.id for run in runs], indent=2))
        return 0
    try:
        if args.place == place.LOCAL_VM:
            if args.os != "macos" or args.registry != "public-test":
                parser.error("--place local-vm runs only macOS cells of the public-test registry")
            where = place.require_local_vm({"nonce": args.clone_nonce, "os": args.os, "version": args.version,
                                            "package_version": args.package_version})
            os.environ["PATH"] = f"{place.TOOLS}:{place.SYSTEM_PATH}"
            allowed, label = Path(place.VM_HOME, place.RUN_FOLDER).resolve(), "the run folder of the clone"
        else:
            where = place.require_github()
            allowed, label = Path(os.environ["RUNNER_TEMP"]).resolve(), "RUNNER_TEMP"
    except place.Refused as error:
        parser.error(f"the update matrix runs real public binaries and needs a GitHub-hosted runner or a "
                     f"disposable macOS virtual machine; {error}")
    for name in ("work", "npm_cache", "receipt"):
        value = getattr(args, name)
        if value is None or not value.resolve().is_relative_to(allowed):
            parser.error(f"--{name.replace('_', '-')} must be inside {label}")
    args.work = args.work.resolve()
    if args.work.exists():
        parser.error("--work must not exist yet")
    args.work.mkdir(parents=True)
    cell = Cell(args)
    where.setdefault("tools", cell.tool_versions())
    records = []
    registry_context = None
    if args.registry == "verdaccio":
        if not (args.candidate_dir and args.verdaccio_bin):
            parser.error("verdaccio registry needs --candidate-dir and --verdaccio-bin")
        archives = local_registry.candidate_archives(args.candidate_dir, args.package_version)
        env = {**os.environ, "NPM_CONFIG_CACHE": str(args.npm_cache)}
        registry_context = local_registry.Verdaccio(args.work / "verdaccio", args.verdaccio_bin, cell.node, cell.npm_js, env)
        registry_context.__enter__()
        registry_context.publish(archives, "latest", args.package_version)
        if "-test" in args.package_version:
            # `--channel test` reads the `test` tag: the local registry holds it too.
            registry_context.add_tag("test", args.package_version)
    candidate, problems = None, []
    try:
        test_tag = (lambda: identity.fetch_json(PUBLIC + "/-/package/aigent-hive/dist-tags").get("test")
                    if args.registry == "public-test" else None)
        tag_at_start = test_tag()
        if args.registry == "public-test" and tag_at_start != args.package_version:
            problems.append(f"npm test tag is {tag_at_start}, not the candidate {args.package_version}")
        candidate = identity.candidate_identity(cell.registry_url, args.package_version, cell.platform_package,
                                                cell.executable)
        if candidate["product_version"] != args.product_version:
            problems.append(f"candidate product {candidate['product_version']} is not {args.product_version}")
        cell.candidate = candidate
        if not problems:
            for index, run in enumerate(runs):
                record = cell.run_one(run, index)
                records.append(record)
                print("\n".join(outcome_lines(record)), flush=True)
                if record["status"] == "fail":
                    print("\n".join(failure_trace(record, args.work)), flush=True)
        tag_at_end = test_tag()
        if args.registry == "public-test" and tag_at_end != tag_at_start:
            problems.append(f"npm test tag moved from {tag_at_start} to {tag_at_end} during the job")
        if candidate:
            candidate.update(test_tag_at_start=tag_at_start, test_tag_at_end=tag_at_end)
    except Exception as error:  # noqa: BLE001 - the receipt must say why no run was judged
        problems.append(f"candidate identity failed: {type(error).__name__}: {error}"[:TAIL])
    finally:
        if registry_context:
            registry_context.__exit__(None, None, None)
    verdict = ("pass" if records and not problems and all(r["status"] in {"pass", "not-applicable"} for r in records)
               else "fail")
    receipt = {"schema_version": 3, "place": where, "scope": args.scope, "registry": args.registry, "os": args.os,
               "platform_package": cell.platform_package, "version": args.version,
               "bundle": matrix.bundle(args.version), "package_version": args.package_version,
               "product_version": args.product_version, "candidate": candidate, "problems": problems,
               "runs": records, "verdict": verdict}
    args.receipt.parent.mkdir(parents=True, exist_ok=True)
    args.receipt.write_text(json.dumps(receipt, indent=2, ensure_ascii=False), encoding="utf-8")
    return 0 if verdict == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
