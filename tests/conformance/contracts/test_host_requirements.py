"""Host versions Hive features need live in one table, and an update runs only on a yes (OV170-248)."""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess
import sys

from tests.conformance.support.harness import Phase1CliTestCase, REPOSITORY_ROOT

TABLE = "crates/hive-core/src/host_requirements.rs"
VERSION = r"\d+\.\d+\.\d+"
# A limit written in code: a version tuple constant, a minimum field or a range literal.
LIMITS = (
    re.compile(r"\(u64, u64, u64\)\s*=\s*\(\d+, \d+, \d+\)"),
    re.compile(r"HostVersion\s*=\s*\(\d+, \d+, \d+\)"),
    re.compile(rf'minimum_version:\s*(?:Some\()?"{VERSION}"'),
    re.compile(rf'">={VERSION} <{VERSION}"'),
)
# The ranges older releases recorded in ownership manifests. They describe the past, so they
# must not follow the table.
RECORDED = {
    "crates/hive-cli/src/user_install.rs": {
        '">=0.145.0 <1.0.0"', '">=2.1.0 <3.0.0"', '">=1.1.7 <1.2.0"', '">=1.1.7 <2.0.0"',
        '">=2.3.1 <3.0.0"',
    },
}
# Versions of Hive itself, not of a host program.
RECORDED["crates/hive-render/src/lib.rs"] = {"(u64, u64, u64) = (0, 8, 0)"}
# Sentences that tell the user a version.
TOLD = re.compile(rf"(?:Claude Code|desktop app|Codex|agy) \(?({VERSION})(?= or later|\)|;)|\(({VERSION}) or later\)")
TOLD_FILES = ("crates/hive-cli/src/usage_control.rs", "crates/hive-cli/src/user_setup/claude_statusline.rs")

FAKE = '''import pathlib, sys
here = pathlib.Path(__file__).parent
version = here / "version.txt"
if sys.argv[1:] == ["--version"]:
    print("codex-cli " + version.read_text().strip())
elif sys.argv[1:] == ["update"]:
    with (here / "updates.txt").open("a") as log:
        log.write("update\\n")
    if (here / "fail").exists():
        print("EBUSY: codex is in use", file=sys.stderr)
        sys.exit(7)
    version.write_text((here / "next.txt").read_text())
else:
    sys.exit(9)
'''


# Tests and fixtures that show Hive's questions on a terminal of their own.
TERMINAL = re.compile(r"pty\.(?:fork|openpty)\(|CREATE_NEW_CONSOLE")
STAND_IN = {
    "codex": re.compile(rf"codex-cli ({VERSION})"),
    "claude": re.compile(rf"({VERSION}) \(Claude Code\)"),
    "antigravity": re.compile(rf"""(?:print\(|else |"antigravity": )['"]({VERSION})['"]"""),
}
# A stand-in written by one of these classes is used by name in other files.
SHARED_STAND_INS = {
    "ProjectLifecycleConformance": "tests/conformance/integration/test_project_lifecycle.py",
    "ConnectedSetupLifecycleConformance": "tests/conformance/integration/test_connected_setup_lifecycle.py",
}
# Files that answer the host update question, with the code that does it.
ANSWERS_THE_QUESTION = {
    # Every question gets Enter, which means "later".
    "tests/conformance/contracts/test_upgrade_contract.py": 'os.write(primary, b"\\r")',
}


def asked_minimums() -> dict[str, tuple[int, ...]]:
    """The version below which setup asks to update each terminal host, from the table."""
    rows = re.findall(r"row\(Host::(\w+), Surface::Terminal, HostFeature::(\w+), Some\(\((\d+), (\d+), (\d+)\)\)",
                      (REPOSITORY_ROOT / TABLE).read_text(encoding="utf-8"))
    found: dict[str, tuple[int, ...]] = {}
    for host, feature, *version in rows:
        # Hive never asks because of the spend limit (host_update.rs, `Facts::counts`).
        if feature != "SpendLimit":
            found[host.lower()] = max(found.get(host.lower(), ()), tuple(map(int, version)))
    return found


def old_stand_ins(text: str) -> list[str]:
    """Pretend host programs of one terminal test that are too old and so raise the question."""
    if not TERMINAL.search(text):
        return []
    borrowed = [(REPOSITORY_ROOT / path).read_text(encoding="utf-8")
                for name, path in SHARED_STAND_INS.items() if name in text]
    borrowed_hosts = set(re.findall(r"""(?:_write_fake_host|repr)\(["'](\w+)["']\)""", text))
    replaced = re.findall(r"""\.replace\("([^"]+)", "([^"]+)"\)""", text)
    found = []
    for source, hosts in [(text, set(STAND_IN)), *((source, borrowed_hosts) for source in borrowed)]:
        for old, new in replaced:
            source = source.replace(old, new)
        for host, minimum in asked_minimums().items():
            if host in hosts:
                found += [f"{host} {version}" for version in STAND_IN[host].findall(source)
                          if tuple(map(int, version.split("."))) < minimum]
    return sorted(set(found))


def product_code(text: str) -> str:
    """The source without comments and without what follows its test module."""
    text = re.split(r"\n#\[cfg\(test\)\]\n(?:#\[path[^\n]*\n)?mod \w*tests\b", text)[0]
    return re.sub(r"^\s*//.*$", "", text, flags=re.MULTILINE)


def limits_outside_the_table(relative: str, text: str) -> list[str]:
    allowed = RECORDED.get(relative, set())
    return [match for pattern in LIMITS for match in pattern.findall(product_code(text))
            if match not in allowed]


class HostRequirementTableTests(Phase1CliTestCase):
    def test_no_minimum_version_lives_outside_the_table(self) -> None:
        found = {}
        for path in sorted((REPOSITORY_ROOT / "crates").glob("*/src/**/*.rs")):
            relative = path.relative_to(REPOSITORY_ROOT).as_posix()
            if relative == TABLE or path.stem.endswith("tests") or "tests" in path.parts:
                continue
            limits = limits_outside_the_table(relative, path.read_text(encoding="utf-8"))
            if limits:
                found[relative] = limits
        self.assertEqual(found, {}, f"register these versions in {TABLE}")

    def test_the_check_sees_each_way_to_write_a_limit(self) -> None:
        for text in (
            "const MIN: (u64, u64, u64) = (2, 1, 287);",
            "const MIN: HostVersion = (2, 1, 287);",
            'minimum_version: "2.1.163".to_owned(),',
            'range: ">=9.9.9 <10.0.0",',
        ):
            self.assertEqual(len(limits_outside_the_table("new.rs", text)), 1, text)
        self.assertEqual(limits_outside_the_table("new.rs", '// minimum_version: "2.1.163"'), [])
        self.assertEqual(limits_outside_the_table(
            "new.rs", '\n#[cfg(test)]\nmod tests {\nminimum_version: "2.1.163"'), [])

    def test_a_terminal_test_never_meets_an_update_question_it_does_not_answer(self) -> None:
        # OV170-291: setup asks about a host older than the table says. A terminal test that
        # does not expect the question waits for the next screen until its time limit.
        self.assertEqual(set(asked_minimums()), set(STAND_IN))
        found, checked = {}, 0
        for path in sorted((REPOSITORY_ROOT / "tests").glob("**/*.py")):
            relative = path.relative_to(REPOSITORY_ROOT)
            if relative.parts[1] not in {"conformance", "fixtures"} or path == Path(__file__).resolve():
                continue
            text = path.read_text(encoding="utf-8")
            checked += bool(TERMINAL.search(text))
            answer = ANSWERS_THE_QUESTION.get(relative.as_posix())
            if answer:
                self.assertIn(answer, text, relative)
            elif old := old_stand_ins(text):
                found[relative.as_posix()] = old
        self.assertGreater(checked, 5)
        self.assertEqual(found, {}, "raise the pretend version to the minimum in the table, or answer the question")

    def test_the_terminal_check_sees_each_way_to_declare_an_old_host(self) -> None:
        shared = 'pty.fork()\nProjectLifecycleConformance()._write_fake_host("codex")\n'
        for text, expected in (
            ("pty.fork()\nprint('codex-cli 0.146.9')", ["codex 0.146.9"]),
            ("CREATE_NEW_CONSOLE\nif args==['--version']:print('1.1.7')", ["antigravity 1.1.7"]),
            ('pty.openpty()\nprint("2.1.0 (Claude Code)")', ["claude 2.1.0"]),
            (shared, ["codex 0.145.0"]),
            (shared + 'body.replace("codex-cli 0.145.0", "codex-cli 0.147.0")', []),
            ("pty.fork()\nprint('codex-cli 0.147.0')", []),
            ("print('codex-cli 0.145.0')", []),
        ):
            self.assertEqual(old_stand_ins(text), expected, text)

    def test_versions_told_to_the_user_are_in_the_table(self) -> None:
        table = {".".join(match) for match in re.findall(
            r"\((\d+), (\d+), (\d+)\)", (REPOSITORY_ROOT / TABLE).read_text(encoding="utf-8"))}
        for relative in TOLD_FILES:
            text = product_code((REPOSITORY_ROOT / relative).read_text(encoding="utf-8"))
            told = {first or second for first, second in TOLD.findall(text)}
            self.assertTrue(told, relative)
            self.assertLessEqual(told, table, relative)


class HostUpdateCommandTests(Phase1CliTestCase):
    """The real `hive` program with a pretend Codex; no real host program is on its PATH."""

    def setUp(self) -> None:
        super().setUp()
        self.root = (self.work_root / "host-update-user").resolve()
        (self.root / ".hive/config").mkdir(parents=True)
        (self.root / ".hive/config/user-setup.yml").write_text(
            "schema_version: 1\ninterface_language: ko\nwiki:\n  enabled: true\n  language: both\n"
            "  backend: markdown\nprofile:\n  contexts:\n    - non-developer\npersona:\n"
            "  id: balanced\nselected_hosts:\n  - codex\nskills:\n  mode: all\nupdate_check:\n"
            "  enabled: false\nusage_monitor:\n  enabled: true\n  stop_remaining_percent: 20\n"
            "  codexbar_fallback_enabled: false\n  project_overrides: {}\n", encoding="utf-8")
        self.host = self.root / "host-bin"
        self.host.mkdir()
        (self.host / "codex.py").write_text(FAKE, encoding="utf-8")
        python = Path(sys.executable)
        if os.name == "nt":
            (self.host / "codex.cmd").write_text(
                f'@"{python}" "%~dp0codex.py" %*\r\n', encoding="utf-8")
        else:
            script = self.host / "codex"
            script.write_text(
                f'#!/bin/sh\nexec "{python}" "{self.host / "codex.py"}" "$@"\n', encoding="utf-8")
            script.chmod(0o755)
        self.version("0.140.0", "0.179.0")

    def version(self, now: str, after: str) -> None:
        (self.host / "version.txt").write_text(now)
        (self.host / "next.txt").write_text(after)

    def updates(self) -> int:
        log = self.host / "updates.txt"
        return len(log.read_text().splitlines()) if log.exists() else 0

    def hive(self, *arguments: str, stdin: str = "") -> subprocess.CompletedProcess[str]:
        kept = {name: value for name, value in os.environ.items()
                if name.upper() in {"SYSTEMROOT", "COMSPEC", "PATHEXT", "TEMP", "TMP", "TMPDIR"}}
        system = [str(Path(os.environ["SYSTEMROOT"]) / "System32")] if os.name == "nt" else ["/usr/bin", "/bin"]
        kept.update(HOME=str(self.root), USERPROFILE=str(self.root),
                    PATH=os.pathsep.join([str(self.host), *system]))
        return subprocess.run([str(self.hive_binary), *arguments], input=stdin, env=kept,
                              cwd=self.root, capture_output=True, text=True, encoding="utf-8",
                              timeout=60)

    def update(self, *answer: str) -> dict:
        output = self.hive("host", "update", "--host", "codex", *answer,
                           "--user-root", str(self.root), "--output", "json")
        result = json.loads(output.stdout)
        self.assertEqual(result["exit_code"], output.returncode, output.stderr)
        return result

    def test_a_preview_runs_nothing_and_a_yes_updates_once(self) -> None:
        preview = self.update()
        self.assertEqual(preview["code"], "hive.host-update-preview")
        self.assertEqual(preview["data"]["command"], "codex update")
        self.assertEqual(self.updates(), 0)
        done = self.update("--confirm")
        self.assertEqual(done["code"], "hive.host-updated", done["message"])
        self.assertEqual((done["data"]["version_before"], done["data"]["version_after"]),
                         ("0.140.0", "0.179.0"))
        self.assertEqual(self.update("--confirm")["code"], "hive.host-update-not-needed")
        self.assertEqual(self.updates(), 1)

    def test_a_failure_and_a_version_still_too_old_are_no_success(self) -> None:
        (self.host / "fail").write_text("")
        failed = self.update("--confirm")
        self.assertEqual((failed["code"], failed["exit_code"]), ("hive.host-update-failed", 1))
        self.assertIn("EBUSY: codex is in use", failed["message"])
        (self.host / "fail").unlink()
        self.version("0.140.0", "0.146.0")
        still = self.update("--confirm")
        self.assertEqual((still["code"], still["exit_code"]), ("hive.host-update-still-old", 5))

    def test_the_doctor_and_a_new_session_name_the_old_host(self) -> None:
        doctor = json.loads(self.hive("doctor", "--output", "json").stdout)
        self.assertEqual(doctor["code"], "hive.doctor-host-version")
        self.assertIn("0.147.0", doctor["next_action"])
        shown = self.hive("doctor").stdout
        self.assertIn("Codex(터미널) 0.140.0", shown)
        event = json.dumps({"hook_event_name": "SessionStart", "session_id": "s-1",
                            "cwd": str(self.root / "host-bin")})
        start = ("project", "sync", "--hook", "codex", "--target", str(self.host))
        first = self.hive(*start, stdin=event).stdout
        self.assertIn("0.147.0", first)
        self.assertIn("`codex update`", first)
        self.assertIn("hive host update --host <codex> --confirm", first)
        self.assertNotIn("0.147.0", self.hive(*start, stdin=event).stdout)
        self.assertEqual(self.updates(), 0)


if __name__ == "__main__":
    import unittest

    unittest.main()
