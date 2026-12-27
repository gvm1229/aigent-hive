from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[3]
CHECKER = ROOT / "scripts/check-release-notes.py"
# `bash` on a Windows PATH may be the WSL launcher, which does not see this environment.
GIT_BASH = Path(os.environ.get("ProgramFiles", "C:/Program Files")) / "Git/bin/bash.exe"


def note(*, english_compatibility_id: str = "COMPAT-01", korean_compatibility_id: str = "COMPAT-01") -> str:
    return f"""# Aigent Hive 0.9.4

## English

### Scope

- [SCOPE-01] Add the verified Hive projection validation contract.

### Compatibility

- [{english_compatibility_id}] Keep Markdown as the canonical knowledge source.

### Verification

- [VERIFY-01] Run the release candidate checks on Windows x64.

### Publication

- [PUBLISH-01] Publish one numbered test release before stable publication.

## 한국어

### 범위

- [SCOPE-01] 검증된 Hive 투영 검사 계약 추가.

### 호환성

- [{korean_compatibility_id}] Markdown을 지식 정본으로 유지.

### 검증

- [VERIFY-01] Windows x64에서 출시 후보 검사 실행.

### 게시

- [PUBLISH-01] 정식 게시 전에 번호가 있는 시험판 한 개 게시.
"""


class ReleaseNoteContract(unittest.TestCase):
    def test_version_validator_rejects_each_stale_host_and_provider_before_packaging(self) -> None:
        script = (ROOT / "scripts/check-release-version.sh").read_text(encoding="utf-8")
        program = script.split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
        for stale in ("codex", "claude", "antigravity", "Copier"):
            with self.subTest(stale=stale), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                for host in ("codex", "claude"):
                    path = root / f"harness/plugins/aigent-hive/.{host}-plugin/plugin.json"
                    path.parent.mkdir(parents=True)
                    path.write_text(json.dumps({"version": "0.1.0" if host == stale else "0.1.1"}), encoding="utf-8")
                antigravity = root / "harness/plugins/aigent-hive/plugin.json"
                antigravity.write_text(json.dumps({"version": "0.1.0" if stale == "antigravity" else "0.1.1"}), encoding="utf-8")
                provider = root / "harness/template/.hive/config/skill-providers.json.jinja"
                provider.parent.mkdir(parents=True)
                provider.write_text(json.dumps({"product_version": "0.1.0" if stale == "Copier" else "0.1.1"}), encoding="utf-8")
                result = subprocess.run([sys.executable, "-", "0.1.1"], input=program,
                                        cwd=root, capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"{stale} ", result.stderr)
                self.assertIn("metadata version differs", result.stderr)

    def test_current_product_release_note_is_valid(self) -> None:
        version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
        result = subprocess.run(
            [sys.executable, str(CHECKER), "--version", version,
             "--path", str(ROOT / f"docs/releases/{version}.md")],
            cwd=ROOT, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_current_source_version_metadata_passes_release_validator(self) -> None:
        version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
        script = (ROOT / "scripts/check-release-version.sh").read_text(encoding="utf-8")
        program = script.split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
        result = subprocess.run(
            [sys.executable, "-", version], input=program,
            cwd=ROOT, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    @unittest.skipUnless(os.name != "nt" or GIT_BASH.is_file(), "no Git Bash")
    def test_version_check_asks_the_named_program_and_never_compiles_for_it(self) -> None:
        cargo = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]
        version, date = cargo["package"]["version"], cargo["metadata"]["hive"]["release-date"]
        test = f"{version}-test.7"

        def check(*arguments: str, product=version, package=version, released=date, code="hive.version", fails=False):
            with tempfile.TemporaryDirectory() as folder:
                shown = json.dumps({"code": code, "data": {"package_version": package, "product_version": product,
                                                           "release_date": released}}, separators=(",", ":"))
                for name, body in (("cargo", "touch \"$0.used\"; exit 9"),
                                   ("hive", f"echo '{shown}'; exit {4 if fails else 0}")):
                    program = Path(folder) / name
                    program.write_bytes(f"#!/bin/sh\n{body}\n".encode())
                    program.chmod(0o755)
                command = 'PATH="$1:$PATH"; folder=$1; shift; exec sh scripts/check-release-version.sh "$@"'
                folder_path = Path(folder).as_posix()
                if os.name == "nt":
                    command = 'set -- "$(cygpath "$1")" "${@:2}"; ' + command
                done = subprocess.run(
                    [str(GIT_BASH) if os.name == "nt" else "bash", "-c", command, "check", folder_path,
                     *(argument.replace("HIVE", f"{folder_path}/hive") for argument in arguments)],
                    cwd=ROOT, capture_output=True, text=True, encoding="utf-8", check=False)
                return done.returncode, (Path(folder) / "cargo.used").exists()

        self.assertEqual(check(version, "--source-only"), (0, False))
        self.assertEqual(check(version, "--binary", "HIVE"), (0, False))
        exact = (version, "--binary", "HIVE", "--package-version", test, "--release-date", "2030-01-02")
        self.assertEqual(check(*exact, package=test, released="2030-01-02"), (0, False))
        # Without an option the script still compiles, so a caller cannot lose the check by accident.
        self.assertEqual(check(version), (9, True))
        for name, wrong in (("product", {"product": "9.9.9"}), ("package", {"package": f"{version}-test.8"}),
                            ("longer package", {"package": f"{test}0"}), ("date", {"released": "2030-01-03"}),
                            ("other answer", {"code": "hive.other"})):
            with self.subTest(wrong=name):
                self.assertEqual(check(*exact, **{"package": test, "released": "2030-01-02", **wrong}), (3, False))
        self.assertEqual(check(*exact, package=test, released="2030-01-02", fails=True), (4, False))
        self.assertEqual(check("9.9.9", "--source-only"), (3, False))
        for arguments in ((), (version, "--binary"), (version, "--source-only", "x"), (version, "--unknown"),
                          exact[:5], (*exact[:4], "", *exact[5:])):
            with self.subTest(arguments=arguments):
                self.assertEqual(check(*arguments), (2, False))

    def run_checker(self, content: str) -> subprocess.CompletedProcess[str]:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "0.9.4.md"
            path.write_text(content, encoding="utf-8")
            return subprocess.run(
                [sys.executable, str(CHECKER), "--version", "0.9.4", "--path", str(path)],
                cwd=ROOT,
                check=False,
                capture_output=True,
                text=True,
            )

    def test_accepts_english_first_equivalent_bilingual_release_note(self) -> None:
        result = self.run_checker(note())
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_different_required_fact_ids(self) -> None:
        result = self.run_checker(note(korean_compatibility_id="COMPAT-02"))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("fact IDs differ", result.stderr)

    def test_rejects_non_simplified_english(self) -> None:
        result = self.run_checker(note().replace("Add the verified", "We can easily add the verified"))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not ASD-STE100 concise", result.stderr)

    def test_rejects_an_overlong_english_fact(self) -> None:
        result = self.run_checker(note().replace(
            "Run the release candidate checks on Windows x64.",
            " ".join(["Verify"] * 26) + ".",
        ))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exceeds 25 words", result.stderr)

    def test_rejects_ordinary_english_in_korean_section(self) -> None:
        result = self.run_checker(note().replace("검증된 Hive 투영 검사 계약 추가.", "the Hive 투영 검사 계약 추가."))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("ordinary English prose", result.stderr)

    def test_publication_workflow_checks_the_canonical_release_note(self) -> None:
        workflow = (ROOT / ".github/workflows/release-publish.yml").read_text(encoding="utf-8")
        self.assertIn("python3 scripts/check-release-notes.py", workflow)
        self.assertIn('--version "$PRODUCT_VERSION"', workflow)
        self.assertIn('--path "$release_notes"', workflow)
