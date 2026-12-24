"""A terminal test never meets a host update question that it does not answer (OV170-291)."""

from __future__ import annotations

from pathlib import Path
import re
import unittest

from tests.conformance.support.harness import REPOSITORY_ROOT

TABLE = "crates/hive-core/src/host_requirements.rs"
VERSION = r"\d+\.\d+\.\d+"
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
# A stand-in program that other files run by its file name. A file may give its own newer version.
RUN_BY_NAME = {"agy-stub.py": ("antigravity", "tests/fixtures/native-orchestration/agy-stub.py")}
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
    for name, (host, path) in RUN_BY_NAME.items():
        if name in text and not STAND_IN[host].search(text):
            found += [f"{host} {version}" for version in
                      STAND_IN[host].findall((REPOSITORY_ROOT / path).read_text(encoding="utf-8"))
                      if tuple(map(int, version.split("."))) < asked_minimums()[host]]
    return sorted(set(found))


class TerminalStandInTests(unittest.TestCase):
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
            ("CREATE_NEW_CONSOLE\nstub = 'agy-stub.py'", ["antigravity 1.1.7"]),
            ("CREATE_NEW_CONSOLE\nstub = 'agy-stub.py'\nprint('1.1.18')", []),
        ):
            self.assertEqual(old_stand_ins(text), expected, text)


if __name__ == "__main__":
    unittest.main()
