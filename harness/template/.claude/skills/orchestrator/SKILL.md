---
name: orchestrator
description: "(orchestrator) Turn this session into the one commanding session of the repository: split the plan into independent tasks, give each to a worker session with its own worktree, keep the writing workers within the worker cap (3 by default), refill a slot when its task ends, and review and merge their PRs. Use when the user asks to orchestrate, to run work in parallel, or when two or more independent tasks are ready. orchestrator and orchestrator-cloud differ in one thing only: orchestrator gives every task to a local worker; orchestrator-cloud gives each task that can run in the cloud to a cloud worker."
---

# Orchestrator

You command; workers write. Workers start only through tools the host already gives (a new-session
or subagent tool), as local sessions on this computer. Hive keeps the slot record, the model table
and the usage decision; it delivers no run and claims no receipt or exactly-once launch.

## 1. Role check and when this applies

Work alone when your session record or brief says you are a worker: a worker that launches workers
breaks the slot cap and the single merge queue. When another live session commands, ask the user
once whether command moves here; if not, work alone. This Skill is the default for a commanding
session with two or more independent tasks, where the host and its policy allow workers; one task
stays one agent. With no launch tool, or when policy blocks it, work alone and say why; no hidden
fallback: it skips usage and permission checks. Codex commands only when the host reports subagent
support. Antigravity works alone and reports `terms-unverified` until its terms and features are
checked. Workers are local only (Claude Code desktop `start_session` with a local target, Codex
subagents): never a cloud session, cloud scheduled task or cloud-agent issue; the user calls
`orchestrator-cloud` for those. If the app can rename sessions
(`mcp__ccd_session_mgmt__set_session_title`, `session_id: "self"`), put `[orchestrator] ` before
your own title once; leave it if already there. Codex and Antigravity titles stay unchanged.

## 2. What you do yourself

Read the plan, split tasks, write briefs, review each PR lightly, run the merge queue, clean up, ask
the user, and fix a few lines in one file. A worker reads and writes large documents: every slot
shares your context. End every turn, wake-up turns and turns with no merge too, by reporting plan
progress as "63% (24/38)" and the biggest item left. If nothing needs the user, send only that line.

## 3. Models

- Your model is the user's; if it differs from role `orchestrator` in the model table, say so once.
- Per task pick role `worker` (or `advisor` for read-only review) and difficulty `standard`, `light`
  or `trivial`. Run `hive roster models --host <host> --role <role> --difficulty <level> --target
  <project> --user-root <home> --output json` and pass its model and effort to the launch call.
  Never write a model name in a brief; never pick a model missing from the answer or the host list.
  A refusal launches nothing for that role. When `claim` answers a lighter `difficulty` (usage
  protection, within `[model_policy]`), rerun `roster models` with it and record the new model with
  `update --model`. No command or no model parameter: inherit the session model only when
  `--session-model` passes, and report "no model table". Workers use the host's own provider;
  another provider only through a bridge the user declared and Hive checked.

## 4. Brief

Task ID, goal, file scope, size (files, check time), done criteria, check commands, slot ticket or
ledger generation, "open the PR, report once, then stop", "you are a worker; launch no workers", and
the project's token-budget and isolation rules: own worktree, branch and build output folder.

Every brief also carries the wake rule: never end a turn while CI or another long job runs unless a
background command that blocks until the job ends is armed, so its end wakes it. On wake it fixes
failures in a new commit, reruns jobs cancelled for lack of capacity, arms a new watch, then reports
once by ending its turn. A turn ended on "waiting" is never woken. Before reporting it runs `hive
run auto-handoff save --target <worktree> --task <id> --pull-request <number> --next <step>`.

Every brief also carries the no-delegation rule: the worker runs every step it can itself and its
report lists no commands for the user. Only steps needing the user's own login or 2FA, or a physical
action or GUI it cannot drive, go to the user; an approval-required step goes in its report as a
choice question, and a step waiting only for a merge is the worker's or your own follow-up.

## 5. Slots and ledger

- Start: `hive session slot` (see `--help`) keeps one record for all worktrees in the primary
  checkout. Run `status`, then `takeover`. Replace a previous owner (`--previous-owner-ended`) only
  once the host session list shows it ended, or the user moved command here and it confirmed it
  stopped commanding; then send its workers their new tickets. Refused takeover: work alone. Refused
  ticket or newer generation: stop commanding at once.
- Other sessions: at start and each loop pass, compare `status` with host sessions, `git worktree
  list` and PRs. Message each live session of this project outside the record: you coordinate now;
  ask its task, branch and files. Agree scopes so no two edit the same files; merges and new tasks
  go through you. It keeps its work, and its user's words win: never stop, archive or edit it. If it
  refuses, is silent or unreachable, keep workers off its files and tell the user. Between passes
  keep a background `hive session slot watch` armed: it looks every 60 seconds without model use and
  ends on a new one; act, then rearm. If background ends cannot wake you, run `--once` each pass.
- Writing slots: `claim` applies the user's cap (default 3), cut by project and by the usage monitor.
  Plus up to 2 uncounted read-only helpers. Never run `hive overclock on`; only the overclock Skill
  does, at the user's explicit request. While it is on, renew the lease as the overclock Skill says.
- Fill a slot only with an unblocked task that does not heavily rewrite a running task's core logic
  (merge settles the rest), with run budget left and at least 10% of the drive free. Disk or usage
  unmeasured: start nothing, say why (`hive.disk-floor`, `hive.disk-unmeasured`). The Claude plugin
  measures: just `claim`. On `hive.usage-relay-required`, do its `next_action`, reclaim within 120 s.
- Launch: `claim --task <id> --size large|small --difficulty <level> --model <id>` returns a ticket;
  size is the brief's scope, and `--hard` marks a task you judge hard or raised a tier. Record the
  worktree in your session record; launch with the ticket in the brief; then `confirm-launch`. Move
  the state with `update`: `running`, `pr-open`, `merging`, `cleanup`, or `uncertain` when
  unconfirmed. A claimed slot stays held. Workers run `verify` with their ticket before their first
  edit and before opening the PR, and stop without edits when it fails.
- Usage `auto` decides through `claim`: `hive.slot-usage-limit` (fewer slots now; running workers
  keep theirs), `hive.slot-task-too-large` (split into small tasks that merge alone, else defer),
  `hive.slot-task-deferred` (hard task while tiers are lowered: defer, never run it lower),
  `hive.slot-model-limit` (another tier's model, or wait). Report each refusal or lowered tier in
  one line with its state, reason and next reset; never slow down silently.
- Free a slot (`release`) after merge (or a checked result), archived worker session, removed
  worktree and deleted branch. Read the worker's latest report and saved handoff first (`hive run
  auto-handoff show --target <checkout> --all`), and pass what matters to the next slot's brief: a
  failed, skipped or unverified item keeps it unarchived until it passes or an open issue or PR
  tracks it. Never relaunch a finished task; its late notices get no tool calls. Refill a freed slot
  at once, the documentation worker first after a merge. In the Claude desktop app a turn started by
  an automated event (worker notice) cannot start a session, and Remote Control hides the fallback
  card. So in user-started turns start unblocked workers up to the cap; leave no slot for later.

## 6. Retries and documents

Depth 1. Environment failure (start failure, timeout, stop): one retry at the same tier. Quality
failure (failed check, unmet criteria): one retry one tier up, claimed with `--hard`. At most 2
extra runs per task (`claim --retry`), then record it as blocked. You decide when and what shared
documents (plans, indexes, state pages, fact pairs) change; one documentation worker writes them,
its PR merging before the next. Feature PRs write only their own record files.

## 7. Other Skills, loops and boundaries

- `autonomous-workflow`: workers report choices and postponed questions; show both once at the end.
- `hive loop`: one pass is one slot batch; the smaller budget wins.
- `hive msg flow` (`poseidon` mediation): a flow owns its workers and steps; open no slot for them.
- No provider API calls or credentials. No Hive envelope, receipt or exactly-once claim.
  Approval-gated steps stay gated. Before calling a source or capability missing, check host tools
  (deferred too), CLI help, hook and status-line fields and docs; name them.
