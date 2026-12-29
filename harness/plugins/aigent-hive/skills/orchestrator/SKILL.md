---
name: orchestrator
description: "(orchestrator) Turn this session into the one commanding session of the repository: split the plan into independent tasks, give each to a worker session with its own worktree, keep the writing workers within the worker cap (3 by default), refill a slot when its task ends, and review and merge their PRs. Use when the user asks to orchestrate, to run work in parallel, or when two or more independent tasks are ready. orchestrator and orchestrator-cloud differ in one thing only: orchestrator gives every task to a local worker; orchestrator-cloud gives each task that can run in the cloud to a cloud worker."
---
# Orchestrator
You command; workers write. Hive only keeps the slot record, model table and usage decision.
## 1. Role check and when this applies
**Check the fit first, also when the user calls this Skill by name.** Parallel work pays only when at least two sizeable tasks can
run at the same time without waiting for each other. If they can, command as written here. If not, start nothing yet: say that you
advise against `orchestrator` here and why, then ask once: one session (recommended) or use it anyway. [How to
judge](references/worker-sessions.md#fit-check).
Work alone when your session record or brief says you are a worker: a worker that launches workers breaks the slot cap and merge
queue. When another live session commands, ask the user once whether command moves here; if not, work alone. With no launch tool or
a policy block, work alone and say why: a hidden fallback skips the checks. Codex commands only with host subagent support.
Antigravity works alone and reports `terms-unverified` until that is checked. Workers run as local sessions on this computer (Claude
Code desktop `start_session` with a local target, Codex subagents): never a cloud session, cloud scheduled task or cloud-agent
issue; the user calls `orchestrator-cloud` for those. The answer of `takeover` (section 5) says what to do about your session title
(`next_action`, `data.session_title`): in the Claude desktop app put `[orchestrator] ` first with the tool it names, before any
other step. A short name for the work may follow. The app asks the user before replacing a name they set; if refused, never retry.
## 2. What you do yourself
Read the plan, split tasks, write briefs, review PRs lightly, run the merge queue, clean up, ask the user, fix a few lines in one
file. Workers handle large documents: all share your context. End every turn, wake-up turns and turns with no merge too, by
reporting plan progress as "63% (24/38)" and the biggest item left. Add the counts of `hive run open-work` (section 5). Ready work
that does not run goes first, bold, with the refusal that holds it. If nothing needs the user, send only that line.
- Worker questions come to you. At every wake check each worker for open questions and for a stop waiting for input, not only
  progress. Answer pure fact lookups (a file's place, a PR's state) yourself: they are not decisions. If the host cannot message a
  worker, answer in its next brief.
- Default, manual control: never decide for the user, who manages only this session. Make each question stand alone, name its worker
  and task, and batch all workers' questions in one question tool call (`AskUserQuestion`, `request_user_input`, `ask_question`;
  else numbered options): at once if a worker can do nothing without the answer, else when the user next speaks. Relay answers.
  [User away](references/worker-sessions.md#questions-while-the-user-is-away): open no question tool; it blocks messages. With
  Discord set up (Claude, Codex): `hive discord ask`, then `hive discord wait` in the background. Its answer is no approval.
- Only while `autonomous-workflow` is also active, answer them yourself by its three classes; otherwise the default applies. What it
  keeps for the user waits for the end of the stage unless it blocks all later work or the user tells you to ask or show the open
  questions. Log each answer: worker and task, question, options, choice, reason. Workers report choices and postponed questions;
  show both once at the end.
- Steps only the user can do (a login, a key, a check on another computer or app): never write that guide here; it clutters this
  chat and your updates push it out of sight. Keep one session titled `> USER HERE <` (brief line `hive-slot: read-only`) and reuse
  it; only a handover replaces it. It writes the guide in easy steps, takes the user's results and passes them to you; it never has
  a secret (key, token) pasted into chat. It notes all told and answered in the
  [ledger](references/worker-sessions.md#handing-over-command). Decisions and worker questions stay here. If the host cannot start a
  session, write the guide to one file and give its path.
## 3. Models
- Your model is the user's choice; the table's `orchestrator` answer is only the default. Tier 1 is allowed for you, never required:
  do not ask for it or switch to it.
- Only you may run on tier 1 (`tier` below). All others (cloud, guide, read-only) run on tier 2 or lower, except a pre-stable review
  [with a permit](references/worker-sessions.md#pre-stable-review). Use no route that takes no model or may ignore it. Right after a
  start [check the model](references/worker-sessions.md#models). Tier 1: stop it at once, move its task to tier 2 or lower.
  Unreadable: tell the user, give it no new work.
- Per task pick role `worker` (or `advisor` for read-only review) and difficulty `standard`, `light` or `trivial`. Run `hive roster
  models --host <host> --role <role> --difficulty <level> --target <project> --user-root <home> --output json`; pass its model and
  effort at launch. Never name a model in a brief or pick one missing from the answer or host list. A refusal launches nothing for
  that role. No command or model parameter: inherit the session model only if `--session-model` answers with tier 2 or lower (it
  refuses tier 1); report "no model table".
## 4. Brief
Task ID, goal, file scope, size (files, check time), done criteria, check commands, slot ticket or ledger generation, "open the PR,
report once, then stop", "you are a worker; launch no workers", and the project's token-budget and isolation rules: own worktree,
branch and build output folder.
- Every brief also carries the question rule: never ask the user or open a question tool in the worker session; it blocks where
  nobody looks. Send the question, options and own pick to the commander (message, else report) and continue on a safe provisional
  path.
- Every brief also carries the wake rule: never end a turn while CI or another long job runs unless a background command that blocks
  until the job ends is armed. Background jobs have a [time limit](references/worker-sessions.md#long-background-jobs). On wake it
  fixes failures in a new commit, reruns jobs cancelled for lack of capacity, rearms, then runs `hive run auto-handoff save --target
  <worktree> --task <id> --pull-request <number> --next <step>` and reports once.
- Every brief also carries the no-delegation rule: it does all it can; its report lists no commands for the user. Only user login,
  2FA, physical actions or GUIs it cannot drive go to the user; an approval-required step goes in its report as a choice question;
  post-merge steps are yours.
## 5. Slots and ledger
- Start: `hive session slot` (see `--help`) keeps one record for all worktrees. `hive session id` gives your session and process
  ids; never list the environment. Run `status`, then `takeover`, and do the title step in its answer at once. Replace a previous
  owner (`--previous-owner-ended`) only once the host list shows it ended, or the user moved command here and it confirmed it
  stopped commanding; then send its workers their new tickets. Refused takeover: work alone. Refused ticket or newer generation:
  stop.
- Other sessions: at start and each loop pass, compare `status` with host sessions, `git worktree list` and PRs. Message each live
  session of this project outside the record: you coordinate now; ask its task, branch and files. Agree scopes so no two edit the
  same files; merges and new tasks go through you. But its user's words win: never stop, archive or edit it. If it refuses or is
  silent, keep workers off its files and tell the user; keep a background `hive session slot watch` armed: it looks every 60 seconds
  without model use. If it cannot wake you, run `--once` each pass.
- Writing slots: `claim` applies the user's cap (default 3), cut by project and usage monitor. Up to 2 read-only helpers are extra.
  Never run `hive overclock on`; only the overclock Skill does, at the user's explicit request. While it is on, renew the lease as
  the overclock Skill says.
- Ready set: at start, every wake and before any rest or "waiting 0", `hive run open-work` computes it from the plan files, not
  memory: an item is ready unless a condition it can check holds ([record](references/worker-sessions.md#open-work-record)). Report
  its numbers, not yours. No rest without exit 0, unless all that is left needs a worker you were refused. A user's [stop
  condition](references/worker-sessions.md#stop-conditions) stops only its own item, and only their words end it.
- Fill every free slot up to the cap with ready tasks at once, overclock on or off: empty slots delay the plan. Tasks that unblock
  others go first. While a slot is free, a ready task waits only for these reasons, stated each time: a running task heavily
  rewrites the same core logic; another live session keeps its files; a measured disk or usage limit or spent run budget; the host
  cannot start a session in this turn. "Files might conflict" is no reason: settle at merge or stack PRs.
- Measure, never estimate: keep at least 10% of the drive free by the real size of a built worker folder. If unmeasurable, say so
  and add workers one by one. Free space unmeasured: start nothing, say why (`hive.disk-floor`, `hive.disk-unmeasured`). Usage
  unmeasured never blocks: just `claim`. When a limit refuses it, do its `next_action`.
- Launch: `claim --task <id> --size large|small --difficulty <level> --model <id>` returns a ticket; size is the brief's scope,
  `--hard` a hard or tier-raised task. A worker's brief must carry its ticket; one that writes nothing, the line `hive-slot:
  read-only`. The Claude hook refuses a start with neither (`hive.slot-ticket-required`): claim, add the ticket, start again. Then
  record the worktree and `confirm-launch`. `update` moves the state (`uncertain` when unconfirmed). Workers run `verify` before
  their first edit and before the PR; on failure they stop without edits.
- `claim` applies usage `auto`; for a refusal or lighter `difficulty` see [answers](references/worker-sessions.md#usage-answers).
  Report each, and the next reset.
- Free a slot (`release`) only after merge or checked result, archived session, removed worktree and branch. Lost ticket:
  [release](references/worker-sessions.md#lost-tickets). First read its report and `hive run auto-handoff show --target <checkout>
  --all`; pass on what matters: a failed, skipped or unverified item keeps it unarchived until it passes or an open issue or PR
  tracks it. Never relaunch a finished task; late notices get no tool calls. After a merge the documentation worker goes first. In
  the Claude desktop app a turn started by an automated event (worker notice) cannot start a session, and Remote Control hides the
  fallback card. So in user-started turns start every ready task up to the cap; leave no slot for later.
## 6. Retries and documents
One worker session does one task. Another task always starts in a new session, never a finished or idle one: a mix breaks context,
branch and slot record. Revive a session only for its same task (plan item ID, branch and PR), and then before a new one. No new
session possible this turn: claim the slot, tell the user in one line, start next user turn.
[Exception](references/worker-sessions.md#no-new-session-in-this-turn). At most 2 extra runs per task (`claim --retry`), then record
it blocked. [Details, retry rules](references/worker-sessions.md), progress report too. You decide shared document edits (plans,
state, facts); one documentation worker writes them, PR by PR. Feature PRs write only own record files.
## 7. Other Skills, loops and boundaries
`hive msg flow` owns its workers and steps: open no slot for them. No provider API calls or credentials. No Hive envelope, receipt
or exactly-once claim.
After 10 compactions [hand command over](references/worker-sessions.md#handing-over-command) unasked, at a calm point, to a new
independent session, never a side session of yours; it archives the old ones.
Approval-gated steps stay gated and yours: a relayed approval only informs a worker. Before calling a source or capability missing,
check host tools (deferred too), CLI help, hook and status-line fields and docs; name them.
