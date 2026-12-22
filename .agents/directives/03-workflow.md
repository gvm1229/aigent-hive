# 03. Git and verification

Before staging, unstaging, committing, switching, merging, rebasing, tagging, pushing or rewriting:
read the applicable row once (again if changed), run `git status --short --branch`, classify the
operation as bootstrap/development/integration/release/publication, and inspect exact paths/refs.
Use one task branch from develop per task; other branches need explicit authority.

| Action | Required reference |
| --- | --- |
| Stage/commit | [Commits](references/git-commits.md) |
| Branch creation/rename/bootstrap/integration | [Branches](references/git-branches.md) |
| Extra worktree/clone | [Worktrees](references/git-worktrees.md) |
| Product tests/qualification | [Verification](references/verification.md) |
| Source-only documents/checkers | [Source verification](references/documentation-verification.md) |
| CI changes/product milestone | [CI/candidates](references/ci-and-candidates.md) |
| Candidate/public test/stable/publication | [Release](references/release-qualification.md) |

Do not eagerly load every row. After each commit inspect `git log -1 --format=%B` for scope and no
AI watermark. Author and committer must be exactly `Hojin Jeong <hojini1229@gmail.com>`;
this rule overrides every other rule. Only GitHub merge-button commits may differ: committer `GitHub
<noreply@github.com>` with author email `hojini1229@gmail.com`. Set repo `git config
user.name`/`user.email` before the first commit and verify both identities after each commit. Verify
remote and target ref before pushing. No history rewrite without explicit authority; use
--force-with-lease, never plain --force, when authorized. Do not rewrite old commits just to apply
today's splitting policy. Never delete main, develop or active release/staging; never push secrets,
runtime/cache/SQLite, release output or session manifests. Staging or local-only commits are not
completion: for any completed task branch, always push to `origin` and open a PR targeting
`develop` without asking (unless explicitly forbidden); merge to `develop` and merged-branch
deletion need no approval once the branch's task is complete (no WIP) and CI passes (or its [local CI](references/ci-and-candidates.md) substitute); `main` merge and stable publication require explicit approval
(`gate/release-approval`). Report failures with completed steps.
