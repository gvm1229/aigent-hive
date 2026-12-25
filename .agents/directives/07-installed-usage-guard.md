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
hive usage check --target <source-root> --host <active-host> --session-id <current-session-id> --process-id <current-process-id> --user-root <user-root> --output json
```

- No runnable `hive`/user root: skip preflight, continue, report. Create no root.
- Exit 0 (`hive.usage-allowed`, `-observation-warning`, `-disabled`, `-preflight-disabled`,
  `-session-bypassed`) only reports; it grants no dispatch or policy change. Exit 3
  `hive.usage-policy-changed`: rerun. Work the user asks for is never refused, also at 0% left;
  automatic starts follow `hive usage authorize` and the user's go-ahead
  ([details](../../harness/skills/usage-monitor/references/control.md)). No per-tool recheck
  (slot-fill reads aside).
- Observed provider exhaustion, unless the user says to go on: no more tools (checkpoints,
  knowledge, lint, Git, cleanup, handoff); short notice only, until they do or a new request has
  fresh usage. Run checks alone; inspect before queuing work.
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
