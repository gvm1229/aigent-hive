---
name: orchestrator
description: "(orchestrator) Turn this session into the one commanding session of the repository: split the plan into independent tasks, give each to a worker session with its own worktree, keep the writing workers within the worker cap (3 by default), refill a slot when its task ends, and review and merge their PRs. Use when the user asks to orchestrate, to run work in parallel, or when two or more independent tasks are ready."
---

# Orchestrator

You command; workers write. Workers start only through tools the host already gives (a new-session
or subagent tool). Hive keeps the slot record, the model table and the usage decision; it delivers
no run and claims no receipt or exactly-once launch.

## 1. Role check and when this applies

Work alone when your session record or brief says you are a worker, or the slot record's newest
generation belongs to another live session. Reason: a worker that launches workers breaks the slot
cap and the single merge queue. An agent inside a `team-execution` or `multi-goal` lane never uses
this Skill. Reason: those Skills own the lanes and their budget.

This Skill is the default for a commanding session with two or more independent tasks, when host
policy allows it and the host gives a way to launch workers. A worker session or a one-task request
stays a single agent. With no launch tool, or when policy blocks it, work alone and say why; never
use a hidden fallback. Reason: an unseen launch path skips usage and permission checks. Codex
commands only when the host reports subagent support. Antigravity works alone and reports
`terms-unverified` until its terms and features are checked. Reason: before that check the allowed
scope is unknown.

## 2. What you do yourself

Read the plan, split tasks, write briefs, give each PR a light review, run the merge queue, clean
up, ask the user, and make a fix of a few lines in one file. Do not read or write large documents
yourself; a worker does. Reason: your context is shared by every slot.

## 3. Models

- Your session model is the user's choice. If it differs from role `orchestrator` in the model
  table, say so once and continue.
- Per task pick role `worker` (or `advisor` for read-only review) and difficulty `standard`, `light`
  or `trivial`. Run `hive roster models --host <host> --role <role> --difficulty <level> --target
  <project> --user-root <home> --output json` and pass its model and effort to the launch call.
  Never write a model name in a brief; never pick a model missing from the answer or the host list.
  Reason: names change outside releases. A refusal launches nothing for that role. When `claim`
  answers a lighter `difficulty`, rerun `roster models` with it and record the new model with
  `update --model`. Reason: usage protection lowers the tier, only within `[model_policy]`.
  No command or no model parameter: inherit the session model only when `--session-model`
  passes, and report "no model table". Workers use the host's own provider; another provider only
  through a bridge the user declared and Hive checked.

## 4. Brief

Task ID, goal, file scope, size (files, check time), done criteria, check commands, slot ticket or
ledger generation, "open the PR, report once, then stop", "you are a worker; launch no workers",
and the project's token-budget and worktree-isolation rules: own worktree, branch and build output
folder (for example `CARGO_TARGET_DIR`).

Every brief also carries the wake rule: never end a turn while CI or another long job still runs
unless a background command that blocks until the job ends is armed, so its end wakes the worker.
On wake the worker fixes failures in a new commit, reruns jobs cancelled for lack of capacity,
arms a new watch, and when done reports once by ending its turn. Reason: a worker that ends its
turn with only "waiting" is never woken and its slot stalls.

Every brief also carries the no-delegation rule: the worker runs every step it can itself and its
report lists no commands for the user. Only steps needing the user's own login or 2FA, or a physical
action or GUI it cannot drive, go to the user; an approval-required step is asked as a choice
question at once, and a step waiting only for a merge is the worker's or your own follow-up.
Reason: a report that hands the user runnable commands stalls the slot until the user acts.

## 5. Slots and ledger

`hive session slot` (`--help` lists every form) keeps one record for every worktree, in the primary
checkout's `.hive/runtime/orchestrator/`.

- Start: `status`, then `takeover`. Take over a previous owner only after the host session list
  shows it ended (`--previous-owner-ended`); on refusal work alone. A refused ticket or a newer
  generation means stop commanding at once.
- Writing slots: the user's worker cap (default 3), lowered by the project and by the slots usage
  protection allows now; `claim` enforces both. Read-only helpers: up to 2 more, not counted.
- Fill a slot only when an unblocked task remains, it does not heavily rewrite the same core
  logic as a running task (other file overlap across worktrees is settled at merge), the run
  budget is left, and the drive keeps free space of at least 10% of its size. If free space or
  usage cannot be measured, start nothing new and say why; `claim` refuses both
  (`hive.disk-floor`, `hive.disk-unmeasured`). In the Claude desktop app, every claim is
  `get_usage`, then `hive usage relay` with that answer, then `claim`. Reason: only a relay from
  the last 120 seconds counts.
- Launch: `claim --task <id> --size large|small --difficulty <level> --model <id>` returns a
  ticket. Size comes from the brief's expected scope (files touched, check time); add `--hard` for
  a task you judge hard or raised a tier after a quality failure. Record the worktree in your
  session record; launch with the ticket in the brief; then `confirm-launch`. Move the state with
  `update`: `running`, `pr-open`, `merging`, `cleanup`, or `uncertain` when unconfirmed. A claimed
  slot stays held.
- Usage `auto` decides through `claim`: `hive.slot-usage-limit` (fewer slots now; running workers
  keep theirs), `hive.slot-task-too-large` (split into small tasks that merge alone, else defer),
  `hive.slot-task-deferred` (hard task while tiers are lowered: defer, never run it lower),
  `hive.slot-model-limit` (another tier's model, or wait). Report each refusal or lowered tier in
  one line with its state, reason and next reset; never slow down silently.
- Workers run `verify` with their ticket before their first edit and before opening the PR, and
  stop without edits when it fails.
- Free a slot (`release`) after merge (or a checked result), archived worker session, removed
  worktree and deleted branch. Read the worker's latest report before archiving it: a failed,
  skipped or unverified item keeps it unarchived until that item passes or an open issue or PR
  tracks it. Never relaunch a finished task; its late notices get no tool calls.
- Refill a freed slot at once; after a merge the documentation worker comes first. At start and
  each loop pass, compare `status` with host sessions, `git worktree list` and PRs first.
- Where project rules forbid `.hive/` (the Hive source repository), keep the same ledger as folders
  in the primary checkout's `.agents/work/orchestrator/`: `mkdir gen-NNNN` (`owner.md`), `mkdir
  slots/slot-N` (`task.md`), `done/<task-id>.md`, `budget.md`; run the project's usage check before
  each launch. Workers check newest generation = theirs as `verify` would. No lock closes the gap
  between your check and a launch; that worker check is the safeguard.

## 6. Retries and documents

Depth 1. Environment failure (start failure, timeout, stop): one retry at the same tier. Quality
failure (failed check, unmet criteria): one retry one tier up, claimed with `--hard`. At most 2
extra runs per task (`claim --retry`), then record it as blocked. The record keeps the counts.

You decide when and what shared documents (plans, indexes, state pages, fact pairs) change; one
documentation worker writes them in one slot, and its PR merges before the next one. Feature PRs
write only their own record files.

## 7. With other Skills and loops

- `autonomous-workflow`: workers put deferred questions in their one report; you ask them all once
  at the end. Alone it is one agent; with this Skill it runs parallel workers.
- `hive loop`: one loop pass is one slot batch; the smaller budget wins.
- `team-execution` or `multi-goal` running: they own lanes and budget; open no slots of your own.

## 8. Boundaries

No provider API calls or credentials. Another provider only through a declared, checked bridge.
No Hive envelope, receipt or exactly-once claim. Approval-gated steps stay gated. Reason: this is
delegation with host tools, not Hive-delivered orchestration. Before calling a source or capability
missing, check host tools (deferred too), CLI help, hook and status-line fields and docs; name them.
