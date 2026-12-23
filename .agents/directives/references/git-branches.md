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
- Never commit ordinary work to `main`. Every branch merges to `develop` first; every `main`
  pull request has `develop` as its head; never propose an exception, which bypasses the rule.
- Delete merged local and remote task branches so only `main` and `develop` remain.
- Stable authority approves only the final `develop → main` integration.
- No named, purpose, or snapshot branches beyond task branches.
- Create another branch only when the user explicitly authorizes that exception for a specific task.
- A task or authorized branch name starts with its narrowest truthful work class: `feature/`,
  `fix/`, `release/`, `docs/`, `test/`, `refactor/` or `build/`. Never `chore/` (too vague;
  maintainer, 2026-12-18), `stack/`, or an agent, model, assistant or person name (`claude/`).
- Use `scripts/branch-name.py` for authorized branch creation and rename
  ([guide](../../../docs/guides/branching-rules.md)).
