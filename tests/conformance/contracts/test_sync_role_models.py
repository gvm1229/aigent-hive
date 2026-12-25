"""Unit and contract tests for the model table, scripts/sync-role-models.py and role-models-sync.yml."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest import mock
import urllib.error

import yaml


ROOT = Path(__file__).resolve().parents[3]
SCRIPT_PATH = ROOT / "scripts" / "sync-role-models.py"
WORKFLOW_DIR = ROOT / ".github" / "workflows"
SYNC_WORKFLOW_PATH = WORKFLOW_DIR / "role-models-sync.yml"
# The publish workflow joins this contract once it exists (OV170-155).
PIPE_CONTRACT_WORKFLOWS = ("role-models-sync.yml", "model-table-publish.yml")
DEFAULTS_PATH = ROOT / "harness" / "roles" / "defaults.toml"
TABLE_PATH = ROOT / "harness" / "roles" / "model-tiers.toml"
TABLE_REPO_PATH = "harness/roles/model-tiers.toml"

SPEC = importlib.util.spec_from_file_location("sync_role_models", SCRIPT_PATH)
SYNC = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
sys.modules["sync_role_models"] = SYNC
SPEC.loader.exec_module(SYNC)


def load_table() -> dict:
    return tomllib.loads(TABLE_PATH.read_text(encoding="utf-8"))


def load_defaults() -> dict:
    return tomllib.loads(DEFAULTS_PATH.read_text(encoding="utf-8"))


def table_models(table: dict, provider: str) -> list[str]:
    return [entry["model"] for entry in table["hosts"][provider]["models"]]


def tier_model(table: dict, provider: str, tier: int) -> str:
    return next(m["model"] for m in table["hosts"][provider]["models"] if m["tier"] == tier)


def bump(model: str) -> str:
    """The next minor version of a table model, written in its own separator style."""
    family, version = SYNC.parse_family(model)
    match = SYNC.FAMILY_RE.fullmatch(model)
    separator = next((c for c in match.group("ver") if c in ".-"), ".")
    major = version[0]
    minor = version[1] + 1 if len(version) > 1 else 1
    # Skip the prohibited GPT-6.2 family: the sync never moves a model to it.
    while SYNC.is_prohibited_model(f"{family.prefix}{major}{separator}{minor}{family.suffix}"):
        minor += 1
    return f"{family.prefix}{major}{separator}{minor}{family.suffix}"


def page_for(table: dict, provider: str, replace: dict[str, str] | None = None) -> str:
    """Synthetic docs page naming every table model of the provider, with optional swaps."""
    ids = [(replace or {}).get(model, model) for model in table_models(table, provider)]
    return "<html><body><table>" + "".join(f"<tr><td><code>{i}</code></td></tr>" for i in ids) + "</table></body></html>"


class ModelTableTests(unittest.TestCase):
    def test_checked_in_table_is_valid_and_matches_defaults(self) -> None:
        table = load_table()
        SYNC.validate_table(table)
        SYNC.validate_defaults(load_defaults(), table)
        self.assertEqual(set(table["roles"]), {"orchestrator", "worker", "advisor"})
        self.assertEqual(set(table["difficulty"]), {"standard", "light", "trivial"})

    def test_check_mode_passes_without_fetch(self) -> None:
        with mock.patch.object(SYNC, "fetch_url", side_effect=AssertionError("no fetch in --check")):
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(SYNC.main(["--check"]), 0)

    def test_defaults_follow_table_roles_for_every_host(self) -> None:
        # Expected values come from the table, never from model names written in this test.
        table = load_table()
        defaults = load_defaults()
        for provider, host in table["hosts"].items():
            for role, spec in table["roles"].items():
                entry = defaults["providers"][provider]["roles"][role]
                expected = tier_model(table, provider, spec["tier"])
                if "id_template" in host:
                    expected = host["id_template"].format(model=expected, effort=spec["effort"])
                self.assertEqual(entry["model"], expected, f"{provider}.{role}")
                self.assertEqual(entry["effort"], spec["effort"], f"{provider}.{role}")

    def test_misaligned_defaults_are_rejected(self) -> None:
        table = load_table()
        defaults = load_defaults()
        provider = next(iter(table["hosts"]))
        role = next(iter(table["roles"]))
        other_tier = next(m for m in table["hosts"][provider]["models"] if m["tier"] != table["roles"][role]["tier"])
        defaults["providers"][provider]["roles"][role]["model"] = other_tier["model"]
        with self.assertRaisesRegex(ValueError, "tier"):
            SYNC.validate_defaults(defaults, table)
        defaults = load_defaults()
        defaults["providers"][provider]["roles"][role]["effort"] = "max"
        with self.assertRaises(ValueError):
            SYNC.validate_defaults(defaults, table)

    def test_table_rejects_non_data_fields_and_bad_values(self) -> None:
        cases = [
            lambda t: t.update(list_command="agy models"),
            lambda t: next(iter(t["hosts"].values())).update(list_command="agy models"),
            lambda t: next(iter(t["hosts"].values()))["models"][0].update(script="x"),
            lambda t: next(iter(t["hosts"].values())).update(sources=["http://insecure.example/x"]),
            lambda t: next(iter(t["roles"].values())).update(tier=5),
            lambda t: t.update(expires=t["published"]),
            lambda t: next(iter(t["hosts"].values()))["models"].append(dict(next(iter(t["hosts"].values()))["models"][0])),
        ]
        for mutate in cases:
            table = load_table()
            mutate(table)
            with self.assertRaises(ValueError):
                SYNC.validate_table(table)

    def test_prohibited_gpt_6_2_family_is_rejected(self) -> None:
        for model in ["gpt-6.2", "gpt-6.2-sol", "gpt-6.2-astra", "GPT-6.2-Sol", "gpt-6.2-future-mini"]:
            self.assertTrue(SYNC.is_prohibited_model(model), model)
        for model in ["gpt-6.1-sol", "gpt-6-sol", "gpt-6.3-astra", "gpt-6.20-sol", "gpt-6.12-sol", "gpt-5.2-sol"]:
            self.assertFalse(SYNC.is_prohibited_model(model), model)
        for model in table_models(load_table(), "codex"):
            self.assertFalse(SYNC.is_prohibited_model(model), model)
        table = load_table()
        table["hosts"]["codex"]["models"][-1]["model"] = "gpt-6.2-sol"
        with self.assertRaisesRegex(ValueError, "prohibited GPT-6.2"):
            SYNC.validate_table(table)
        table = load_table()
        defaults = load_defaults()
        defaults["providers"]["codex"]["roles"]["worker"]["model"] = "gpt-6.2-sol"
        with self.assertRaisesRegex(ValueError, "prohibited GPT-6.2"):
            SYNC.validate_defaults(defaults, table)

    def test_table_is_not_embedded_or_projected(self) -> None:
        offenders: list[str] = []
        for path in (ROOT / "crates").rglob("*.rs"):
            text = path.read_text(encoding="utf-8")
            for match in re.finditer(r"include_(?:str|bytes)!\(\s*\"([^\"]+)\"", text):
                if match.group(1).endswith("model-tiers.toml"):
                    offenders.append(f"{path.relative_to(ROOT)} embeds {match.group(1)}")
        for path in [
            ROOT / "scripts" / "package-npm.mjs",
            ROOT / "scripts" / "extract-release-bundle.py",
            ROOT / "scripts" / "prepare-release-integrity.py",
            ROOT / "tests" / "conformance" / "support" / "harness.py",
            ROOT / "crates" / "hive-core" / "src" / "lib.rs",
        ]:
            if "model-tiers" in path.read_text(encoding="utf-8"):
                offenders.append(f"{path.relative_to(ROOT)} names the model table")
        for skills_root in (".agents/skills", ".claude/skills", "packaging"):
            base = ROOT / skills_root
            if base.exists():
                offenders.extend(str(p.relative_to(ROOT)) for p in base.rglob("model-tiers*"))
        self.assertEqual(offenders, [])

    def test_no_provider_model_is_blocked_by_a_fixed_rule(self) -> None:
        source = SCRIPT_PATH.read_text(encoding="utf-8")
        self.assertNotIn("FORBIDDEN_FRAGMENTS", source)
        table = load_table()
        for provider in table["hosts"]:
            for model in table_models(table, provider):
                self.assertTrue(SYNC.is_exact_model_id(model, table), model)
                self.assertNotIn(model, source, "model names live only in model-tiers.toml")


class SyncScriptTests(unittest.TestCase):
    def setUp(self) -> None:
        self.table = load_table()
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.table_copy = self.tmp / "model-tiers.toml"
        self.defaults_copy = self.tmp / "defaults.toml"
        shutil.copyfile(TABLE_PATH, self.table_copy)
        shutil.copyfile(DEFAULTS_PATH, self.defaults_copy)
        self.before = (self.table_copy.read_bytes(), self.defaults_copy.read_bytes())

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def pages(self, replace: dict[str, str] | None = None) -> dict[str, str]:
        return {
            url: page_for(self.table, provider, replace)
            for provider, host in self.table["hosts"].items()
            for url in host["sources"]
        }

    def run_apply(self, fetch) -> tuple[int, dict]:
        out = io.StringIO()
        with mock.patch.object(SYNC, "fetch_url", side_effect=fetch):
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
                rc = SYNC.main(
                    [
                        "--apply",
                        "--table",
                        str(self.table_copy),
                        "--defaults",
                        str(self.defaults_copy),
                        "--pr-body",
                        str(self.tmp / "body.md"),
                    ]
                )
        return rc, json.loads(out.getvalue())

    def assert_failed_unchanged(self, rc: int, report: dict) -> None:
        self.assertNotEqual(rc, 0, report)
        self.assertTrue(report["errors"] or report.get("failure"), report)
        self.assertEqual((self.table_copy.read_bytes(), self.defaults_copy.read_bytes()), self.before)
        self.assertFalse((self.tmp / "body.md").exists())

    def test_connection_failure_exits_non_zero_and_changes_nothing(self) -> None:
        def fetch(url: str, timeout: float = 0) -> str:
            raise urllib.error.URLError("connection refused")

        self.assert_failed_unchanged(*self.run_apply(fetch))

    def test_response_without_model_ids_exits_non_zero_and_changes_nothing(self) -> None:
        def fetch(url: str, timeout: float = 0) -> str:
            return "<html><body>Models page moved.</body></html>"

        rc, report = self.run_apply(fetch)
        self.assert_failed_unchanged(rc, report)
        self.assertIn("no model IDs", json.dumps(report["errors"]))

    def test_one_provider_failure_exits_non_zero_even_with_updates_elsewhere(self) -> None:
        providers = list(self.table["hosts"])
        failing, updating = providers[0], providers[1]
        old = table_models(self.table, updating)[0]
        pages = self.pages({old: bump(old)})
        failing_urls = set(self.table["hosts"][failing]["sources"])

        def fetch(url: str, timeout: float = 0) -> str:
            if url in failing_urls:
                raise urllib.error.HTTPError(url, 503, "unavailable", None, None)
            return pages[url]

        rc, report = self.run_apply(fetch)
        self.assert_failed_unchanged(rc, report)
        self.assertIn(failing, report["errors"])

    def test_missing_table_family_exits_non_zero(self) -> None:
        provider = next(iter(self.table["hosts"]))
        dropped = table_models(self.table, provider)[-1]
        pages = self.pages()
        for url in self.table["hosts"][provider]["sources"]:
            pages[url] = pages[url].replace(f"<code>{dropped}</code>", "")

        rc, report = self.run_apply(lambda url, timeout=0: pages[url])
        self.assert_failed_unchanged(rc, report)
        self.assertIn(dropped, report["errors"][provider])

    def test_success_with_same_models_changes_nothing(self) -> None:
        pages = self.pages()
        rc, report = self.run_apply(lambda url, timeout=0: pages[url])
        self.assertEqual(rc, 0, report)
        self.assertFalse(report["changed"])
        self.assertEqual((self.table_copy.read_bytes(), self.defaults_copy.read_bytes()), self.before)

    def test_success_with_newer_versions_rewrites_copies(self) -> None:
        # Bump every role's tier model so the defaults copy must change for every host.
        replace: dict[str, str] = {}
        for provider in self.table["hosts"]:
            for spec in self.table["roles"].values():
                model = tier_model(self.table, provider, spec["tier"])
                replace[model] = bump(model)
        pages = self.pages(replace)
        rc, report = self.run_apply(lambda url, timeout=0: pages[url])
        self.assertEqual(rc, 0, report)
        self.assertTrue(report["applied"])
        self.assertNotEqual(self.table_copy.read_bytes(), self.before[0])
        self.assertNotEqual(self.defaults_copy.read_bytes(), self.before[1])
        new_table = tomllib.loads(self.table_copy.read_text(encoding="utf-8"))
        new_defaults = tomllib.loads(self.defaults_copy.read_text(encoding="utf-8"))
        SYNC.validate_defaults(new_defaults, new_table)
        for old, new in replace.items():
            self.assertIn(new, json.dumps(new_table))
            self.assertNotIn(f'"{old}"', json.dumps(new_table))
        body = (self.tmp / "body.md").read_text(encoding="utf-8")
        for new in replace.values():
            self.assertIn(new, body)
        # Only model and name lines and the three release fields change; every other line stays.
        old_lines = self.before[0].decode("utf-8").splitlines()
        new_lines = self.table_copy.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(old_lines), len(new_lines))
        for old_line, new_line in zip(old_lines, new_lines):
            if old_line != new_line:
                self.assertRegex(old_line, r"^(model|name|serial|published|expires) = ")
        old_table = tomllib.loads(self.before[0].decode("utf-8"))
        self.assertEqual(new_table["serial"], old_table["serial"] + 1)
        lifetime = SYNC._date(new_table["expires"], "e") - SYNC._date(new_table["published"], "p")
        self.assertEqual(lifetime.days, SYNC.TABLE_LIFETIME_DAYS)

    def test_prohibited_gpt_6_2_family_is_never_picked(self) -> None:
        # Official pages list 6.2 as the newest Sol and Astra; the table keeps its versions.
        pages = self.pages()
        for url in self.table["hosts"]["codex"]["sources"]:
            pages[url] += "<code>gpt-6.2-sol</code><code>gpt-6.2-astra</code><code>gpt-6.2-new</code>"
        observed = {"codex": SYNC.extract_model_ids(self.table["hosts"]["codex"], pages[url])}
        self.assertIn("gpt-6.2-sol", observed["codex"])
        self.assertEqual(SYNC.plan_updates(self.table, observed), [])
        rc, report = self.run_apply(lambda url, timeout=0: pages[url])
        self.assertEqual(rc, 0, report)
        self.assertFalse(report["changed"])
        self.assertEqual((self.table_copy.read_bytes(), self.defaults_copy.read_bytes()), self.before)
        # A later allowed version beside 6.2 is still picked.
        sol = next(m for m in table_models(self.table, "codex") if m.endswith("-sol"))
        observed["codex"].append(bump(sol))
        changes = SYNC.plan_updates(self.table, observed)
        self.assertEqual([(c.old_model, c.new_model) for c in changes], [(sol, bump(sol))])
        self.assertFalse(SYNC.is_prohibited_model(bump(sol)))

    def test_html_slugs_do_not_read_as_versions(self) -> None:
        provider = next(p for p, h in self.table["hosts"].items() if SYNC.host_separator(h) == ".")
        host = self.table["hosts"][provider]
        model = next(m for m in table_models(self.table, provider) if "." in m)
        slug = model.replace(".", "")
        page = page_for(self.table, provider) + f'<div id="{slug}"></div><a href="/x/{slug}">x</a>'
        self.assertNotIn(slug, SYNC.extract_model_ids(host, page))
        self.assertEqual(SYNC.plan_updates(self.table, {provider: SYNC.extract_model_ids(host, page)}), [])

    def test_snapshot_mode_also_fails_on_bad_response(self) -> None:
        snapshot = self.tmp / "snapshot.json"
        snapshot.write_text(json.dumps({p: [] for p in self.table["hosts"]}), encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            rc = SYNC.main(
                ["--apply", "--table", str(self.table_copy), "--defaults", str(self.defaults_copy), "--snapshot", str(snapshot)]
            )
        self.assertNotEqual(rc, 0)
        self.assertEqual((self.table_copy.read_bytes(), self.defaults_copy.read_bytes()), self.before)

    def test_cli_exit_code_reaches_the_shell(self) -> None:
        bad_table = self.tmp / "bad.toml"
        bad_table.write_text("schema_version = 2\n", encoding="utf-8")
        result = subprocess.run(
            [sys.executable, str(SCRIPT_PATH), "--check", "--table", str(bad_table), "--defaults", str(self.defaults_copy)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)


def _steps(workflow: dict):
    for job_name, job in (workflow.get("jobs") or {}).items():
        for index, step in enumerate(job.get("steps") or []):
            yield job_name, index, job, step


def _pipes_to_command(script: str) -> bool:
    """True when a run script feeds one command's output into another with `|` (not `||`)."""
    for line in script.splitlines():
        code = re.sub(r"'[^']*'|\"[^\"]*\"", "''", line.split("#", 1)[0])
        if re.search(r"(?<!\|)\|(?![|&])", code):
            return True
    return False


class WorkflowContractTests(unittest.TestCase):
    def test_every_piped_step_runs_with_pipefail(self) -> None:
        checked = 0
        for name in PIPE_CONTRACT_WORKFLOWS:
            path = WORKFLOW_DIR / name
            if not path.exists():
                continue
            workflow = yaml.safe_load(path.read_text(encoding="utf-8"))
            default_shell = ((workflow.get("defaults") or {}).get("run") or {}).get("shell")
            for job_name, index, job, step in _steps(workflow):
                if "run" not in step or not _pipes_to_command(step["run"]):
                    continue
                checked += 1
                job_shell = ((job.get("defaults") or {}).get("run") or {}).get("shell")
                shell = step.get("shell", job_shell or default_shell)
                self.assertEqual(shell, "bash", f"{name} {job_name} step {index} pipes without `shell: bash`")
        self.assertGreater(checked, 0, "the sync workflow's tee step must be checked")

    def test_pipe_detector(self) -> None:
        self.assertTrue(_pipes_to_command("python x.py | tee out.json"))
        self.assertFalse(_pipes_to_command("a || b"))
        self.assertFalse(_pipes_to_command("echo 'a | b'"))

    def test_pipefail_bash_fails_a_failing_pipe(self) -> None:
        bash = shutil.which("bash")
        if bash is None:
            self.skipTest("bash not found; pipefail check not run on this machine")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.txt"
            script = f'python -c "import sys; print(1); sys.exit(3)" | tee "{out.as_posix()}"'
            strict = subprocess.run([bash, "--noprofile", "--norc", "-eo", "pipefail", "-c", script], capture_output=True, check=False)
            loose = subprocess.run([bash, "--noprofile", "--norc", "-e", "-c", script], capture_output=True, check=False)
        self.assertNotEqual(strict.returncode, 0)
        self.assertEqual(loose.returncode, 0, "without pipefail tee hides the failure")

    def test_workflow_targets_develop_weekly_without_auto_merge_or_main_push(self) -> None:
        text = SYNC_WORKFLOW_PATH.read_text(encoding="utf-8")
        workflow = yaml.safe_load(text)
        triggers = workflow.get("on", workflow.get(True, {}))
        self.assertIn("schedule", triggers)
        self.assertIn("workflow_dispatch", triggers)
        self.assertIn("ref: develop", text)
        self.assertIn("scripts/sync-notice.py changed --job role-models-sync", text)
        self.assertNotIn("gh pr create", text)
        self.assertNotIn("gh pr merge", text)
        self.assertNotIn("origin main", text)
        self.assertIn("scripts/sync-role-models.py", text)
        self.assertIn(TABLE_REPO_PATH, text)
        self.assertNotIn("continue-on-error", text)


if __name__ == "__main__":
    unittest.main()
