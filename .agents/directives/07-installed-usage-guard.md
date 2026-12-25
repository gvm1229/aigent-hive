# 07. Installed Usage Guard

Use installed Hive policy; no source-local sensor, threshold, watcher or halt fork.

## Scope and preflight

- Authenticated projects: maximum global/project threshold. `hive-source.json`: global policy,
  explicit host, digest-keyed runtime in authenticated user root. Other folders: the user-wide
  policy, user-root runtime only, no files in the folder.
- Apply explicit controls first; source thresholds use `hive usage threshold --user-root`.
- Bind the exact current host session/process once before edits, delegation or automatic
  dispatch/loops (not simple questions or read-only audits). Never invent, reuse, persist or
  transfer a binding (`<user-root>` = home dir, never `~/.hive`):

```text
hive usage enforce --target <source-root> --host <active-host> --session-id <current-session-id> --process-id <current-process-id> --user-root <user-root> --output json
```

- No runnable `hive`/user root: skip preflight, continue, report. Create no root.
- Exit 3, limited or reset blocks dispatch; unknown blocks only automatic dispatch (direct work
  warns, goes on). Allow exact controls, consented fallback, same-binding threshold recheck or fresh
  enforcement for new requests. Require fresh `hive.usage-allowed`, or exit-0 v2
  (`policy_schema_version=2`, `policy_evaluated=true`) with `hive.usage-disabled`,
  `hive.usage-preflight-disabled` or `hive.usage-observation-warning`. Evaluation grants no dispatch
  or policy-change authority; retain v1 safeguards. No per-tool recheck (slot-fill reads aside)
  or session bypass.
- Observed provider exhaustion: no more tools (checkpoints, knowledge, lint, Git, cleanup,
  handoff). Keep receipt; short halt notice only. New requests need fresh allowed usage.
  Run checks alone; inspect before queuing work.
- New sessions inherit installed policy, not prior opt-outs. Markers and exact binding govern.

## Controls and interruption

- `hard-cap` threshold: explicit global intent, integer 0–99 and installed support. Session disable needs
  explicit current-session intent plus `--confirm-session-disable`. Continue/resume, urgency or
  goals grant no bypass.
- Native sensor first; CodexBar needs separate failure-fallback consent. No credentials,
  provider calls, CLI reinstall or OMX/OMC.
- Dated approvals: `docs/decisions/usage-guard-approvals.md`. Synthetic data: debug fixtures
  only; keep failures, opt-in, 60s gap; no drain.
- No resume lock or acknowledgement. Stop runs present at detection once; never block or reinterrupt
  user-resumed work for that event. Official-logo notice: cause/status and close only.
  Keep cadence, deduplication, fresh sensing, thresholds and zero-quota checks.
- No app termination, unsupported-version fallback, ad-hoc watcher or other host-process signal.
