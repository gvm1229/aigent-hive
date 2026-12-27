"""CI pipeline helpers: change classification, runner-loss retry and Windows test shards."""
from __future__ import annotations

import contextlib
import importlib.util
import hashlib
import io
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

import yaml

ROOT = Path(__file__).resolve().parents[3]
# `bash` on a Windows PATH may be the WSL launcher, which does not see this environment.
GIT_BASH = Path(os.environ.get("ProgramFiles", "C:/Program Files")) / "Git/bin/bash.exe"


def load(name: str, folder: str = "scripts/ci"):
    path = ROOT / folder / name
    spec = importlib.util.spec_from_file_location(name.replace("-", "_").removesuffix(".py"), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CLASSIFY = load("classify-changes.py")
RETRY = load("retry-runner-loss.py")
FULL_RUN = load("develop-full-run.py")
MAC = load("mac-local-checks.py", "scripts")
LANES = load("test-lanes.py", "scripts")


class ChangeClassification(unittest.TestCase):
    compiled = CLASSIFY.compiled_markdown(ROOT)

    def classify(self, *paths, event="pull_request"):
        return CLASSIFY.classify(event, list(paths), self.compiled)

    def test_pushes_and_empty_diffs_run_every_lane(self) -> None:
        for event in ("push", "workflow_dispatch"):
            self.assertEqual(self.classify("docs/a.md", event=event)["platform"], "full")
            self.assertEqual(self.classify("docs/a.md", event=event)["scope"], "product")
        self.assertEqual(self.classify()["scope"], "product")
        self.assertEqual(self.classify()["platform"], "full")

    def test_documentation_only_changes_keep_the_documentation_lane(self) -> None:
        result = self.classify("README.md", "docs/guides/x.md", "docs/site/page.html")
        self.assertEqual((result["scope"], result["platform"]), ("documentation", "skip"))

    def test_markdown_that_builds_read_is_product_and_platform(self) -> None:
        self.assertIn("docs/decisions/host-memory-off.md", self.compiled)
        for path in ("harness/skills/x/SKILL.md", "tests/fixtures/managed-blocks/a.md",
                     "docs/decisions/host-memory-off.md", "crates/hive-cli/src/a.md"):
            with self.subTest(path=path):
                result = self.classify(path)
                self.assertEqual((result["scope"], result["platform"]), ("product", "full"))

    def test_rust_install_and_platform_harness_paths_run_windows_and_macos(self) -> None:
        for path in ("crates/hive-cli/src/main.rs", "Cargo.lock", "rust-toolchain.toml", "vendor/x/lib.rs",
                     "scripts/install.ps1", "scripts/install.sh", "scripts/qualify-interactive-cli.py",
                     "scripts/test_artifacts.py", "tests/conformance/integration/test_project_sync.py",
                     "tests/conformance/support/harness.py", "tests/conformance/__init__.py",
                     "scripts/test-lanes.py", "scripts/ci/cargo-shard-runner.py", "harness/manifest.toml", "schemas/run-status.schema.json", "packaging/npm/x.json",
                     "scripts/ci/classify-changes.py", ".config/nextest.toml", "copier.yml",
                     "requirements-conformance.txt", ".gitattributes", "a-new-top-level-file.txt"):
            with self.subTest(path=path):
                self.assertEqual(self.classify(path)["platform"], "full")

    def test_linux_only_product_paths_skip_windows_and_macos(self) -> None:
        result = self.classify("scripts/check-plan-state.py", "tests/conformance/documentation/test_plan_state.py",
                               ".github/workflows/release.yml", "website/index.html", "docs/plans/data.json",
                               "scripts/update-matrix/run.py", "tests/conformance/lanes.toml",
                               "tests/conformance/lane-times.json", "docs/a.md")
        self.assertEqual((result["scope"], result["platform"]), ("product", "skip"))
        self.assertIn("Linux-only", result["reason"])

    def test_ci_workflow_changes_run_every_platform(self) -> None:
        for others in ((), ("scripts/check-plan-state.py",), ("docs/a.md",)):
            with self.subTest(others=others):
                result = self.classify(".github/workflows/ci.yml", *others)
                self.assertEqual((result["scope"], result["platform"]), ("product", "full"))

    def test_command_line_writes_github_outputs(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            paths = Path(directory) / "paths.txt"
            output = Path(directory) / "output"
            paths.write_text("scripts/check-plan-state.py\n", encoding="utf-8")
            CLASSIFY.main(["--event", "pull_request", "--paths-from", str(paths), "--github-output", str(output)])
            values = dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())
            self.assertEqual(tuple(values), CLASSIFY.OUTPUTS)
            self.assertEqual((values["scope"], values["platform"]), ("product", "skip"))
            for name in ("conformance", "windows", "macos", "rust", "unit"):
                self.assertEqual(json.loads(values[name]), [])
            self.assertEqual((values["selection"], values["quick"], values["compile"]), ("quick", "true", "false"))


def table(**changes) -> dict:
    """A small link table for tests of the rules, not of the recorded links."""
    return {"modules": {"tests.conformance.contracts.test_a": ["docs/a.md", "crates/hive-cli/src/usage*"],
                        "tests.conformance.contracts.test_setup": ["harness/skills/*"]},
            "packages": {"hive-core": ["crates/hive-core/*"], "hive-cli": ["crates/*", "harness/*"]},
            "jobs": {name: ["crates/hive-cli/src/setup*"] for name in CLASSIFY.SPECIAL_JOBS},
            "cli_modules": ["tests.conformance.contracts.test_setup"], "no_linked_module": [".vscode/*"], **changes}


class PullRequestChecks(unittest.TestCase):
    """A pull request runs the fast checks; `main` and the label full-ci run everything (OV170-301)."""
    everything = {"scope": "product", "platform": "full", **CLASSIFY.full_plan()}

    def assert_full(self, plan: dict) -> None:
        self.assertEqual({name: plan[name] for name in self.everything}, self.everything)

    def test_a_pull_request_into_develop_selects_no_test_job(self) -> None:
        for path, compiles in (("docs/guides/ci-pipeline.md", False), ("scripts/check-plan-state.py", False),
                               (".github/workflows/ci.yml", False), ("tests/conformance/support/harness.py", False),
                               ("a-new-top-level-file.txt", False), ("crates/hive-cli/src/msg.rs", True),
                               ("harness/skills/x/SKILL.md", True), ("Cargo.lock", True),
                               ("docs/decisions/host-memory-off.md", True)):
            for base in ("develop", "feature/other"):
                with self.subTest(path=path, base=base):
                    plan = CLASSIFY.decide("pull_request", base, ["docs/a.md", path])
                    self.assertEqual((plan["selection"], plan["quick"], plan["compile"]), ("quick", True, compiles))
                    left = set(CLASSIFY.full_plan()) - {"selection", "quick", "compile", "documentation"}
                    self.assertFalse(any(plan[name] for name in left))

    def test_the_fast_checks_run_the_documentation_tests_of_the_changed_files(self) -> None:
        lane = LANES.load_manifest()["documentation"]["modules"]
        links = json.loads((ROOT / CLASSIFY.LINKS).read_text(encoding="utf-8"))
        # Fast checks build no `hive`.
        self.assertFalse(set(lane) & set(links["cli_modules"]))
        for path, wanted in (("docs/guides/ci-pipeline.md", {"docs_wiki", "markdown_links"}),
                             ("docs/state/PLAN.md", {"plan_state"}), ("AGENTS.md", {"product_rules"}),
                             (".agents/directives/01-behavior.md", {"directive_reading", "approval_mentions"}),
                             ("harness/template/.claude/skills/x/SKILL.md.jinja", set()),
                             ("harness/skills/x/SKILL.md", set()), ("website/index.html", set())):
            with self.subTest(path=path):
                found = CLASSIFY.decide("pull_request", "develop", [path])["documentation"].split()
                self.assertLessEqual({CLASSIFY.DOCUMENTATION_MODULES + "test_" + name
                                      for name in wanted | {"removed_features"}}, set(found))
                self.assertLessEqual(set(found), set(lane))
        self.assertEqual(CLASSIFY.full_plan()["documentation"], "")

    def test_a_change_of_the_usage_monitor_runs_its_linux_check(self) -> None:
        for path, runs in (("crates/hive-cli/src/usage_monitor.rs", True),
                           ("crates/hive-cli/src/usage_monitor/activation/preview.rs", True),
                           ("tests/fixtures/interactive-cli/unix-monitor-ci.py", True),
                           ("crates/hive-cli/src/usage.rs", False), ("docs/guides/usage-monitor.md", False)):
            with self.subTest(path=path):
                self.assertIs(CLASSIFY.decide("pull_request", "develop", ["docs/a.md", path])["monitor"], runs)
        jobs = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))["jobs"]
        self.assertNotIn("unix-monitor-ci.py", str(jobs["quick"]))
        self.assertEqual(jobs["monitor"]["needs"], "changes")
        self.assertNotIn("continue-on-error", str(jobs["monitor"]))
        runs = [step["run"] for step in jobs["monitor"]["steps"] if "run" in step]
        self.assertEqual(runs, ["cargo build --bin hive --all-features --locked",
                                "python tests/fixtures/interactive-cli/unix-monitor-ci.py real"])
        # The full run keeps the same check in the Linux integration job.
        self.assertIn(runs[-1], [step.get("run") for step in jobs["conformance"]["steps"]])

    def test_main_pushes_and_the_label_run_everything(self) -> None:
        paths = ["docs/guides/ci-pipeline.md"]
        for event, base, full in (("push", "", False), ("pull_request", "main", False), ("pull_request", "develop", True)):
            with self.subTest(event=event, base=base, full=full):
                self.assert_full(CLASSIFY.decide(event, base, paths, full))
        self.assertFalse(self.everything["quick"])

    def test_every_file_that_a_crate_embeds_starts_the_compile_check(self) -> None:
        compiled = CLASSIFY.compiled_markdown(ROOT)
        found = set()
        for source in (ROOT / "crates").rglob("*.rs"):
            for literal in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]+)"', source.read_text(encoding="utf-8")):
                target = (source.parent / literal).resolve()
                if target.is_file() and target.is_relative_to(ROOT):
                    found.add(target.relative_to(ROOT).as_posix())
        self.assertGreater(len(found), 100)
        self.assertEqual([path for path in sorted(found) if not CLASSIFY.quick_plan([path], compiled)["compile"]], [])

    def test_every_error_in_the_decision_runs_everything(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            paths = Path(directory) / "paths.txt"
            paths.write_text("docs/guides/ci-pipeline.md\n", encoding="utf-8")
            for name, error in (("classify", KeyError("x")), ("compiled_markdown", OSError("gone\ntwice"))):
                output = Path(directory) / name
                with self.subTest(error=name), mock.patch.object(CLASSIFY, name, side_effect=error), \
                        contextlib.redirect_stdout(io.StringIO()):
                    CLASSIFY.main(["--event", "pull_request", "--paths-from", str(paths),
                                   "--github-output", str(output)])
                    self.assert_everything(output)
            for name, arguments in (("git", ["--base", "0" * 40]),
                                    ("label", ["--base-ref", "develop", "--paths-from", str(paths), "--full", "true"])):
                output = Path(directory) / name
                with self.subTest(case=name), contextlib.redirect_stdout(io.StringIO()):
                    CLASSIFY.main(["--event", "pull_request", *arguments, "--github-output", str(output)])
                    self.assert_everything(output)

    def assert_everything(self, output: Path) -> None:
        values = dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())
        self.assertEqual(values, {name: CLASSIFY.render(self.everything[name]) for name in CLASSIFY.OUTPUTS})


class RelatedTests(unittest.TestCase):
    links = json.loads((ROOT / CLASSIFY.LINKS).read_text(encoding="utf-8"))
    history = json.loads((ROOT / "tests/conformance/related-history.json").read_text(encoding="utf-8"))
    inventory = CLASSIFY.read_inventory()
    setup = "tests.conformance.contracts.test_setup"
    first = "tests.conformance.contracts.test_a"

    def select(self, *paths, tables=None, inventory=None) -> dict:
        tables = tables or [table()]
        return CLASSIFY.select(list(paths), tables, inventory or sorted(tables[0]["modules"]))

    def test_the_table_covers_every_module_package_and_job(self) -> None:
        self.assertEqual(sorted(self.links["modules"]), self.inventory)
        self.assertEqual(self.inventory, sorted(LANES.expected_modules()))
        self.assertLessEqual(set(self.links["cli_modules"]), set(self.inventory))
        self.assertEqual(set(self.links["jobs"]), set(CLASSIFY.SPECIAL_JOBS))
        members = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["members"]
        self.assertEqual(set(self.links["packages"]), {member.removeprefix("crates/") for member in members})
        for kind in ("modules", "packages", "jobs"):
            for name, patterns in self.links[kind].items():
                self.assertTrue(patterns, name)

    def test_modules_that_name_a_runner_or_workflow_file_are_linked_to_it(self) -> None:
        # A pull request with such a change runs no test by itself, so --related must find them.
        listed = subprocess.run(["git", "ls-files"], cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout
        files = [path for path in listed.splitlines() if CLASSIFY.matches(path, CLASSIFY.RUN_EVERYTHING)
                 and not path.startswith("vendor/") and not path.endswith(("/Cargo.toml", "__init__.py"))]
        self.assertGreater(len(files), 20)
        for module, patterns in self.links["modules"].items():
            source = (ROOT / (module.replace(".", "/") + ".py")).read_text(encoding="utf-8")
            helpers = "|".join(re.findall(r"support(?:\.| import )(.*)", source))
            for path in files:
                name = path.rsplit("/", 1)[-1]
                helper = path.startswith("tests/conformance/support/") and name.removesuffix(".py") in helpers
                if name in source or helper:
                    with self.subTest(module=module, path=path):
                        self.assertTrue(CLASSIFY.matches(path, patterns))

    def test_a_package_change_selects_every_package_that_builds_on_it(self) -> None:
        uses = {}
        for name in self.links["packages"]:
            manifest = tomllib.loads((ROOT / "crates" / name / "Cargo.toml").read_text(encoding="utf-8"))
            uses[name] = {key for part in ("dependencies", "dev-dependencies", "build-dependencies")
                          for key in manifest.get(part, {}) if key in self.links["packages"]}
        for changed in uses:
            wanted = {changed}
            while True:
                more = {name for name, needs in uses.items() if needs & wanted} - wanted
                if not more:
                    break
                wanted |= more
            found, _ = CLASSIFY.related([f"crates/{changed}/src/lib.rs"], self.links)
            with self.subTest(package=changed):
                self.assertEqual(found["packages"], wanted)

    def test_unknown_paths_shared_helpers_runners_and_workflows_need_a_full_run(self) -> None:
        for path in ("a-new-top-level-file.txt", "a-new-folder/file.md", "crates/hive-cli/src/brand_new.rs",
                     "crates/hive-new/src/lib.rs", "scripts/a-new-tool.py", "schemas/brand-new.schema.json",
                     "tests/conformance/support/harness.py", "tests/conformance/support/new_helper.py",
                     "tests/conformance/contracts/a_new_helper.py", "scripts/test-lanes.py", "scripts/test_artifacts.py",
                     "scripts/ci/classify-changes.py", "scripts/ci/cargo-shard-runner.py", ".github/workflows/ci.yml",
                     ".github/workflows/release.yml", "requirements-conformance.txt", "Cargo.lock",
                     "crates/hive-core/Cargo.toml", "rust-toolchain.toml"):
            for others in ((), ("docs/guides/ci-pipeline.md",)):
                with self.subTest(path=path, others=others):
                    chosen = self.select(*others, path, tables=[self.links], inventory=self.inventory)
                    self.assertEqual(chosen["everything"], path)
        chosen = self.select(".github/workflows/ci.yml", tables=[self.links], inventory=self.inventory)
        self.assertIn("tests.conformance.release.test_ci_pipeline", chosen["modules"])

    def test_related_tests_are_selected_and_others_left_out(self) -> None:
        chosen = self.select("docs/a.md")
        self.assertEqual(chosen, {"modules": [self.first], "cli": [], "packages": [], "jobs": [], "everything": None})
        chosen = self.select("harness/skills/x/SKILL.md")
        self.assertEqual((chosen["modules"], chosen["cli"], chosen["packages"]),
                         ([self.setup], [self.setup], ["hive-cli"]))
        self.assertEqual(self.select("crates/hive-cli/src/setup.rs")["jobs"], list(CLASSIFY.SPECIAL_JOBS))
        self.assertEqual(self.select(".vscode/settings.json")["modules"], [])

    def test_a_changed_or_new_test_module_always_runs(self) -> None:
        self.assertEqual(self.select("tests/conformance/contracts/test_a.py")["modules"], [self.first])
        new = "tests.conformance.contracts.test_new"
        chosen = self.select("docs/a.md", inventory=[self.first, new, self.setup])
        self.assertEqual((chosen["modules"], chosen["cli"]), ([self.first, new], [new]))

    def test_a_change_cannot_drop_a_link_of_the_base_commit(self) -> None:
        changed = table()
        changed["modules"][self.setup] = ["docs/other.md"]
        path = "harness/skills/x/SKILL.md"
        changed["modules"][self.first].append("harness/skills/*")
        self.assertEqual(self.select(path, tables=[changed])["modules"], [self.first])
        self.assertEqual(self.select(path, tables=[changed, table()])["modules"], [self.first, self.setup])
        # A path that only the new table knows needs a full run once.
        changed["no_linked_module"].append("new-folder/*")
        self.assertIsNone(self.select("new-folder/a", tables=[changed])["everything"])
        self.assertEqual(self.select("new-folder/a", tables=[changed, table()])["everything"], "new-folder/a")

    def test_no_failure_of_the_last_30_merged_pull_requests_is_missed(self) -> None:
        self.assertEqual(len(self.history["pull_requests"]), 30)
        for run in self.history["failed_runs"]:
            self.assertIn(run["pull_request"], self.history["pull_requests"])
            chosen = self.select(*run["paths"], tables=[self.links], inventory=self.inventory)
            for failed in run["failed"]:
                with self.subTest(run=run["run"], failed=failed):
                    kind, _, name = failed.partition(":")
                    group = {"module": "modules", "windows-module": "modules", "package": "packages",
                             "job": "jobs"}[kind]
                    self.assertTrue(chosen["everything"] or name in chosen[group])


class DevelopFullRun(unittest.TestCase):
    sha = "a" * 40
    repository = "owner/repo"

    def run_record(self, **changes) -> dict:
        return {"id": 5, "head_sha": self.sha, "event": "push", "head_branch": "develop", "status": "completed",
                "conclusion": "success", "run_attempt": 1, "html_url": "https://example.test/5", **changes}

    def judge(self, *runs, gate="success") -> bool:
        return FULL_RUN.judge(self.sha, list(runs), lambda _: [job(1, FULL_RUN.GATE, gate)])[0]

    def test_only_a_passed_full_run_of_this_commit_counts(self) -> None:
        self.assertTrue(self.judge(self.run_record()))
        self.assertFalse(self.judge())
        for change in ({"head_sha": "b" * 40}, {"event": "pull_request"}, {"head_branch": "main"},
                       {"status": "in_progress", "conclusion": None}, {"conclusion": "failure"},
                       {"conclusion": "cancelled"}):
            with self.subTest(change=change):
                self.assertFalse(self.judge(self.run_record(**change)))
        self.assertIn("proves nothing", FULL_RUN.judge(
            self.sha, [self.run_record(conclusion="cancelled")], lambda _: [])[1])
        self.assertFalse(self.judge(self.run_record(), gate="failure"))
        self.assertFalse(self.judge(self.run_record(), self.run_record(id=6, conclusion="failure")))
        self.assertTrue(self.judge(self.run_record(id=4, conclusion="failure"), self.run_record()))

    def test_an_unanswered_request_never_passes(self) -> None:
        with mock.patch.object(FULL_RUN, "require", side_effect=FULL_RUN.ApiError("no answer")), \
                contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(FULL_RUN.main(["require", "--repository", self.repository, "--sha", self.sha]), 1)

    def report(self, passed: bool, open_issues: list[int], head: str | None = None) -> tuple[str, list]:
        calls = []

        def api(path, method="GET", payload=None):
            if method != "GET":
                calls.append((method, path.removeprefix(f"repos/{self.repository}/"), payload))
                return {"number": 9}
            if "/issues?" in path:
                return [{"number": number} for number in open_issues] + [{"number": 1, "pull_request": {}}]
            if "/jobs?" in path:
                return {"jobs": [job(1, "Rust (Linux · 1/2)", "failure"), job(2, "Passed job", "success"),
                                 job(3, FULL_RUN.GATE, "failure")]}
            return {"sha": head or self.sha}

        return FULL_RUN.report(self.repository, self.sha, 5, "https://example.test/5", passed, api), calls

    def test_a_failure_creates_one_issue_and_then_updates_it(self) -> None:
        message, calls = self.report(False, [])
        self.assertEqual(message, "created issue 9")
        method, path, payload = calls[-1]
        self.assertEqual((method, path, payload["labels"]), ("POST", "issues", [FULL_RUN.LABEL]))
        self.assertIn("Rust (Linux · 1/2)", payload["body"])
        self.assertIn(self.sha, payload["body"])
        self.assertNotIn("Passed job", payload["body"])
        message, calls = self.report(False, [7, 8])
        self.assertEqual(message, "updated issue 7")
        self.assertEqual([(method, path) for method, path, _ in calls],
                         [("PATCH", "issues/7"), ("POST", "issues/7/comments")])

    def test_only_a_pass_of_the_newest_commit_closes_the_issue(self) -> None:
        self.assertEqual(self.report(True, [])[1], [])
        self.assertEqual(self.report(True, [7], head="b" * 40)[1], [])
        _, calls = self.report(True, [7])
        self.assertEqual(calls[-1], ("PATCH", "issues/7", {"state": "closed", "state_reason": "completed"}))

    def test_a_superseded_run_never_touches_the_issue(self) -> None:
        for passed in (True, False):
            for issues in ([], [7]):
                with self.subTest(passed=passed, issues=issues):
                    message, calls = self.report(passed, issues, head="b" * 40)
                    self.assertEqual((message, calls), ("a newer develop commit decides about the issue", []))

    def test_only_the_newest_develop_commit_keeps_a_full_run(self) -> None:
        ci = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))
        main = "github.ref == 'refs/heads/main'"
        # A cancelled run leaves failed checks on its commit. So only a new commit cancels a run: the
        # run of the label full-ci has its own group, and `labeled` and `reopened` wait (OV170-347).
        full = ci["jobs"]["changes"]["steps"][1]["env"]["FULL"].removeprefix("${{ ").removesuffix(" }}")
        self.assertEqual(ci["concurrency"], {
            "group": "ci-${{ github.workflow }}-${{ github.event_name }}-${{ " + main
                     + " && github.sha || github.head_ref || github.ref }}-${{ " + full
                     + " && 'full-ci' || 'default' }}",
            "cancel-in-progress": "${{ " + main.replace("==", "!=")
                                  + " && github.event.action != 'labeled' && github.event.action != 'reopened' }}"})

    def test_the_workflow_reports_the_develop_run(self) -> None:
        ci = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))
        self.assertEqual(ci[True]["push"]["branches"], ["main", "develop"])
        self.assertEqual(ci["permissions"], {"contents": "read"})
        report = ci["jobs"]["develop-full-run"]
        self.assertEqual(report["needs"], "protected-merge-gate")
        # always() would also report a run that a newer push cancelled.
        for part in ("!cancelled()", "github.event_name == 'push'", "refs/heads/develop"):
            self.assertIn(part, report["if"])
        self.assertEqual(report["permissions"], {"actions": "read", "contents": "read", "issues": "write"})
        self.assertEqual(report["steps"][-1]["env"]["GH_TOKEN"], "${{ github.token }}")

    def test_a_candidate_may_be_built_beside_the_full_run_behind_every_other_gate(self) -> None:
        text = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertNotIn("develop-full-run.py", text)
        release = yaml.safe_load(text)
        self.assertEqual(release["permissions"]["actions"], "read")
        gate = release["jobs"]["test-release-gate"]
        self.assertEqual(gate["needs"], "public-stable-docs")
        self.assertIn("scripts/check-test-release-gate.py", str(gate["steps"]))
        self.assertNotIn("continue-on-error", str(gate))
        # Every job that builds or uploads waits for this gate, directly or through another job.
        jobs = release["jobs"]
        def waits(name: str) -> bool:
            needs = jobs[name].get("needs", [])
            needs = [needs] if isinstance(needs, str) else needs
            return "test-release-gate" in needs or any(map(waits, needs))
        self.assertEqual({name for name in jobs if not waits(name)}, {"public-stable-docs", "test-release-gate"})

    def test_no_candidate_job_compiles_hive_only_to_ask_its_version(self) -> None:
        call = re.compile(r"scripts/check-release-version\.sh (?:\\\n|.)*")
        found = {}
        for name in ("release", "release-publish", "release-runtime"):
            jobs = yaml.safe_load((ROOT / f".github/workflows/{name}.yml").read_text(encoding="utf-8"))["jobs"]
            for job_id, body in jobs.items():
                calls = [line for step in body.get("steps", []) for line in call.findall(str(step.get("run", "")))]
                for line in calls:
                    self.assertRegex(line, "--source-only|--binary", f"{name}: {job_id}")
                if calls:
                    found[f"{name}: {job_id}"] = ["binary" if "--binary" in line else "source" for line in calls]
        self.assertEqual(found, {
            "release: test-release-gate": ["source"], "release: predecessor-recovery": ["binary"],
            "release: unix": ["source", "binary"], "release: windows": ["source", "binary"],
            "release: npm-umbrella": ["source"], "release-publish: publish": ["source", "binary"],
            "release-runtime: macos": ["source", "binary"], "release-runtime: linux": ["source", "binary"],
            "release-runtime: windows": ["source", "binary"]})

    def test_no_release_build_restores_a_cache(self) -> None:
        for name in ("release", "release-publish"):
            text = (ROOT / f".github/workflows/{name}.yml").read_text(encoding="utf-8")
            self.assertNotRegex(text, r"actions/cache|rust-cache|(?m:^ +cache:)", name)

    def test_a_candidate_run_ends_well_only_when_every_job_passed(self) -> None:
        jobs = yaml.safe_load((ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8"))["jobs"]
        self.assertEqual(set(jobs["npm-umbrella"]["needs"]),
                         {"unix", "windows", "real-host-clients", "predecessor-recovery"})
        for name, body in jobs.items():
            self.assertNotIn("continue-on-error", body, name)
            self.assertIn(body.get("if"), (None, "${{ inputs.channel == 'test' }}", "${{ inputs.channel == 'stable' }}"))

    @unittest.skipUnless(shutil.which("jq") and (os.name != "nt" or GIT_BASH.is_file()), "no jq or bash")
    def test_the_publish_job_refuses_a_candidate_run_that_did_not_pass(self) -> None:
        _, steps, _ = self.publication()
        script = next(step for step in steps if step.get("id") == "candidate")["run"]
        passed = {"name": "Release candidate", "event": "workflow_dispatch", "head_branch": "develop",
                  "conclusion": "success", "head_sha": self.sha}

        def accepts(**change) -> bool:
            with tempfile.TemporaryDirectory() as folder:
                output = Path(folder) / "output"
                output.touch()
                answer = json.dumps({**passed, **change})
                fake = f"gh() {{ printf '%s' {shlex.quote(answer)}; }}\n"
                done = subprocess.run(
                    [str(GIT_BASH) if os.name == "nt" else "bash", "-eo", "pipefail", "-c", fake + script],
                    env={**os.environ, "GITHUB_REPOSITORY": self.repository, "RUN_ID": "7",
                         "EXPECTED_BRANCH": "develop", "GITHUB_OUTPUT": output.as_posix()},
                    capture_output=True, check=False)
                written = output.read_text(encoding="utf-8").strip()
            self.assertEqual(written, f"sha={self.sha}" if done.returncode == 0 else "")
            return done.returncode == 0

        self.assertTrue(accepts())
        for change in ({"conclusion": "failure"}, {"conclusion": "cancelled"}, {"conclusion": None},
                       {"head_branch": "main"}, {"event": "push"}, {"name": "CI"}):
            with self.subTest(change=change):
                self.assertFalse(accepts(**change))

    def publication(self) -> tuple[dict, list[dict], int]:
        """The publish job, its steps and the place of the step that requires the full run."""
        path = ROOT / ".github/workflows/release-publish.yml"
        jobs = yaml.safe_load(path.read_text(encoding="utf-8"))["jobs"]
        self.assertEqual(set(jobs), {"publish"})
        steps = jobs["publish"]["steps"]
        places = [index for index, step in enumerate(steps) if "develop-full-run.py" in str(step.get("run"))]
        self.assertEqual(len(places), 1)
        return jobs["publish"], steps, places[0]

    def test_a_test_publication_requires_the_full_run_before_anything_is_sent(self) -> None:
        publish, steps, place = self.publication()
        step = steps[place]
        self.assertEqual(step["if"], "${{ inputs.channel == 'test' }}")
        self.assertNotIn("continue-on-error", str(publish))
        self.assertEqual(publish["permissions"]["actions"], "read")
        self.assertEqual(step["env"], {"CANDIDATE_SHA": "${{ steps.candidate.outputs.sha }}",
                                       "GH_TOKEN": "${{ github.token }}"})
        # The same commit is checked out, and its candidate run must have succeeded.
        before = steps[:place]
        checkout = next(item for item in before if "actions/checkout@" in str(item.get("uses")))
        self.assertEqual(checkout["with"]["ref"], step["env"]["CANDIDATE_SHA"])
        candidate = next(item for item in before if item.get("id") == "candidate")
        self.assertIn('test "$(jq -r .conclusion <<<"$metadata")" = "success"', candidate["run"])
        self.assertIn(".head_sha", candidate["run"])
        for sent in ("npm publish", "gh release create", "git push", "git tag"):
            self.assertNotIn(sent, str(before))
        # No later step runs after a refusal.
        for item in steps[place + 1:]:
            self.assertNotRegex(str(item.get("if", "")), r"always\(\)|failure\(\)|cancelled\(\)", item.get("name"))

    def test_the_publish_step_refuses_every_full_run_that_did_not_pass_for_this_commit(self) -> None:
        _, steps, place = self.publication()
        program, script, *arguments = shlex.split(steps[place]["run"].replace("$CANDIDATE_SHA", self.sha))
        self.assertEqual((program, script), ("python3", "scripts/ci/develop-full-run.py"))

        def publishes(*runs: dict, gate: str = "success", answered: bool = True) -> bool:
            asked = []

            def gh(command, **_):
                asked.append(command[-1])
                answer = {"jobs": [job(1, FULL_RUN.GATE, gate)]} if "/jobs?" in command[-1] else {"workflow_runs": runs}
                return subprocess.CompletedProcess(command, 0 if answered else 1, json.dumps(answer), "no answer")

            with mock.patch.object(FULL_RUN.subprocess, "run", side_effect=gh), \
                    mock.patch.dict(os.environ, {"GITHUB_REPOSITORY": self.repository}), \
                    contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                code = FULL_RUN.main(arguments)
            self.assertIn(f"head_sha={self.sha}", asked[0])
            return code == 0

        self.assertTrue(publishes(self.run_record()))
        for name, change in (("failed", {"conclusion": "failure"}), ("cancelled", {"conclusion": "cancelled"}),
                             ("timed out", {"conclusion": "timed_out"}),
                             ("still running", {"status": "in_progress", "conclusion": None}),
                             ("waiting", {"status": "queued", "conclusion": None}),
                             ("other commit", {"head_sha": "b" * 40}), ("pull request", {"event": "pull_request"}),
                             ("other branch", {"head_branch": "main"})):
            with self.subTest(run=name):
                self.assertFalse(publishes(self.run_record(**change)))
        self.assertFalse(publishes(), "a missing run")
        self.assertFalse(publishes(self.run_record(), self.run_record(id=6, status="in_progress", conclusion=None)))
        self.assertFalse(publishes(self.run_record(), gate="failure"))
        self.assertFalse(publishes(self.run_record(), answered=False))


def job(identifier, name, conclusion):
    return {"id": identifier, "name": name, "conclusion": conclusion}


class RunnerLossRetry(unittest.TestCase):
    # Shapes copied from CI runs 50138293605 and 50075663542 (2026-12-17).
    lost = "The job was not acquired by Runner of type hosted even after multiple attempts"
    superseded = "Canceling since a higher priority waiting request for ci-CI-pull_request-x exists"
    by_person = "The run was canceled by @maintainer."

    def run_record(self, attempt=1, conclusion="failure"):
        return {"id": 10, "status": "completed", "conclusion": conclusion, "run_attempt": attempt}

    def lost_macos_jobs(self):
        return [job(1, "Rust (Linux build and lint)", "success"),
                job(2, "Transfer producer (macos-latest)", "cancelled"),
                job(3, "Transfer ${{ matrix.producer }} to ${{ matrix.os }}", "skipped"),
                job(4, "Protected merge gate", "failure")]

    def test_runner_loss_alone_is_retried(self) -> None:
        rerun, reason = RETRY.decide(self.run_record(), self.lost_macos_jobs(), {2: [self.lost]}, 10)
        self.assertTrue(rerun)
        self.assertIn("Transfer producer (macos-latest)", reason)

    def test_real_failures_are_never_retried(self) -> None:
        jobs = self.lost_macos_jobs() + [job(5, "Contract and Copier conformance", "failure")]
        self.assertEqual(RETRY.decide(self.run_record(), jobs, {2: [self.lost]}, 10),
                         (False, "job failure: Contract and Copier conformance"))
        jobs = self.lost_macos_jobs() + [job(6, "Rust (Linux full · shard 1/4)", "timed_out")]
        self.assertFalse(RETRY.decide(self.run_record(), jobs, {2: [self.lost]}, 10)[0])

    def test_superseded_or_person_cancelled_runs_are_left_alone(self) -> None:
        jobs = self.lost_macos_jobs() + [job(7, "Platform smoke (windows-latest)", "cancelled")]
        for message in (self.superseded, self.by_person):
            with self.subTest(message=message):
                rerun, reason = RETRY.decide(self.run_record(), jobs, {2: [self.lost], 7: [message]}, 10)
                self.assertFalse(rerun)
                self.assertIn("another reason", reason)
        self.assertEqual(RETRY.decide(self.run_record(), self.lost_macos_jobs(), {2: [self.lost]}, 11),
                         (False, "superseded by run 11"))

    def test_attempt_limit_and_finished_runs(self) -> None:
        self.assertTrue(RETRY.decide(self.run_record(attempt=2), self.lost_macos_jobs(), {2: [self.lost]}, 10)[0])
        self.assertFalse(RETRY.decide(self.run_record(attempt=3), self.lost_macos_jobs(), {2: [self.lost]}, 10)[0])
        self.assertFalse(RETRY.decide(self.run_record(conclusion="success"), [], {}, 10)[0])
        running = dict(self.run_record(), status="in_progress")
        self.assertFalse(RETRY.decide(running, self.lost_macos_jobs(), {2: [self.lost]}, 10)[0])
        self.assertEqual(RETRY.decide(self.run_record(), [job(4, "Protected merge gate", "failure")], {}, 10),
                         (False, "no job lost its runner"))

    def test_workflow_only_reacts_to_finished_ci_runs(self) -> None:
        workflow = yaml.safe_load((ROOT / ".github/workflows/ci-runner-retry.yml").read_text(encoding="utf-8"))
        self.assertEqual(workflow[True]["workflow_run"], {"workflows": ["CI"], "types": ["completed"]})
        self.assertEqual(workflow["permissions"]["actions"], "write")
        retry = workflow["jobs"]["retry"]
        self.assertIn("run_attempt < 3", retry["if"])
        self.assertIn("scripts/ci/retry-runner-loss.py", str(retry["steps"]))


class UnittestShards(unittest.TestCase):
    shard = load("unittest-shard.py")

    def test_every_test_runs_in_exactly_one_shard(self) -> None:
        tests = self.shard.flatten(unittest.defaultTestLoader.loadTestsFromName(
            "tests.conformance.release.test_ci_pipeline.ChangeClassification"))
        self.assertGreater(len(tests), 3)
        chosen = [test.id() for index in (1, 2, 3) for test in self.shard.select(tests, index, 3)]
        self.assertEqual(sorted(chosen), sorted(test.id() for test in tests))
        self.assertEqual(len(chosen), len(set(chosen)))

    def test_import_failures_appear_in_every_shard(self) -> None:
        tests = self.shard.flatten(unittest.defaultTestLoader.loadTestsFromNames(["tests.conformance.no_such_module"]))
        for index in (1, 2):
            self.assertEqual(len(self.shard.select(tests, index, 2)), 1)
        result = unittest.TestResult()
        unittest.TestSuite(self.shard.select(tests, 2, 2)).run(result)
        self.assertFalse(result.wasSuccessful())

    def test_command_line_runs_modules_from_the_repository_root(self) -> None:
        module = "tests.conformance.release.test_ci_pipeline.NextestFreeWorkflow"
        outputs = []
        for index in (1, 2):
            completed = subprocess.run(
                [sys.executable, str(ROOT / "scripts/ci/unittest-shard.py"), "--shard", f"{index}/2", module],
                cwd=ROOT, capture_output=True, text=True, timeout=120, check=False)
            self.assertEqual(completed.returncode, 0, completed.stderr)
            outputs.append(completed.stdout + completed.stderr)
        self.assertIn("shard 1/2: 1 of 2 tests", outputs[0])
        self.assertIn("shard 2/2: 1 of 2 tests", outputs[1])

    def test_an_empty_shard_passes_only_on_request_and_never_without_tests(self) -> None:
        module = "tests.conformance.release.test_ci_pipeline.NextestFreeWorkflow"
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()), \
                mock.patch.object(sys, "path", list(sys.path)):
            self.assertEqual(self.shard.main(["--shard", "3/3", module]), 1)
            self.assertEqual(self.shard.main(["--allow-empty", "--shard", "3/3", module]), 0)
            self.assertEqual(self.shard.main(["--allow-empty", "--shard", "1/1", "tests.conformance"]), 1)

    def test_shard_argument_is_bounded(self) -> None:
        self.assertEqual(self.shard.parse_shard("2/3"), (2, 3))
        for value in ("0/3", "4/3", "x/3", "3"):
            with self.subTest(value=value), self.assertRaises(Exception):
                self.shard.parse_shard(value)


class CargoShards(unittest.TestCase):
    runner = load("cargo-shard-runner.py")

    def run_shard(self, shard, listing, *options, codes=()):
        started = []
        results = iter(codes)

        def run(command, **_):
            if "--list" in command:
                return subprocess.CompletedProcess(command, 0, stdout=listing)
            started.append(command)
            return subprocess.CompletedProcess(command, next(results, 0))

        with mock.patch.dict(os.environ, HIVE_TEST_SHARD=shard), \
                mock.patch.object(self.runner.subprocess, "run", side_effect=run), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return self.runner.main(["binary", *options]), started

    def test_every_rust_test_runs_in_exactly_one_shard(self) -> None:
        names = [f"module::test_{number}" for number in range(11)]
        listing = "".join(f"{name}: test\n" for name in reversed(names)) + "speed: benchmark\n"
        chosen = []
        for index in (1, 2, 3):
            code, started = self.run_shard(f"{index}/3", listing)
            self.assertEqual(code, 0)
            for command in started:
                self.assertEqual(command[:2], ["binary", "--exact"])
                chosen += command[2:]
        self.assertEqual(sorted(chosen), sorted(names))

    def test_long_name_lists_are_split_without_loss(self) -> None:
        names = [f"test_{number:04}" for number in range(100)]
        batches = self.runner.batches(names, 200)
        self.assertGreater(len(batches), 1)
        self.assertEqual([name for batch in batches for name in batch], names)
        self.assertTrue(all(sum(len(name) + 3 for name in batch) <= 200 for batch in batches))

    def test_failures_bad_shards_and_filters_never_pass(self) -> None:
        with mock.patch.object(self.runner, "batches", return_value=[["a"], ["b"]]):
            self.assertEqual(self.run_shard("1/1", "a: test\nb: test\n", codes=(101, 0))[0], 101)
        self.assertEqual(self.run_shard("1/1", "a: test\n", "a_filter"), (2, []))
        for shard in ("", "0/2", "3/2", "x/2"):
            with self.subTest(shard=shard), self.assertRaises(ValueError):
                self.run_shard(shard, "a: test\n")


class SharedHive(unittest.TestCase):
    shared = load("shared-hive.py")

    def test_only_the_binary_of_this_commit_and_system_with_the_described_bytes_is_installed(self) -> None:
        shared = self.shared
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            built = root / "target" / "debug" / shared.NAME
            built.parent.mkdir(parents=True)
            built.write_bytes(b"binary one")
            folder = root / "target" / "shared-hive"
            with mock.patch.dict(os.environ, {"GITHUB_SHA": "a" * 40}):
                record = shared.pack(folder, root=root)
                self.assertEqual(record["commit"], "a" * 40)
                built.unlink()
                self.assertEqual(shared.install(folder, root=root).read_bytes(), b"binary one")
                (folder / shared.NAME).write_bytes(b"binary two")
                with self.assertRaisesRegex(shared.SharedHiveError, "SHA-256"):
                    shared.install(folder, root=root)
                (folder / shared.NAME).write_bytes(b"binary one")
                for key, value in (("system", "Other"), ("schema_version", 2), ("file", "other"), ("commit", "")):
                    with self.subTest(key=key):
                        (folder / shared.RECORD).write_text(json.dumps({**record, key: value}), encoding="utf-8")
                        with self.assertRaisesRegex(shared.SharedHiveError, key):
                            shared.install(folder, root=root)
                (folder / shared.RECORD).write_text(json.dumps(record), encoding="utf-8")
                shared.install(folder, root=root)
            with mock.patch.dict(os.environ, {"GITHUB_SHA": "b" * 40}), \
                    self.assertRaisesRegex(shared.SharedHiveError, "commit"):
                shared.install(folder, root=root)
            environment = {key: value for key, value in os.environ.items() if key != "GITHUB_SHA"}
            with mock.patch.dict(os.environ, environment, clear=True), \
                    self.assertRaisesRegex(shared.SharedHiveError, "GITHUB_SHA"):
                shared.install(folder, root=root)
            (folder / shared.RECORD).unlink()
            with mock.patch.dict(os.environ, {"GITHUB_SHA": "a" * 40}), self.assertRaises(shared.SharedHiveError):
                shared.install(folder, root=root)


class NextestFreeWorkflow(unittest.TestCase):
    """Target of the shard command-line test: exactly two quick tests."""

    def test_first(self) -> None:
        self.assertTrue(True)

    def test_second(self) -> None:
        self.assertTrue(True)


class WorkflowShape(unittest.TestCase):
    workflow = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))

    def test_each_job_runs_only_when_the_classification_selects_it(self) -> None:
        jobs = self.workflow["jobs"]
        self.assertIn("scripts/ci/classify-changes.py", jobs["changes"]["steps"][1]["run"])
        for job_id, condition in (("conformance", "conformance != '[]'"), ("conformance-windows", "windows != '[]'"),
                                  ("macos", "macos != '[]'"),
                                  ("rust", "rust != '[]'"), ("platform-unit", "unit != '[]'"),
                                  ("copier", "copier == 'true'"), ("platform-smoke", "smoke == 'true'"),
                                  ("transfer-produce", "transfer == 'true'"), ("quick", "quick == 'true'"),
                                  ("monitor", "monitor == 'true'")):
            with self.subTest(job=job_id):
                self.assertEqual(jobs[job_id]["if"], f"needs.changes.outputs.{condition}")
                output = condition.split(" ")[0]
                self.assertEqual(jobs["changes"]["outputs"][output], f"${{{{ steps.classify.outputs.{output} }}}}")

    def test_a_pull_request_runs_the_fast_checks_on_one_linux_runner(self) -> None:
        self.assertEqual(self.workflow[True]["pull_request"]["types"], ["opened", "synchronize", "reopened", "labeled"])
        classify = self.workflow["jobs"]["changes"]["steps"][1]
        # `opened` leaves the full run to the `labeled` event of the same pull request (OV170-347).
        self.assertEqual(classify["env"]["FULL"], "${{ github.event.action != 'opened' && "
                         "contains(github.event.pull_request.labels.*.name, 'full-ci') }}")
        self.assertIn('--full "$FULL"', classify["run"])
        quick = self.workflow["jobs"]["quick"]
        self.assertEqual((quick["runs-on"], "strategy" in quick), ("ubuntu-latest", False))
        self.assertEqual(self.workflow["jobs"]["changes"]["outputs"]["compile"], "${{ steps.classify.outputs.compile }}")
        steps = {step["run"].splitlines()[-1]: step.get("if") for step in quick["steps"] if "run" in step}
        self.assertEqual(steps, {
            "python3 scripts/dev-check.py quick --base HEAD^1": None,
            "python scripts/test-lanes.py --jobs 4 --modules ${{ needs.changes.outputs.documentation }}":
                "needs.changes.outputs.documentation != ''",
            "cargo check --workspace --all-targets --all-features --locked": "needs.changes.outputs.compile == 'true'"})

    def test_linux_shards_hold_every_module_of_every_lane_exactly_once(self) -> None:
        lanes = LANES.load_manifest()
        LANES.validate_manifest(lanes)
        times = LANES.load_times("posix")
        job = self.workflow["jobs"]["conformance"]
        self.assertFalse(job["strategy"]["fail-fast"])
        self.assertEqual(job["strategy"]["matrix"],
                         {"include": "${{ fromJSON(needs.changes.outputs.conformance) }}"})
        run = []
        for row in CLASSIFY.full_plan()["conformance"]:
            index, total = LANES.parse_shard(row["shard"])
            run += LANES.split_modules(lanes[row["select"].removeprefix("--lane ")]["modules"], total, times)[index - 1]
            self.assertTrue(row["build"])
        self.assertEqual(sorted(run), sorted(LANES.expected_modules()))
        self.assertEqual(sum(row["terminals"] for row in CLASSIFY.full_plan()["conformance"]), 1)
        command = next(step["run"] for step in job["steps"] if "test-lanes.py" in str(step.get("run")))
        self.assertIn("test-lanes.py ${{ matrix.select }} --shard ${{ matrix.shard }}", command)

    def test_no_step_waits_for_a_shard_number_that_never_comes(self) -> None:
        """Shards are named "1/2": a step comparing with a bare number is skipped without notice."""
        for name, job in self.workflow["jobs"].items():
            for step in job.get("steps", []):
                self.assertNotRegex(str(step.get("if", "")), r"matrix\.shard == \d", name)
        monitor = [step for step in self.workflow["jobs"]["conformance"]["steps"]
                   if "unix-monitor-ci.py" in step.get("run", "")]
        self.assertEqual([step["if"] for step in monitor], ["matrix.terminals"])

    def test_rust_shards_cover_every_slice_once(self) -> None:
        plan = CLASSIFY.full_plan()
        self.assertEqual(plan["rust_packages"], "--workspace")
        self.assertEqual(plan["unit_packages"], "-p hive-core -p hive-render -p hive-update -p hive-cli")
        for job_id, name, triple in (("rust", "rust", "X86_64_UNKNOWN_LINUX_GNU"),
                                     ("platform-unit", "unit", "X86_64_PC_WINDOWS_MSVC")):
            with self.subTest(job=job_id):
                job = self.workflow["jobs"][job_id]
                matrix = job["strategy"]["matrix"]
                self.assertEqual(matrix["shard"], f"${{{{ fromJSON(needs.changes.outputs.{name}) }}}}")
                self.assertEqual(plan[name], CLASSIFY.shards(len(plan[name])))
                self.assertFalse(job["strategy"]["fail-fast"])
                step = next(step for step in job["steps"] if "cargo test" in str(step.get("run")))
                self.assertIn(f"${{{{ needs.changes.outputs.{name}_packages }}}}", step["run"])
                self.assertEqual(step["env"]["HIVE_TEST_SHARD"], "${{ matrix.shard }}")
                self.assertIn("cargo-shard-runner.py", step["env"][f"CARGO_TARGET_{triple}_RUNNER"])

    def test_windows_tests_use_a_work_drive_folder_that_is_always_deleted(self) -> None:
        folder = "${{ runner.temp }}\\hive-tests"
        for job_id, command in (("conformance-windows", "test-lanes.py"), ("platform-unit", "cargo test")):
            with self.subTest(job=job_id):
                steps = self.workflow["jobs"][job_id]["steps"]
                test = next(index for index, step in enumerate(steps) if command in str(step.get("run")))
                self.assertEqual((steps[test]["env"]["TEMP"], steps[test]["env"]["TMP"]), (folder, folder))
                self.assertIn("New-Item -ItemType Directory", steps[test - 1]["run"])
                self.assertIn("'hive-tests'", steps[test - 1]["run"])
                clean = steps[test + 1]
                self.assertEqual(clean["if"], "always()")
                self.assertIn("Remove-Item -LiteralPath $folder -Recurse -Force", clean["run"])
                self.assertIn("throw", clean["run"])
        # One Windows job keeps the default folder on drive C, with its short path name.
        self.assertNotIn("hive-tests", str(self.workflow["jobs"]["platform-smoke"]))

    def test_conformance_jobs_test_the_one_binary_the_build_job_made(self) -> None:
        jobs = self.workflow["jobs"]
        build = str(jobs["build"]["steps"])
        self.assertIn("cargo build --bin hive --all-features --locked", build)
        self.assertIn("scripts/ci/shared-hive.py pack", build)
        self.assertEqual((jobs["build"]["runs-on"], jobs["conformance"]["runs-on"]), ("ubuntu-latest",) * 2)
        self.assertEqual(jobs["build"]["if"], jobs["conformance"]["if"])
        self.assertEqual(jobs["conformance"]["needs"], ["changes", "build"])
        self.assertNotIn("cargo build", str(jobs["conformance"]["steps"]))
        # Exactly the rows that start the CLI download and check the shared binary.
        shared = [step for step in jobs["conformance"]["steps"]
                  if "download-artifact" in str(step.get("uses")) or "shared-hive.py install" in str(step.get("run"))]
        self.assertEqual([step["if"] for step in shared], ["matrix.build"] * 2)
        # Windows builds in each job: the wait for a shared build costs more than it saves.
        self.assertIn("cargo build --bin hive --all-features --locked", str(jobs["conformance-windows"]["steps"]))

    def test_the_rust_cache_generation_changes_with_the_cargo_profiles(self) -> None:
        # The cache key of Swatinem/rust-cache does not include Cargo.toml profile settings. After
        # a profile change, give RUST_CACHE_GENERATION in ci.yml a new value and record both here.
        profiles = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["profile"]
        digest = hashlib.sha256(json.dumps(profiles, sort_keys=True).encode()).hexdigest()[:16]
        self.assertEqual((self.workflow["env"]["RUST_CACHE_GENERATION"], digest), ("2", "366ce9a564d0fbca"))

    def test_the_gate_waits_for_every_other_job(self) -> None:
        jobs = self.workflow["jobs"]
        # GitHub accepts a skipped required check, so the gate must also run, and fail, when the run
        # was cancelled. Never relax this condition to hide a cancelled run (OV170-347).
        self.assertEqual(jobs["protected-merge-gate"]["if"], "always()")
        # transfer-consume needs transfer-produce, so its result covers both. The report runs after the gate.
        self.assertEqual(set(jobs["protected-merge-gate"]["needs"]),
                         set(jobs) - {"protected-merge-gate", "transfer-produce", "develop-full-run"})

    def gate(self, **results: str) -> int:
        """Run the real gate script; every job is selected and passed unless `results` says otherwise."""
        step = self.workflow["jobs"]["protected-merge-gate"]["steps"][0]
        jobs = {name: "true success" for name in self.workflow["jobs"]["protected-merge-gate"]["env"]}
        jobs["CHANGES"] = "success"
        bash = GIT_BASH if os.name == "nt" else shutil.which("bash")
        if not bash or not Path(bash).is_file():
            self.skipTest("bash is required for the gate script")
        return subprocess.run([str(bash), "--noprofile", "--norc", "-eo", "pipefail", "-c", step["run"]],
                              env={**os.environ, **jobs, **results}, capture_output=True, check=False).returncode

    def test_gate_accepts_a_job_left_out_and_refuses_a_failed_one(self) -> None:
        names = [name for name in self.workflow["jobs"]["protected-merge-gate"]["env"] if name != "CHANGES"]
        self.assertEqual(len(names), 11)
        self.assertEqual(self.gate(), 0)
        self.assertEqual(self.gate(**dict.fromkeys(names, "false skipped")), 0)
        for name in names:
            for value in ("true failure", "true cancelled", "true skipped", "false success", "false failure",
                          "false cancelled", " skipped", " success"):
                with self.subTest(job=name, value=value):
                    self.assertEqual(self.gate(**{name: value}), 1)
        for value in ("failure", "cancelled", "skipped", ""):
            with self.subTest(changes=value):
                self.assertEqual(self.gate(CHANGES=value), 1)

    def test_gate_reads_the_same_selection_as_each_job(self) -> None:
        jobs = self.workflow["jobs"]
        for name, value in jobs["protected-merge-gate"]["env"].items():
            if name == "CHANGES":
                self.assertEqual(value, "${{ needs.changes.result }}")
                continue
            selected, result = re.fullmatch(r"\$\{\{ (.+?) \}\} \$\{\{ needs\.([\w-]+)\.result \}\}", value).groups()
            with self.subTest(job=result):
                condition = jobs["transfer-produce" if result == "transfer-consume" else result]["if"]
                self.assertEqual(selected, condition.removesuffix(" == 'true'"))

    def test_windows_conformance_shards_cover_every_slice_once(self) -> None:
        job = self.workflow["jobs"]["conformance-windows"]
        self.assertEqual(job["strategy"]["matrix"], {"include": "${{ fromJSON(needs.changes.outputs.windows) }}"})
        rows = CLASSIFY.full_plan()["windows"]
        self.assertEqual([row["shard"] for row in rows], CLASSIFY.shards(len(rows)))
        self.assertEqual({row["modules"] for row in rows}, {" ".join(CLASSIFY.WINDOWS_MODULES)})
        self.assertFalse(job["strategy"]["fail-fast"])
        self.assertIn("--shard ${{ matrix.shard }} --jobs 4 --modules ${{ matrix.modules }}", str(job["steps"]))

    def test_upgrade_contract_conformance_runs_on_windows_and_the_mac(self) -> None:
        windows = CLASSIFY.WINDOWS_MODULES
        mac = dict(MAC.steps())["contracts"]
        for module in ("tests.conformance.contracts.test_upgrade_contract",
                       "tests.conformance.contracts.test_static_contracts"):
            with self.subTest(module=module):
                self.assertIn(module, windows)
                self.assertIn(module, mac)
                self.assertIn(module.replace(".", "/") + ".py", CLASSIFY.PLATFORM_TEST_MODULES)

    def test_tests_that_only_windows_can_run_have_a_windows_job_and_product_links(self) -> None:
        # OV170-291: Linux skips these modules, so a job or a link recorded there proves nothing.
        links = json.loads((ROOT / CLASSIFY.LINKS).read_text(encoding="utf-8"))["modules"]
        # Not console tests. No CI job runs them; docs/research/overhaul/OV170-291.md says why.
        left_out = {"tests.conformance.contracts.test_usage_monitor",
                    "tests.conformance.contracts.test_developer_digest"}
        only = {name for name in CLASSIFY.read_inventory() if re.search(
            r"^@unittest\.skipUnless\(os\.name == .nt.", (ROOT / (name.replace(".", "/") + ".py")).read_text(
                encoding="utf-8"), re.MULTILINE)}
        self.assertGreaterEqual(len(only), 6)
        self.assertEqual(only - left_out - set(CLASSIFY.WINDOWS_MODULES), set())
        for name in CLASSIFY.WINDOWS_MODULES:
            with self.subTest(module=name):
                self.assertIn(name.replace(".", "/") + ".py", CLASSIFY.PLATFORM_TEST_MODULES)
                self.assertTrue(any(path.startswith(("crates/", "harness/")) for path in links[name]))

    def test_only_the_full_run_uses_a_mac_and_never_apple_silicon(self) -> None:
        # Apple silicon runners made jobs wait for hours (maintainer, 2026-12-23). Intel ones did not.
        self.assertEqual(self.workflow["jobs"]["macos"]["runs-on"], "macos-15-intel")
        self.assertEqual(CLASSIFY.decide("pull_request", "develop", ["crates/hive-cli/src/msg.rs"])["macos"], [])
        for job_id, job in self.workflow["jobs"].items():
            if job_id != "macos":
                with self.subTest(job=job_id):
                    self.assertNotIn("macos-", str([job["runs-on"], job.get("strategy")]))

    def test_the_macos_job_runs_the_steps_of_the_mac_script(self) -> None:
        job = self.workflow["jobs"]["macos"]
        rows = CLASSIFY.full_plan()["macos"]
        self.assertEqual(job["strategy"], {"fail-fast": False, "matrix": {
            "include": "${{ fromJSON(needs.changes.outputs.macos) }}"}})
        # A job that is left out shows its name as written, so the name holds no matrix value.
        self.assertNotIn("matrix", job["name"])
        self.assertNotIn("continue-on-error", str(job))
        step = next(step for step in job["steps"] if "mac-local-checks.py" in str(step.get("run")))
        self.assertEqual(step["run"], "python scripts/mac-local-checks.py --only ${{ matrix.checks }}")
        self.assertEqual(step["env"]["HIVE_TEST_SHARD"], "${{ matrix.shard }}")
        self.assertIn("cargo-shard-runner.py", step["env"]["CARGO_TARGET_X86_64_APPLE_DARWIN_RUNNER"])
        steps = dict(MAC.steps())
        self.assertIn("--workspace", steps["clippy"])
        # Two steps repeat a part of the unit tests; the transfer needs the archive of a Windows job.
        left_out = {"update-bridge", "workspace-folders", "transfer-produce", "transfer-from-windows"}
        self.assertEqual({name for row in rows for name in row["checks"].split()}, set(steps) - left_out)
        # A free account runs five macOS jobs at once, and a candidate built beside this run asks two.
        release = yaml.safe_load((ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8"))
        builds = [row for row in release["jobs"]["unix"]["strategy"]["matrix"]["include"]
                  if row["runner"].startswith("macos-")]
        self.assertLessEqual(len(rows) + len(builds), 5)
        units = [row["shard"] for row in rows if row["checks"] == "unit-tests"]
        self.assertEqual(units, CLASSIFY.shards(len(units)))
        self.assertEqual({row["shard"] for row in rows if "unit-tests" not in row["checks"]}, {"1/1"})
        for module in steps["contracts"][steps["contracts"].index("--modules") + 1:]:
            self.assertIn(module.replace(".", "/") + ".py", CLASSIFY.PLATFORM_TEST_MODULES)

    def test_every_former_macos_check_still_has_an_owner(self) -> None:
        mac = " ".join(" ".join(command) for _, command in MAC.steps())
        for kept in ("update_bridge", "clippy", "--locked workspace", "produce --multi",
                     "consume --multi", "--require-cross-os"):
            with self.subTest(kept=kept):
                self.assertIn(kept, mac)
        path = ROOT / ".github/workflows/macos-hosted-checks.yml"
        hosted = yaml.safe_load(path.read_text(encoding="utf-8"))
        runs = " ".join(str(step.get("run", "")) for step in hosted["jobs"]["macos"]["steps"])
        for kept in ("qualify-interactive-cli.py", "posix-legacy-ci.py npm-retired direct",
                     "--legacy-version 0.13.2-test.1 direct", "native-core-removal.py npm",
                     "unix-monitor-ci.py real"):
            with self.subTest(kept=kept):
                self.assertIn(kept, runs)
        for script in ("qualify-interactive-cli.py", "posix-legacy-ci.py", "native-core-removal.py"):
            with self.subTest(refused=script):
                self.assertNotIn(script, mac)

    def test_mac_checks_refuse_other_systems_and_say_so(self) -> None:
        for arguments in ([], ["--only", "no-such-step"]):
            with self.subTest(arguments=arguments), \
                    mock.patch.object(MAC.platform, "system", return_value="Linux"), \
                    contextlib.redirect_stdout(io.StringIO()) as printed:
                self.assertEqual(MAC.main(arguments), 2)
                self.assertIn("mac-local-checks: FAIL", printed.getvalue())

    def test_a_check_that_did_not_run_is_never_a_pass(self) -> None:
        clean = {"rev-parse": "a" * 40, "status": ""}
        with mock.patch.object(MAC.platform, "system", return_value="Darwin"), \
                mock.patch.object(MAC, "output", side_effect=lambda *command: clean[command[1]]), \
                mock.patch.object(MAC, "fetch_windows_transfer", return_value="no archive"), \
                contextlib.redirect_stdout(io.StringIO()) as printed:
            self.assertEqual(MAC.main(["--only", "transfer-from-windows"]), 1)
        self.assertIn("NOT RUN transfer-from-windows (no archive)", printed.getvalue())
        self.assertIn("**FAIL**", printed.getvalue())

    def test_release_builds_the_arm64_mac_package_on_intel_and_the_mac_runs_it(self) -> None:
        path = ROOT / ".github/workflows/release.yml"
        unix = yaml.safe_load(path.read_text(encoding="utf-8"))["jobs"]["unix"]
        row = next(row for row in unix["strategy"]["matrix"]["include"]
                   if row["target"] == "aarch64-apple-darwin")
        self.assertEqual(row["runner"], "macos-15-intel")
        moved = {"Qualify exact and grounded source graph questions": "candidate-source-graph",
                 "Verify native runtime": "candidate-version",
                 "Qualify every public stable predecessor": "candidate-predecessors"}
        steps = {step.get("name"): step for step in unix["steps"]}
        on_mac = dict(MAC.candidate_steps(Path("work"), "0.17.0", "0.17.0-test.28"))
        for name, owner in moved.items():
            with self.subTest(step=name):
                self.assertIn("matrix.target != 'aarch64-apple-darwin'", steps[name]["if"])
                self.assertIn(owner, on_mac)
        self.assertIn("--require-graphify-preview", on_mac["candidate-source-graph"])
        for name in ("Verify native architecture", "Apply and verify explicit macOS ad-hoc signature",
                     "Generate GitHub artifact attestations"):
            with self.subTest(kept=name):
                self.assertNotIn("aarch64", str(steps[name].get("if", "")))

    def candidate(self, folder: Path, recorded: str | None = None) -> None:
        archive = folder / "aigent-hive-0.17.0-aarch64-apple-darwin.tar.gz"
        with tarfile.open(archive, "w:gz") as made:
            item = tarfile.TarInfo("aigent-hive-0.17.0-aarch64-apple-darwin/hive")
            item.size = 4
            made.addfile(item, io.BytesIO(b"hive"))
        digest = recorded or hashlib.sha256(archive.read_bytes()).hexdigest()
        Path(f"{archive}.sha256").write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
        (folder / "aigent-hive-darwin-arm64-0.17.0-test.28.tgz").write_bytes(b"npm")

    def test_mac_checks_only_an_authentic_candidate_of_this_commit(self) -> None:
        with tempfile.TemporaryDirectory() as made, \
                mock.patch.object(MAC, "output", return_value="a" * 40), \
                mock.patch.object(MAC.subprocess, "run") as run:
            work = Path(made)
            with self.assertRaisesRegex(ValueError, "was built from"):
                MAC.fetch_candidate("7", "b" * 40, work)
            run.assert_not_called()
            self.candidate(work, "0" * 64)
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                MAC.fetch_candidate("7", "a" * 40, work)
            self.candidate(work)
            self.assertEqual(MAC.fetch_candidate("7", "a" * 40, work), ("0.17.0", "0.17.0-test.28"))
            self.assertEqual((work / MAC.CANDIDATE).read_bytes(), b"hive")
            verified = [call.args[0] for call in run.call_args_list if "attestation" in call.args[0]]
            self.assertEqual(len(verified), 2)
            home = MAC.isolated_home(work)
            self.assertTrue(Path(home["HOME"]).is_relative_to(work))
            self.assertTrue(Path(home["CODEX_HOME"]).is_relative_to(work))

    def test_candidate_version_check_reads_the_shown_build(self) -> None:
        for shown, code in (("AIgent Hive v0.17.0-test #28 · developer test build", 0),
                            ("AIgent Hive v0.17.0-test #27 · developer test build", 1),
                            ("AIgent Hive v0.17.0 (released 2027-01-01)", 1)):
            script = ("import subprocess, types\nsubprocess.run = lambda command, **_: "
                      "types.SimpleNamespace(stdout={'--version': " + repr(shown)
                      + ", 'doctor': 'aigent-hive 0.17.0'}[command[1]])\n" + MAC.VERSION_CHECK)
            with self.subTest(shown=shown):
                done = subprocess.run([sys.executable, "-X", "utf8", "-c", script, "hive", "0.17.0",
                                       "0.17.0-test.28"], capture_output=True, check=False)
                self.assertEqual(done.returncode, code, done.stderr)

    def test_rust_caches_are_saved_only_by_branch_pushes(self) -> None:
        caches = [step for job in self.workflow["jobs"].values() for step in job.get("steps", [])
                  if str(step.get("uses", "")).startswith("Swatinem/rust-cache@")]
        self.assertGreaterEqual(len(caches), 6)
        for step in caches:
            self.assertRegex(step["uses"], r"@[0-9a-f]{40}$")
            self.assertIn("github.event_name == 'push'", step["with"]["save-if"])
        self.assertNotIn("actions/cache@", (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
