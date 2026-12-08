# Token budget

Maintainer rule (2026-12-08): token conservation is the default for every plan and every execution
step in this repository. It binds orchestrators, subagents and side sessions; quote this file's
path in every delegation brief.

## Planning

- Land work serially: at most one delegated agent at a time, one PR each. Never run parallel PRs
  that edit the same plan, fact or current-state files.
- Keep one merge queue. Merge `develop` into, and run CI on, only the PR at its head; leave later
  PRs stale until their turn.
- Feature PRs leave `docs/plans/`, fact fingerprints and current-state files alone; one batch PR
  reconciles them before the next numbered test.
- Use direct tool calls for known targets; delegate only independent work that would otherwise
  flood this context.
- Each plan step names its checks and how their results are read (summary first, failures only).

## Execution

- A delegated agent opens its PR, reports once and stops: no CI monitors, watchers or resumed
  finished agents. Never re-wake a long transcript (over 100k tokens) for a status check; start a
  fresh narrow brief instead.
- CI waits: one background `gh pr checks <n> --watch` per PR that prints only non-passing checks.
  Rerun once for runner-capacity cancellations; otherwise fix.
- Stale or duplicate notifications get no tool calls. Report to the parent session only when a PR
  opens or merges or a decision is needed.
- Keep tool output small: filter with `grep`, `tail`, `--json -q`; read failing lines, not whole
  logs, diffs or files.
- Bulk results (update matrix, test suites): read the verdict summary; open only failing cells and
  grep their failing lines.
- When an orchestrating session's context grows long, hand off to a fresh session once in-flight
  PRs settle.
