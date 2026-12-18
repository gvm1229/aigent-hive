# Git Branches

## Branch Strategy

Maintain two default long-lived branches:

- `main` — stable release baseline
- `develop` — integration and ordinary development (fast-forward push allowed)

Use `release/staging` only with explicit user approval and a release-plan need. Require PRs,
status checks, deletion protection, and non-fast-forward protection.

Bootstrap: initial commit on `main`, branch `develop`, push both.

After bootstrap:

- Do each task on a branch from `develop`; always push the completed task branch to `origin` and
  open a PR to `develop` without asking (unless explicitly forbidden); merge to `develop` without
  approval once its task is complete (no WIP) and no CI check fails ([workflow](development-workflow.md)).
- Do not commit ordinary work directly to `main`.
- Every branch merges to `develop` first; every `main` pull request has `develop` as its head.
- Delete merged local and remote task branches so only `main` and `develop` remain.
- Stable authority approves only the final `develop → main` integration.
- One recorded exception: on 2026-12-18 the maintainer approved cherry-picking only the
  `.claude/settings.json` attribution change to `main`. It is not a precedent. Before any
  `develop → main` merge, read the
  [exception record](../../../docs/decisions/main-attribution-cherry-pick-2026-12-18.md): resolve
  the expected `.claude/settings.json` add/add conflict by taking the whole `develop` file, and
  keep its `attribution` block.
- No named, purpose, or snapshot branches beyond task branches.
- Create another branch only when the user explicitly authorizes that exception for a specific task.
- A task or authorized branch name must start with its work class: `feature/`, `fix/`,
  `release/`, `docs/`, `test/`, `refactor/`, `build/`, or `chore/`. Do not prefix a branch with
  an agent, model, assistant, or person name. Use the narrowest truthful work class.
- Use `scripts/branch-policy.py` for authorized branch creation and rename; see the guide below.

[Branch operation guide](../../../docs/guides/branching-rules.md).
