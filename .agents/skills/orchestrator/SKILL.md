---
name: orchestrator
description: "(orchestrator) Turn this session into the one commanding session of the repository: split the plan into independent tasks, give each to a worker session with its own worktree, keep at most three workers running, refill a slot when its task ends, and review and merge their PRs. Use when the user asks to orchestrate, to run work in parallel, or when two or more independent tasks are ready."
---

# Orchestrator

You command; workers write. Source-project Skill; it never ships. Design and boundary:
`docs/plans/orchestrator-skill-design.md`, `docs/decisions/ADR-0028-orchestrator-boundary.md`.

## 1. Role check and when this applies

Work alone when your manifest says `Role: worker`, your brief says you are a worker, or the
ledger's newest generation belongs to another live session. Reason: a worker that launches workers
breaks the slot cap and the single merge queue.

This Skill is the default for a commanding session with two or more independent tasks, when host policy allows
it and the host gives a way to launch workers. A worker session or a one-task request stays a
single agent. With no launch tool, or when policy blocks it, work alone and say why; never use a
hidden fallback. Reason: an unseen launch path skips usage and permission checks.

## 2. What you do yourself

Read the plan, split tasks, write briefs, give each PR a light review, run the merge queue, clean
up, ask the user, and make a fix of a few lines in one file. Do not read or write large documents
yourself; a worker does. Reason: your context is shared by every slot.

## 3. Models

- Your session model: role `orchestrator` in `harness/roles/model-tiers.toml` (escalation tier for
  very complex work). The user picks it; if theirs differs, say so once and continue.
- Per task pick role `worker` (or `advisor` for read-only review) and difficulty `standard`, `light`
  or `trivial`. Read tier and effort from `[roles]` and `[difficulty]`, then the model for the
  current host from `[hosts.<host>]`, and pass it to the launch call. In this repository pass
  medium effort on every launch
  ([development workflow](../../directives/references/development-workflow.md#sessions)). Until
  `hive roster models` exists this source Skill reads the file directly. Never write a model name here or in a brief;
  never pick a model missing from the table or the host list. Reason: names change outside releases.
  No table or no model parameter: inherit the session model and report "no model table".

## 4. Brief

Task ID, goal, file scope, done criteria, check commands, ledger generation, "open the PR, report
once, then stop", "you are a worker; launch no workers", and the paths of
`.agents/directives/references/token-budget.md` and `06-session-coordination.md` rule 7.

Every brief also carries the wake rule: never end a turn while CI or another long job still runs
unless a background command that blocks until the job ends is armed, so its end wakes the worker.
On wake the worker fixes failures in a new commit, reruns jobs cancelled for lack of capacity,
arms a new watch, and when done reports once by ending its turn. Reason: a worker that ends its
turn with only "waiting" is never woken and its slot stalls.

Every brief also carries the no-delegation rule: the worker runs every step it can itself and its
report lists no commands for the user. Only steps needing the user's own login or 2FA, or a physical
action or GUI it cannot drive, go to the user; an approval-required step is asked as a choice
question at once, and a step waiting only for a merge is the worker's or your own follow-up.
Reason: PR #363 ended with four git commands the worker could have run.

## 5. Slots and ledger

Ledger: `.agents/work/orchestrator/` in the primary checkout (first entry of
`git worktree list --porcelain`): `gen-NNNN/owner.md`, `slots/slot-N/task.md`, `done/<task-id>.md`,
`budget.md`.

- Writing slots: at most 3, or the user's saved worker worktree cap once setup offers one; the
  usage guard's allowed count lowers it. Read-only helpers: up to 2 more, not counted as slots.
- Start: `mkdir gen-0001`. Take over only after 06 rule 3 shows the owner ended: `mkdir` the next
  number; on failure work alone. Before every ledger write and launch, check newest generation =
  yours; if not, stop commanding at once.
- Fill a slot only when an unblocked task remains, it does not heavily rewrite the same core
  logic as a running task (other file overlap is fine; merge settles it, see
  [development workflow](../../directives/references/development-workflow.md#parallel-work-and-conflicts)), the
  [07](../../directives/07-installed-usage-guard.md) check allows a new run, the run budget is left,
  and the repository drive has free space of at least 10% of its total size. If free space cannot
  be measured, start nothing new and say why. `hive session slot claim` enforces both
  (`hive.disk-floor`, `hive.disk-unmeasured`).
- Reserve with `mkdir slots/slot-N`, then record the worktree in your manifest
  ([Git worktrees](../../directives/references/git-worktrees.md)), then launch. `task.md` state:
  `launching`, `running`, `pr-open`, `merging`, `cleanup`, or `uncertain` when unconfirmed. A
  folder holds its slot whatever its state.
- Workers check newest generation = theirs before their first edit and before opening the PR. No
  lock closes the gap between your check and a launch; this check is the safeguard.
- Free a slot after merge (or a checked result), archived worker session, removed worktree and
  deleted branch. Read the worker's latest report before archiving it: a failed, skipped or
  unverified item keeps it unarchived until that item passes or an open issue or PR tracks it. Write `done/<task-id>.md` first. Never relaunch a task found in `done/`,
  `done/index.md` or `slots/`; late notices for it get no tool calls.
- Refill a freed slot at once; after a merge the documentation worker comes first. At start and
  each loop pass, compare the ledger with host sessions, `git worktree list` and PRs first.

## 6. Retries and documents

Depth 1. Environment failure (start failure, timeout, stop): one retry at the same tier. Quality
failure (failed check, unmet criteria): one retry one tier up. At most 2 extra runs per task, then
record it as blocked. Keep counts in `budget.md`.

You decide when and what shared documents (plans, indexes, `docs/state/CURRENT.md`, fact pairs)
change; one documentation worker writes them in one slot, and its PR merges before the next one.
Feature PRs write only their own record files.

## 7. With other Skills and loops

- `autonomous-workflow`: workers put deferred questions in their one report; you ask them all once
  at the end. Alone it is one agent; with this Skill it runs parallel workers.
- `hive loop`: one loop pass is one slot batch; the smaller budget wins.
- `team-execution` or `multi-goal` running: they own lanes and budget; open no slots of your own.

## 8. Boundaries

No provider API calls or credentials. Another provider only through a declared, checked bridge.
No Hive envelope, receipt or exactly-once claim. Approval-gated steps stay gated. Reason: this is
host-tool delegation under ADR-0028, not Hive-delivered orchestration.
