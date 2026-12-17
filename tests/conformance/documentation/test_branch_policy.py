"""Exercise source branch policy at real Git reference and push boundaries."""

import contextlib
import importlib.util
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts/branch-policy.py"
SPEC = importlib.util.spec_from_file_location("branch_policy", SCRIPT)
POLICY = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(POLICY)


class BranchPolicyTest(unittest.TestCase):
    def setUp(self):
        parent = ROOT / "tests/work/branch-policy"
        parent.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name)
        self.git("init", "--template=", "-b", "main")
        self.git("config", "user.name", "Hojin Jeong")
        self.git("config", "user.email", "hojini1229@gmail.com")
        self.git("commit", "--allow-empty", "-m", "fixture")

    def git(self, *args, success=True):
        result = subprocess.run(["git", "-C", str(self.repo), *args],
                                capture_output=True, text=True, timeout=30)
        if success:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout)
        return result

    def install(self):
        POLICY.install_hooks(self.repo, True)

    def refs(self):
        return self.git("for-each-ref", "--format=%(refname):%(objectname)", "refs/heads").stdout

    def test_commit_check_rejects_ai_identity_coauthor_and_session_link(self):
        human = POLICY.REQUIRED_IDENTITY
        self.assertEqual(POLICY.commit_violations(human, human, "fix: one\n"), [])
        self.assertEqual(
            POLICY.commit_violations(human, human, "docs: Claude host evidence\n"), []
        )
        for coauthor in ("Jane Doe <jane@example.invalid>", "Jane Doe <jane@startup.ai>",
                         "Kim <kim@naver.ai>", "Lee <lee@openai.com>"):
            self.assertEqual(
                POLICY.commit_violations(human, human, f"x\n\nCo-Authored-By: {coauthor}\n"),
                [],
                coauthor,
            )
        for author, message in (
            ("Claude <noreply@anthropic.com>", "x\n"),
            (human, "x\n\nCo-Authored-By: Claude Opus <noreply@anthropic.com>\n"),
            (human, "x\n\nCo-authored-by : Cursor <cursoragent@cursor.com>\n"),
            (human, "x\n\nClaude-Session: https://claude.ai/code/session_01X\n"),
            (human, "x\n\nSigned-off-by: Claude <noreply@anthropic.com>\n"),
            (human, "x\n\nGenerated with [Claude Code](https://claude.com/claude-code)\n"),
            (human, "x\n\nCo-authored-by: dependabot[bot] <support@github.com>\n"),
        ):
            self.assertTrue(POLICY.commit_violations(author, human, message), message)
        self.git("commit", "--allow-empty", "-m", "fix: human")
        self.assertEqual(POLICY.check_commits(["HEAD~1..HEAD"], self.repo), 1)
        self.git("commit", "--allow-empty", "-m", "fix: ai\n\nClaude-Session: https://claude.ai/code/session_01X")
        with self.assertRaises(POLICY.PolicyError):
            POLICY.check_commits(["HEAD~1..HEAD"], self.repo)

    def test_commit_identity_must_be_required_maintainer(self):
        required = POLICY.REQUIRED_IDENTITY
        self.assertEqual(POLICY.commit_violations(required, required, "fix: one\n"), [])
        for author, committer in (
            ("Jane Doe <jane@example.invalid>", required),
            (required, "Jane Doe <jane@example.invalid>"),
            ("Hojin (Tom) Jeong <hojini1229@gmail.com>", required),
            ("Hojin Jeong <31644837+gvm1229@users.noreply.github.com>", required),
            ("Hojin Jeong <HOJINI1229@gmail.com>", required),
            ("Claude <noreply@anthropic.com>", "Claude <noreply@anthropic.com>"),
        ):
            self.assertTrue(POLICY.commit_violations(author, committer, "x\n"), (author, committer))
        web = POLICY.GITHUB_WEB_COMMITTER
        for author in (required, "Hojin (Tom) Jeong <hojini1229@gmail.com>"):
            self.assertEqual(POLICY.commit_violations(author, web, "Merge pull request\n"), [], author)
        for author in ("Jane Doe <jane@example.invalid>",
                       "Hojin (Tom) Jeong <31644837+gvm1229@users.noreply.github.com>"):
            self.assertTrue(POLICY.commit_violations(author, web, "x\n"), author)
        self.assertTrue(POLICY.commit_violations(required, "GitHub <noreply@github.com.evil>", "x\n"))
        self.git("-c", "user.name=Branch policy fixture", "-c", "user.email=fixture@example.invalid",
                 "commit", "--allow-empty", "-m", "fix: other author")
        with self.assertRaisesRegex(POLICY.PolicyError, "author must be"):
            POLICY.check_commits(["HEAD~1..HEAD"], self.repo)

    def test_all_allowed_classes_and_nested_names(self):
        for name in (*POLICY.DEFAULTS, *(f"{kind}/topic" for kind in POLICY.CLASSES), "feature/a/b"):
            with self.subTest(name=name):
                POLICY.validate(name, self.repo)

    def test_prohibited_prefixes_and_invalid_git_syntax(self):
        for name in ("codex/refactor-x", "claude/fix-x", "person/task", "staging",
                     "main/topic", "refactor/", "fix/a..b", "fix/a b", "fix/a.lock", "@{-1}", "Fix/a", "fix/x\n"):
            with self.subTest(name=name), self.assertRaises(POLICY.PolicyError):
                POLICY.validate(name, self.repo)

    def test_creation_wrapper_rejects_before_mutation(self):
        before = self.refs()
        result = subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo),
                                 "create", "codex/no"], capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(before, self.refs())
        self.assertEqual(POLICY.main(["--repo", str(self.repo), "create", "refactor/yes"]), 0)

    def test_reference_hook_rejects_direct_git_creation_paths(self):
        self.install()
        for command in (("branch", "codex/branch"), ("switch", "-c", "codex/switch"),
                        ("checkout", "-b", "codex/checkout"),
                        ("update-ref", "refs/heads/codex/update", "HEAD")):
            with self.subTest(command=command):
                before = self.refs()
                self.git(*command, success=False)
                self.assertEqual(before, self.refs())
        self.git("branch", "fix/allowed")

    def test_rename_helper_preserves_commit_and_rejects_invalid_destination(self):
        self.git("branch", "codex/legacy")
        self.install()
        sha = self.git("rev-parse", "codex/legacy").stdout
        self.git("branch", "-m", "codex/legacy", "refactor/legacy")
        self.assertEqual(sha, self.git("rev-parse", "refactor/legacy").stdout)
        before = self.refs()
        self.assertEqual(POLICY.main(["--repo", str(self.repo), "rename", "refactor/legacy", "codex/again"]), 1)
        self.assertEqual(before, self.refs())
        self.assertEqual(POLICY.main(["--repo", str(self.repo), "rename", "refactor/legacy", "fix/renamed"]), 0)
        self.assertEqual(sha, self.git("rev-parse", "fix/renamed").stdout)

    def test_native_rename_bypass_cannot_commit_or_push(self):
        self.git("switch", "-c", "fix/before")
        self.install()
        result = subprocess.run(["git", "-C", str(self.repo), "branch", "-m", "codex/bypass"],
                                capture_output=True, text=True)
        # Git 2.45 files-backend rename bypasses reference-transaction. Future
        # versions may reject it earlier; both paths must prevent publication.
        if result.returncode:
            self.assertEqual(POLICY.current(self.repo), "fix/before")
            return
        sha = self.git("rev-parse", "HEAD").stdout
        self.git("commit", "--allow-empty", "-m", "rejected", success=False)
        self.assertEqual(sha, self.git("rev-parse", "HEAD").stdout)
        remote = self.repo / "remote.git"
        self.git("init", "--template=", "--bare", str(remote))
        self.git("push", str(remote), "codex/bypass:refs/heads/fix/destination", success=False)

    def test_existing_invalid_branch_updates_rejected_and_deletion_allowed(self):
        self.git("switch", "-c", "codex/old")
        sha = self.git("rev-parse", "HEAD").stdout
        self.install()
        self.git("commit", "--allow-empty", "-m", "must reject", success=False)
        self.assertEqual(sha, self.git("rev-parse", "HEAD").stdout)
        self.git("switch", "main")
        self.git("branch", "-d", "codex/old")

    def test_pack_refs_and_gc_keep_existing_invalid_branch(self):
        # Desktop hosts create claude/<name> worktree branches outside the
        # helper; pack-refs replays them unchanged and must not be aborted.
        self.git("branch", "claude/busy-host")
        sha = self.git("rev-parse", "claude/busy-host").stdout.strip()
        zero = "0" * len(sha)
        # Git 2.45 pack-refs sends "<zero> <current> <ref>" for each loose ref.
        POLICY.validate_transaction(f"{zero} {sha} refs/heads/claude/busy-host\n",
                                    "prepared", self.repo)
        with self.assertRaises(POLICY.PolicyError):
            POLICY.validate_transaction(f"{zero} {sha} refs/heads/claude/absent\n",
                                        "prepared", self.repo)
        self.install()
        before = self.refs()
        self.git("pack-refs", "--all")
        self.assertEqual(before, self.refs())
        self.assertFalse((self.repo / ".git/refs/heads/claude/busy-host").exists())
        self.assertIn("refs/heads/claude/busy-host",
                      (self.repo / ".git/packed-refs").read_text(encoding="utf-8"))
        self.git("gc", "--quiet")
        self.assertEqual(before, self.refs())

    def test_existing_invalid_branch_still_cannot_be_created_or_moved(self):
        self.git("branch", "claude/existing")
        old = self.git("rev-parse", "HEAD").stdout.strip()
        self.install()
        self.git("commit", "--allow-empty", "-m", "advance main")
        new = self.git("rev-parse", "HEAD").stdout.strip()
        before = self.refs()
        for command in (("branch", "claude/new"),
                        ("update-ref", "refs/heads/claude/new", new),
                        # A forged unchanged line for a missing ref fails Git's own
                        # old-value check before the hook sees a prepared state.
                        ("update-ref", "refs/heads/claude/forged", new, new),
                        ("branch", "-f", "claude/existing", "main"),
                        ("update-ref", "refs/heads/claude/existing", new, old)):
            with self.subTest(command=command):
                self.git(*command, success=False)
                self.assertEqual(before, self.refs())
        self.git("update-ref", "refs/heads/claude/existing", old, old)
        self.assertEqual(before, self.refs())

    def test_transaction_skips_only_unchanged_lines(self):
        old, new, zero = "1" * 40, "2" * 40, "0" * 40
        POLICY.validate_transaction(f"{old} {old} refs/heads/claude/kept\n", "prepared", self.repo)
        POLICY.validate_transaction(f"{old} {zero} refs/heads/claude/deleted\n", "prepared", self.repo)
        for line in (f"{zero} {new} refs/heads/claude/created",
                     f"{old} {new} refs/heads/claude/moved"):
            with self.subTest(line=line), self.assertRaises(POLICY.PolicyError):
                POLICY.validate_transaction(f"{old} {old} refs/heads/fix/ok\n{line}\n",
                                            "prepared", self.repo)

    def test_tags_and_remote_tracking_refs_not_misclassified(self):
        self.install()
        self.git("tag", "codex/historical")
        self.git("update-ref", "refs/remotes/origin/codex/foreign", "HEAD")
        self.git("commit", "--allow-empty", "-m", "valid main update")

    def test_real_push_checks_destination_and_supports_valid_push(self):
        self.install()
        remote = self.repo / "remote.git"
        self.git("init", "--template=", "--bare", str(remote))
        self.git("push", str(remote), "HEAD:refs/heads/codex/rejected", success=False)
        result = subprocess.run(["git", "--git-dir", str(remote), "for-each-ref", "refs/heads"],
                                capture_output=True, text=True, check=True)
        self.assertEqual(result.stdout, "")
        self.git("push", str(remote), "HEAD:refs/heads/fix/accepted")

    def test_installer_preview_idempotence_and_foreign_hook_preservation(self):
        hooks = self.repo / ".git/hooks"
        hooks.mkdir(exist_ok=True)
        self.assertEqual(len(POLICY.install_hooks(self.repo, False)), 4)
        self.assertFalse((hooks / "reference-transaction").exists())
        (hooks / "pre-push").write_text("foreign hook\n")
        with self.assertRaises(POLICY.PolicyError):
            self.install()
        self.assertFalse((hooks / "reference-transaction").exists())
        self.assertEqual((hooks / "pre-push").read_text(), "foreign hook\n")
        (hooks / "pre-push").unlink()
        self.install()
        self.assertEqual(POLICY.install_hooks(self.repo, True), [])

    def test_installer_refuses_custom_hook_configuration(self):
        self.git("config", "core.hooksPath", "owned-by-user")
        with self.assertRaises(POLICY.PolicyError):
            self.install()
        self.assertFalse((self.repo / "owned-by-user").exists())

    def test_installed_hooks_survive_source_file_disappearing(self):
        copied = self.repo / "policy.py"
        copied.write_bytes(SCRIPT.read_bytes())
        result = subprocess.run([sys.executable, str(copied), "install-hooks", "--apply"],
                                cwd=self.repo, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        copied.unlink()
        self.git("branch", "codex/no-source", success=False)
        self.git("switch", "-c", "fix/no-source")
        self.git("commit", "--allow-empty", "-m", "snapshot still works")

    def test_exact_legacy_hook_migration_and_changed_snapshot_refusal(self):
        hooks = self.repo / ".git/hooks"
        hooks.mkdir(exist_ok=True)
        legacy = hooks / "reference-transaction"
        legacy.write_bytes(POLICY.hook_bytes("reference-transaction"))
        legacy.chmod(0o755)
        self.install()
        snapshot = hooks / "hive-branch-policy.py"
        self.assertEqual(snapshot.read_bytes(), SCRIPT.read_bytes())
        self.assertIn(b"hive-branch-policy.py", legacy.read_bytes())
        snapshot.write_bytes(b"foreign change\n")
        with self.assertRaises(POLICY.PolicyError):
            self.install()
        self.assertEqual(snapshot.read_bytes(), b"foreign change\n")

    def test_invalid_hook_input_and_ignored_completion_state(self):
        for function, args in ((POLICY.validate_push, ("bad", self.repo)),
                               (POLICY.validate_transaction, ("bad", "prepared", self.repo))):
            with self.assertRaises(POLICY.PolicyError):
                function(*args)
        POLICY.validate_transaction("bad", "committed", self.repo)
        # Feed the hook input explicitly: the test must not read the runner's own stdin, which
        # pytest replaces with a reader that raises and a terminal would block on.
        for state, expected in (("preparing", 0), ("prepared", 1)):
            with mock.patch.object(POLICY.sys, "stdin", io.StringIO("bad\n")), \
                    contextlib.redirect_stderr(io.StringIO()) as stderr:
                self.assertEqual(
                    POLICY.main(["--repo", str(self.repo), "reference-transaction", state]), expected)
            if expected:
                self.assertIn("malformed reference-transaction input", stderr.getvalue())
        POLICY.validate_push("(delete) " + "0" * 40 + " refs/heads/codex/old " + "a" * 40, self.repo)

    def test_main_pr_requires_same_repository_develop(self):
        POLICY.validate_pr("develop", "main", "a/b", "a/b", self.repo)
        POLICY.validate_pr("fix/x", "develop", "fork/b", "a/b", self.repo)
        for head, owner in (("fix/x", "a/b"), ("develop", "fork/b")):
            with self.assertRaises(POLICY.PolicyError):
                POLICY.validate_pr(head, "main", owner, "a/b", self.repo)
        with self.assertRaises(POLICY.PolicyError):
            POLICY.validate_pr("develop", "main", "", "", self.repo)

    def test_detached_head_needs_explicit_ref(self):
        self.git("checkout", "--detach")
        with self.assertRaises(POLICY.PolicyError):
            POLICY.current(self.repo)
        POLICY.validate("release/test", self.repo)

    def test_generated_server_policy_has_no_drift(self):
        self.assertEqual(POLICY.RULESET_PATH.read_text(encoding="utf-8"), POLICY.ruleset_text())
        self.assertEqual(POLICY.ruleset()["bypass_actors"], [])
        workflow = (ROOT / ".github/workflows/branch-policy.yml").read_text()
        self.assertIn("branches: ['**']", workflow)
        self.assertIn("github.head_ref", workflow)
        self.assertIn('pr --head "$HEAD_BRANCH"', workflow)
        self.assertNotIn("pull_request_target:", workflow)


if __name__ == "__main__":
    unittest.main()
