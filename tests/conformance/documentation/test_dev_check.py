from __future__ import annotations

import hashlib
import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock


from scripts import computed_state, plan_state


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts/dev-check.py"
SPEC = importlib.util.spec_from_file_location("dev_check", SCRIPT)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MODULE
SPEC.loader.exec_module(MODULE)


class DevCheckTest(unittest.TestCase):
    def test_conformance_requirements_keep_exact_pins(self) -> None:
        self.assertEqual(
            (ROOT / "requirements-conformance.txt")
            .read_text(encoding="utf-8")
            .splitlines(),
            [
                "copier==9.17.0",
                "jsonschema[format]==4.25.1",
                "Pillow==12.3.0",
                "PyYAML==6.0.2",
            ],
        )

    def test_ci_install_steps_consume_the_shared_requirements(self) -> None:
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(
            encoding="utf-8"
        )
        self.assertEqual(
            workflow.count("-r requirements-conformance.txt"),
            6,
        )
        for pin in (
            "copier==9.17.0",
            "jsonschema[format]==4.25.1",
            "Pillow==12.3.0",
            "PyYAML==6.0.2",
        ):
            self.assertNotIn(pin, workflow)

    def test_rust_tools_fall_back_to_stable_rustup_toolchain(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            toolchain = home / ".rustup/toolchains/stable-test/bin"
            toolchain.mkdir(parents=True)
            cargo = toolchain / MODULE.executable_name("cargo")
            rustc = toolchain / MODULE.executable_name("rustc")
            cargo.touch()
            rustc.touch()
            with (
                mock.patch.object(MODULE.shutil, "which", return_value=None),
                mock.patch.object(MODULE.Path, "home", return_value=home),
            ):
                self.assertEqual(
                    MODULE.resolve_tool("cargo", rust_tool=True), cargo
                )
                self.assertEqual(
                    MODULE.resolve_tool("rustc", rust_tool=True), rustc
                )

    def test_tool_environment_does_not_mutate_caller_environment(self) -> None:
        original = os.environ.get("PATH")
        tool = Path("/tools/cargo")
        environment = MODULE.tool_environment(tool)
        self.assertEqual(os.environ.get("PATH"), original)
        self.assertEqual(
            environment["PATH"].split(os.pathsep)[0],
            str(tool.parent),
        )

    def test_python_mode_uses_uv_ephemeral_requirements_and_passthrough(self) -> None:
        commands: list[list[str]] = []
        environments: list[dict[str, str]] = []
        uv = Path("/tools/uv")
        with (
            mock.patch.object(
                MODULE, "resolve_tool", return_value=uv
            ),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **options: (
                    commands.append(list(command)),
                    environments.append(dict(options["environment"])),
                ),
            ),
        ):
            MODULE.run_python(["tests.conformance.documentation.test_dev_check", "-v"])

        self.assertEqual(commands[0][0:7], [
            str(uv),
            "run",
            "--python",
            "3.13",
            "--isolated",
            "--no-project",
            "--with-requirements",
        ])
        self.assertEqual(
            commands[0][7:],
            [
                str(ROOT / "requirements-conformance.txt"),
                "python",
                "-m",
                "unittest",
                "tests.conformance.documentation.test_dev_check",
                "-v",
            ],
        )
        self.assertNotIn(
            "HIVE_WINDOWS_SOURCE_USAGE_MONITOR_SUBSET",
            environments[0],
        )

    def test_windows_default_python_mode_uses_complete_named_inventory(self) -> None:
        commands: list[list[str]] = []
        environments: list[dict[str, str]] = []
        with (
            mock.patch.object(MODULE.os, "name", "nt"),
            mock.patch.object(
                MODULE, "resolve_tool", return_value=Path("/tools/uv")
            ),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **options: (
                    commands.append(list(command)),
                    environments.append(dict(options["environment"])),
                ),
            ),
        ):
            MODULE.run_python(())

        self.assertEqual(len(commands), 1)
        self.assertNotIn(
            "HIVE_WINDOWS_SOURCE_USAGE_MONITOR_SUBSET",
            environments[0],
        )
        self.assertEqual(
            commands[0][7:],
            [
                str(ROOT / "requirements-conformance.txt"),
                "python",
                str(ROOT / "scripts" / "test-lanes.py"),
                "--all",
            ],
        )

    def test_default_python_mode_uses_the_complete_named_lane_inventory(self) -> None:
        commands: list[list[str]] = []
        with (
            mock.patch.object(MODULE.os, "name", "posix"),
            mock.patch.object(MODULE, "resolve_tool", return_value=Path("/tools/uv")),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **_options: commands.append(list(command)),
            ),
        ):
            MODULE.run_python(())

        self.assertEqual(len(commands), 1)
        self.assertEqual(
            commands[0][7:],
            [
                str(ROOT / "requirements-conformance.txt"),
                "python",
                str(ROOT / "scripts" / "test-lanes.py"),
                "--all",
            ],
        )

    def test_main_supports_targeted_rust_and_pre_push_modes(self) -> None:
        with (
            mock.patch.object(MODULE, "run_rust") as run_rust,
            mock.patch.object(MODULE, "run_python") as run_python,
            mock.patch.object(MODULE.subprocess, "run") as branch_check,
        ):
            self.assertEqual(
                MODULE.main(["rust", "--", "test", "-p", "hive-core"]),
                0,
            )
            run_rust.assert_called_once_with(["test", "-p", "hive-core"])
            run_python.assert_not_called()

            run_rust.reset_mock()
            self.assertEqual(MODULE.main(["pre-push"]), 0)
            self.assertIn("branch-policy.py", branch_check.call_args.args[0][1])
            self.assertEqual(branch_check.call_args.args[0][-1], "current")
            run_rust.assert_called_once_with(())
            run_python.assert_called_once_with(())

    def test_pre_push_rejects_branch_before_expensive_checks(self) -> None:
        with (
            mock.patch.object(MODULE.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "branch-policy")),
            mock.patch.object(MODULE, "run_rust") as rust,
            mock.patch.object(MODULE, "run_python") as python,
        ):
            self.assertEqual(MODULE.main(["pre-push"]), 2)
            rust.assert_not_called()
            python.assert_not_called()

    def test_missing_tool_error_is_actionable(self) -> None:
        with (
            mock.patch.object(MODULE.shutil, "which", return_value=None),
            mock.patch.object(
                MODULE.Path, "home", return_value=Path("/missing-home")
            ),
        ):
            with self.assertRaisesRegex(
                MODULE.DevCheckError,
                r"Required tool 'uv' was not found.*Install uv.*PATH",
            ):
                MODULE.resolve_tool("uv")

    def test_run_records_the_command_result(self) -> None:
        record = mock.Mock()
        record.execute.return_value = 0
        with mock.patch.object(MODULE, "Run", return_value=record) as run:
            MODULE.run(["cargo", "--version"], environment={})
        self.assertEqual(run.call_args.kwargs["paths"], ("target/debug",))
        self.assertFalse(run.call_args.kwargs["keep_evidence"])
        record.finish.assert_called_once_with(0)

    def test_keep_evidence_flag_forwards_to_run_and_test_lanes(self) -> None:
        record = mock.Mock()
        record.execute.return_value = 0
        with mock.patch.object(MODULE, "Run", return_value=record) as run:
            MODULE.run(["cargo", "--version"], environment={}, keep_evidence=True)
        self.assertTrue(run.call_args.kwargs["keep_evidence"])

        commands: list[list[str]] = []
        keep_flags: list[bool] = []
        with (
            mock.patch.object(MODULE, "resolve_tool", return_value=Path("/tools/uv")),
            mock.patch.object(
                MODULE,
                "run",
                side_effect=lambda command, **options: (
                    commands.append(list(command)),
                    keep_flags.append(bool(options.get("keep_evidence"))),
                ),
            ),
        ):
            MODULE.run_python((), keep_evidence=True)
        self.assertEqual(commands[0][-2:], ["--all", "--keep-evidence"])
        self.assertEqual(keep_flags, [True])


class QuickModeTest(unittest.TestCase):
    """`dev-check.py quick`: fast pre-push checks that stop at the first failure."""

    def test_quick_runs_every_step_in_order_and_stops_at_the_first_failure(self) -> None:
        calls: list[str] = []

        def passing(name: str):
            return lambda: calls.append(name)

        def failing() -> None:
            calls.append("broken")
            raise MODULE.DevCheckError("exit code 1")

        steps = [("first", passing("first")), ("broken", failing), ("never", passing("never"))]
        with (
            mock.patch.object(MODULE, "quick_steps", return_value=steps) as quick_steps,
            mock.patch.object(MODULE.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "", "")),
        ):
            self.assertEqual(MODULE.main(["quick"]), 2)
        quick_steps.assert_called_once_with("origin/develop")
        self.assertEqual(calls, ["first", "broken"])

    def test_quick_step_inventory_and_base_argument(self) -> None:
        names = [name for name, _ in MODULE.quick_steps("origin/develop")]
        self.assertEqual(names, [
            "commit policy hooks",
            "cargo fmt --all --check",
            "plan state",
            "Agent directives",
            "Markdown links",
            "public stable documents",
            "release notes",
            "state registry",
            "Skill contracts", "built-in Skill digests",
            "computed values",
            "human documentation style (changed files)",
        ])
        with (
            mock.patch.object(MODULE, "quick_steps", return_value=[]) as quick_steps,
            mock.patch.object(MODULE.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "", "")),
        ):
            self.assertEqual(MODULE.main(["quick", "--base", "develop"]), 0)
            quick_steps.assert_called_once_with("develop")
            for arguments in (["quick", "--all"], ["quick", "--base"], ["quick", "--base", "a", "b"],
                              ["--keep-evidence", "quick"]):
                self.assertEqual(MODULE.main(arguments), 2, arguments)

    def test_style_step_checks_changed_files_against_the_base(self) -> None:
        steps = dict(MODULE.quick_steps("feature/base"))
        completed = subprocess.CompletedProcess([], 0, '{"reviewed_count": 0}', "")
        with mock.patch.object(MODULE.subprocess, "run", return_value=completed) as run:
            steps["human documentation style (changed files)"]()
        command = run.call_args.args[0]
        self.assertTrue(command[1].endswith("check-human-documentation-style.py"))
        self.assertEqual(command[2:5], ["--changed", "--base", "feature/base"])
        self.assertNotIn("--all", command)

    def test_real_skill_ledger_parses_every_built_in_entry(self) -> None:
        text = (ROOT / MODULE.SKILL_LEDGER).read_text(encoding="utf-8")
        entries = MODULE.skill_ledger_entries(text)
        self.assertEqual(len(entries), text.count("content_digest: sha256:"))
        self.assertGreaterEqual(len(entries), 20)
        for name, _digest in entries:
            self.assertTrue((ROOT / f"harness/skills/{name}/SKILL.md").is_file(), name)


class QuickDigestChecksTest(unittest.TestCase):
    """Skill digests and computed values are compared with committed HEAD bytes."""

    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)

    def write(self, relative: str, payload: bytes) -> None:
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(payload)

    def commit(self) -> None:
        subprocess.run(["git", "add", "-A"], cwd=self.root, check=True)
        subprocess.run(
            ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
             "-c", "core.autocrlf=false", "commit", "-qm", "fixture"],
            cwd=self.root, check=True,
        )

    def ledger(self, **digests: str) -> bytes:
        lines = ["schema_version: 1", "skills:"]
        for name, digest in digests.items():
            lines += [f"{{% if '{name}' in selected_project_skills -%}}", f"- name: {name}",
                      "  source_type: built-in", f"  content_digest: sha256:{digest}", "{% endif -%}"]
        return ("\n".join(lines) + "\n").encode("utf-8")

    def test_skill_digest_mismatch_and_missing_source_are_reported(self) -> None:
        body = b"---\nname: alpha\n---\n# Alpha\n"
        self.write("harness/skills/alpha/SKILL.md", body)
        good = hashlib.sha256(body).hexdigest()
        self.write(MODULE.SKILL_LEDGER, self.ledger(alpha=good))
        self.commit()
        self.assertEqual(MODULE.check_skill_digests(root=self.root), [])

        self.write("harness/skills/alpha/SKILL.md", body + b"changed\n")
        self.commit()
        failures = MODULE.check_skill_digests(root=self.root)
        self.assertEqual(len(failures), 1)
        self.assertIn(f"alpha: ledger sha256:{good}", failures[0])

        self.write(MODULE.SKILL_LEDGER, self.ledger(alpha=good, beta="0" * 64))
        self.commit()
        self.assertTrue(any("harness/skills/beta/SKILL.md: missing" in item
                            for item in MODULE.check_skill_digests(root=self.root)))

    def test_uncommitted_skill_bytes_do_not_change_the_result(self) -> None:
        body = b"# Alpha\n"
        self.write("harness/skills/alpha/SKILL.md", body)
        self.write(MODULE.SKILL_LEDGER, self.ledger(alpha=hashlib.sha256(body).hexdigest()))
        self.commit()
        self.write("harness/skills/alpha/SKILL.md", body.replace(b"\n", b"\r\n"))
        self.assertEqual(MODULE.check_skill_digests(root=self.root), [])

    def pin_failures(self) -> list[str]:
        """What a release refuses: every digest must be current."""
        return computed_state.check(self.root, None)[0]

    def fact(self, *sources: str) -> bytes:
        listed = "".join(f"- {source}\n" for source in sources)
        return f"---\ntopic_slug: x\nsources:\n{listed}---\n\n# X\n".encode("utf-8")

    def test_fact_pins_follow_head_blobs(self) -> None:
        source = b"print('v1')\n"
        script = b"Write-Host one\n"
        self.write("scripts/tool.py", source)
        self.write("scripts/tool.ps1", script)
        pins = (f"repo:scripts/tool.py#sha256:{hashlib.sha256(source).hexdigest()}",
                f"repo:scripts/tool.ps1#sha256:{hashlib.sha256(script).hexdigest()}")
        self.write("docs/facts/en/x.md", self.fact(*pins))
        self.write("docs/facts/ko/x.md", self.fact(*pins))
        self.write("docs/facts/README.md", b"repo:scripts/none.py#sha256:" + b"0" * 64 + b"\n")
        self.commit()
        self.assertEqual(self.pin_failures(), [])

        self.write("scripts/tool.py", b"print('v2')\n")
        self.assertEqual(self.pin_failures(), [], "uncommitted bytes are not pushed")
        self.commit()
        failures = self.pin_failures()
        self.assertEqual(len(failures), 2)
        self.assertTrue(all("stale pin for scripts/tool.py" in item for item in failures))

        subprocess.run(["git", "rm", "-q", "scripts/tool.py"], cwd=self.root, check=True)
        self.commit()
        self.assertTrue(all("missing from HEAD" in item for item in self.pin_failures()))

    def test_section_pins_ignore_unrelated_edits_and_catch_cited_ones(self) -> None:
        """OV170-229: a `fn:` or `heading:` pin binds only the cited section of a large file."""
        from scripts.source_section import section

        rust = (b"fn other() {\n    1;\n}\n\npub(crate) fn cited(value: u8) -> u8 {\n"
                b"    value\n}\n")
        guide = b"# Guide\n\n## Cited\n\ntext\n\n```sh\n# Cited\n```\n\n### Detail\n\n## Next\n\nmore\n"
        self.assertEqual(section(rust, "fn:cited"), b"pub(crate) fn cited(value: u8) -> u8 {\n    value\n}\n")
        self.assertEqual(section(guide, "heading:Cited"),
                         b"## Cited\n\ntext\n\n```sh\n# Cited\n```\n\n### Detail\n\n")
        self.write("crates/x/src/lib.rs", rust)
        self.write("docs/guide.md", guide)
        pins = (f"repo:crates/x/src/lib.rs#fn:cited#sha256:{hashlib.sha256(section(rust, 'fn:cited')).hexdigest()}",
                f"repo:docs/guide.md#heading:Cited#sha256:{hashlib.sha256(section(guide, 'heading:Cited')).hexdigest()}")
        self.write("docs/facts/en/x.md", self.fact(*pins))
        self.write("docs/facts/ko/x.md", self.fact(*pins))
        self.commit()
        self.assertEqual(self.pin_failures(), [])

        self.write("crates/x/src/lib.rs", rust.replace(b"    1;", b"    2;"))
        self.write("docs/guide.md", guide.replace(b"more", b"changed"))
        self.commit()
        self.assertEqual(self.pin_failures(), [], "unrelated sections changed")

        self.write("crates/x/src/lib.rs", rust.replace(b"    value", b"    value + 1"))
        self.write("docs/guide.md", guide.replace(b"text", b"edited"))
        self.commit()
        failures = self.pin_failures()
        self.assertEqual(len(failures), 4)
        self.assertEqual(sum("stale pin for crates/x/src/lib.rs#fn:cited" in item for item in failures), 2)
        self.assertEqual(sum("stale pin for docs/guide.md#heading:Cited" in item for item in failures), 2)

        self.write("crates/x/src/lib.rs", rust + b"\nfn cited() {\n}\n")
        self.commit()
        self.assertTrue(any("matches 2 functions" in item for item in self.pin_failures()))

    def test_section_selectors_reject_unknown_forms(self) -> None:
        from scripts.source_section import SectionError, section

        for selector in ("line:3", "fn:", "fn:a-b", "heading: padded", "heading:"):
            with self.subTest(selector=selector), self.assertRaises(SectionError):
                section(b"fn a() {\n}\n# padded\n", selector)
        with self.assertRaises(SectionError):
            section(b"fn a() {\n", "fn:a")
        self.assertEqual(section(b"    fn a() {}\nfn b() {\n}\n", "fn:a"), b"    fn a() {}\n")


class ComputedStateMergeTest(unittest.TestCase):
    """OV170-297: unrelated branches do not conflict on values computed from the whole repository."""

    FACT = "docs/facts/{}/{}.md"

    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.git("init", "-q", "-b", "develop")
        for name, value in (("user.name", "Fixture"), ("user.email", "fixture@example.invalid"),
                            ("core.autocrlf", "false"), ("commit.gpgsign", "false")):
            self.git("config", name, value)
        self.write("docs/state/PLAN.md", "> Product version: `1.0.0`\n\n## Active fragments\n\n"
                   "| Fragment | Checklist | Scope |\n| --- | --- | --- |\n"
                   "| [one](../plans/active/one.md) | A-* | One |\n| [two](../plans/active/two.md) | B-* | Two |\n")
        self.write("docs/state/CURRENT.md", "# Current\n\nfirst line\n\nmiddle\n\nlast line\n")
        for name, ident in (("one", "A-001"), ("two", "B-001")):
            self.write(f"docs/plans/active/{name}.md", "> Plan version: 1.0.0\n> Scope: source\n\n"
                       f"- [ ] [{ident}] item\n  - state: agent-owned\n")
        self.write("scripts/tool.py", "".join(f"line {number}\n" for number in range(20)))
        self.write("scripts/other.py", "other\n")
        for language in ("en", "ko"):
            self.write(self.FACT.format(language, "x"), "---\ntopic_slug: x\nsources:\n"
                       f"- repo:scripts/other.py#sha256:{'0' * 64}\n- repo:scripts/tool.py#sha256:{'0' * 64}\n"
                       "---\n\n# X\n\nfact text\n")
        self.repin()
        self.commit()

    def git(self, *arguments: str, code: int = 0) -> str:
        done = subprocess.run(["git", *arguments], cwd=self.root, capture_output=True, encoding="utf-8", check=False)
        self.assertEqual(done.returncode, code, done.stdout + done.stderr)
        return done.stdout

    def write(self, relative: str, text: str) -> None:
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")

    def edit(self, relative: str, old: str, new: str) -> None:
        text = (self.root / relative).read_text(encoding="utf-8")
        self.assertIn(old, text)
        self.write(relative, text.replace(old, new))

    def commit(self) -> None:
        self.git("add", "-A")
        self.git("commit", "-qm", "fixture")

    def script(self, name: str, *arguments: str) -> subprocess.CompletedProcess:
        return subprocess.run([sys.executable, str(ROOT / "scripts" / name), "--root", str(self.root), *arguments],
                              capture_output=True, encoding="utf-8", check=False)

    def repin(self) -> None:
        done = self.script("repin-fact-sources.py")
        self.assertEqual(done.returncode, 0, done.stdout)

    def tick(self, name: str, ident: str) -> None:
        self.write(f"docs/research/{ident}.md", f"evidence {ident}\n")
        digest = hashlib.sha256((self.root / f"docs/research/{ident}.md").read_bytes()).hexdigest()
        self.edit(f"docs/plans/active/{name}.md", f"- [ ] [{ident}] item\n  - state: agent-owned",
                  f"- [x] [{ident}] item\n  - state: complete; evidence: repo:docs/research/{ident}.md#sha256:{digest}")

    def branch(self, name: str, plan: str, ident: str, line: str) -> None:
        self.git("switch", "-q", "-c", name, "develop")
        self.tick(plan, ident)
        self.edit("scripts/tool.py", f"{line}\n", f"{line} from {name}\n")

    def old_values(self, count: str) -> None:
        """What the old rules stored in a state file."""
        self.edit("docs/state/CURRENT.md", "middle\n", f"middle\n{plan_state.START}\n{count}\n{plan_state.END}\n")

    def failures(self, base: str | None = "develop") -> list[str]:
        return computed_state.check(self.root, base)[0]

    def test_two_branches_merge_in_both_orders_and_the_release_needs_a_refresh(self) -> None:
        self.branch("one", "one", "A-001", "line 2")
        self.commit()
        self.branch("two", "two", "B-001", "line 17")
        self.commit()
        trees = set()
        for order in (("one", "two"), ("two", "one")):
            with self.subTest(order=order):
                self.git("switch", "-q", "-C", "merged", "develop")
                for name in order:
                    self.git("switch", "-q", name)
                    failures, notes = computed_state.check(self.root, "develop")
                    self.assertEqual(failures, [])
                    self.assertEqual(notes, ["review the fact text, leave its digest: "
                                             "scripts/tool.py is cited by docs/facts/en/x.md"])
                    self.git("switch", "-q", "merged")
                    self.git("merge", "-q", "--no-ff", "-m", "merge", name)
                trees.add(self.git("rev-parse", "HEAD^{tree}"))
                summary = plan_state.summary(plan_state.load_plan(self.root))
                self.assertIn("| One | 1 | 0 | 100.0% |", summary)
                self.assertIn("**2** | **0** | **100.0%**", summary)
                stale = self.script("computed_state.py", "check", "--release")
                self.assertEqual(stale.returncode, 1, "a release must refuse stale digests")
                self.assertEqual(stale.stdout.count("stale pin for scripts/tool.py"), 2)
                self.git("switch", "-q", "-C", "refresh")
                self.repin()
                self.commit()
                self.assertEqual(self.failures("merged"), [])
                self.assertEqual(self.script("computed_state.py", "check", "--release").returncode, 0)
        self.assertEqual(len(trees), 1, "the merge order must not change the result")

    def test_the_old_way_conflicts_and_settle_repairs_the_branch(self) -> None:
        self.old_values("0/2")
        self.commit()
        for name, plan, ident, line in (("one", "one", "A-001", "line 2"), ("two", "two", "B-001", "line 17")):
            self.git("switch", "-q", "-c", name, "develop")
            self.tick(plan, ident)
            self.edit("scripts/tool.py", f"{line}\n", f"{line} from {name}\n")
            self.repin()
            self.edit("docs/state/CURRENT.md", "0/2", f"1/2 {name}")
            self.edit("docs/state/CURRENT.md", "first line" if name == "one" else "last line", f"text of {name}")
            self.commit()
        # `develop` takes the first branch and stops storing the counts.
        self.git("switch", "-q", "develop")
        self.git("merge", "-q", "--no-ff", "-m", "merge", "one")
        text = (self.root / "docs/state/CURRENT.md").read_text(encoding="utf-8")
        self.write("docs/state/CURRENT.md", computed_state.BLOCK.sub("", text))
        self.commit()
        self.git("switch", "-q", "two")
        self.assertTrue(any("stores a computed plan block" in item for item in self.failures()))
        self.assertTrue(any("only its source digests changed" in item for item in self.failures()))
        self.git("merge", "develop", code=1)
        self.assertEqual(self.git("diff", "--name-only", "--diff-filter=U").split(),
                         ["docs/facts/en/x.md", "docs/facts/ko/x.md", "docs/state/CURRENT.md"])
        done = self.script("computed_state.py", "settle", "--ref", "develop")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.git("commit", "-qm", "merge")
        self.assertEqual(self.failures(), [])
        self.assertEqual((self.root / "docs/state/CURRENT.md").read_text(encoding="utf-8"),
                         "# Current\n\ntext of one\n\nmiddle\n\ntext of two\n")
        self.assertEqual(self.git("diff", "develop", "--", "docs/facts"), "")
        self.assertIn("line 2 from one", (self.root / "scripts/tool.py").read_text(encoding="utf-8"))
        self.assertIn("line 17 from two", (self.root / "scripts/tool.py").read_text(encoding="utf-8"))

    def test_settle_keeps_written_changes_and_leaves_real_conflicts(self) -> None:
        self.branch("two", "two", "B-001", "line 17")
        self.repin()
        for language in ("en", "ko"):
            self.edit(self.FACT.format(language, "x"), "fact text", "text of the branch")
        self.commit()
        # Without a merge in progress: the branch holds all of develop already.
        self.assertEqual(self.script("computed_state.py", "settle", "--ref", "develop").returncode, 0)
        self.commit()
        page = (self.root / self.FACT.format("en", "x")).read_text(encoding="utf-8")
        self.assertIn("text of the branch", page)
        self.assertEqual(self.failures(), [])
        self.git("switch", "-q", "develop")
        self.edit(self.FACT.format("en", "x"), "fact text", "text of develop")
        self.commit()
        self.git("switch", "-q", "two")
        refused = self.script("computed_state.py", "settle", "--ref", "develop")
        self.assertEqual(refused.returncode, 2)
        self.assertIn("first", refused.stderr)
        self.git("merge", "develop", code=1)
        done = self.script("computed_state.py", "settle", "--ref", "develop")
        self.assertEqual(done.returncode, 1)
        self.assertIn("CONFLICT docs/facts/en/x.md", done.stdout)
        page = (self.root / self.FACT.format("en", "x")).read_text(encoding="utf-8")
        self.assertIn("text of the branch", page)
        self.assertIn("text of develop", page)

    def test_a_pull_request_may_not_touch_digests_alone_or_refresh_half(self) -> None:
        self.git("switch", "-q", "-c", "work")
        self.edit("scripts/tool.py", "line 2\n", "changed\n")
        self.repin()
        self.commit()
        failures = self.failures()
        self.assertEqual(len(failures), 2)
        self.assertTrue(all("only its source digests changed" in item for item in failures))
        # The pull request that prepares a release may do it, and must do all of it.
        self.write(computed_state.RELEASE_INTENT, "{}\n")
        self.commit()
        self.assertEqual(self.failures(), [])
        self.edit("scripts/other.py", "other", "changed")
        self.commit()
        self.assertEqual(len([item for item in self.failures() if "stale pin for scripts/other.py" in item]), 2)
        # A cited source that is gone fails in every pull request.
        self.git("rm", "-q", "scripts/other.py", computed_state.RELEASE_INTENT)
        self.commit()
        self.assertTrue(any("scripts/other.py is missing" in item for item in self.failures()))
        # A revised page may carry its own new digests.
        self.git("switch", "-q", "-C", "work", "develop")
        self.edit("scripts/tool.py", "line 2\n", "changed\n")
        for language in ("en", "ko"):
            self.edit(self.FACT.format(language, "x"), "fact text", "revised text")
        self.repin()
        self.commit()
        self.assertEqual(self.failures(), [])

    def test_workflows_run_the_check_for_pull_requests_and_before_a_release_build(self) -> None:
        ci = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.assertIn('run: python3 scripts/computed_state.py check "$MODE"', ci)
        self.assertIn("github.base_ref == 'main' && '--release' || '--base=HEAD^1'", ci)
        self.assertLess(ci.index("scripts/computed_state.py check"), ci.index("\n  rust:"))
        release = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        first = release[release.index("  public-stable-docs:"):release.index("  test-release-gate:")]
        step = first[first.index("Require current fact source digests"):]
        self.assertRegex(step, r"^[^\n]*\n        run: python3 scripts/computed_state\.py check --release\n")
        self.assertIn("needs: public-stable-docs", release)


if __name__ == "__main__":
    unittest.main()
