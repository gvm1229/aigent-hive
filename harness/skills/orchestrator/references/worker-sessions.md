# Worker sessions: one task each, never on tier 1

Details of sections 2, 3, 5, 6 and 7 of the orchestrator Skill. They apply to local and cloud workers
alike.

## Fit check

Workers cost tokens: each reads the project anew, and briefs, reviews and merges come on top. That
pays off only when work really runs side by side. Judge this before `takeover`, a claim or a start.

1. List the open work. Leave out what waits for an outside event, a release, a merge or the user.
2. **Fits**: two or more tasks remain that are each sizeable (more than a few files or a long check),
   can start now, need no result of each other and do not rewrite the same code. Tell the user in one
   line which tasks run side by side, then command. Use only as many workers as there are such tasks;
   the cap is a limit, not a goal.
3. **Does not fit**: one task, a chain in which each step needs the one before, many small edits, work
   on the same files, or a problem that one mind must hold whole. Work in one lasting session.
4. When it does not fit and the user called this Skill, ask once through the question tool, before any
   other step and also while `autonomous-workflow` is active: it is a check of the request. Say plainly
   that you advise against it, with the reason from this task, such as "these four steps wait for each
   other, so workers would spend more tokens and finish no sooner". Options: work in this one session
   (recommended); use `orchestrator` anyway. The answer holds for this work: never ask it again.
5. When it does not fit and the user did not call this Skill, just work alone; ask nothing.

Look again when the work changes shape: tasks that ran side by side become a chain, or a chain splits.
In between, only adjust the number of workers and say so in one line. A session that took over command,
and work the user already said should run with `orchestrator`, are not asked again.

## Progress report

At the end of every turn, wake-up turns and turns without a merge included, report to the user the
closed items over all items of the current plan or version, as a whole percent with the counts:
"63% (24/38)". Name the largest thing left in plain words, and say when items were added since the
last report. Take the numbers from the plan files, never from session memory, and re-read this section
after a context compaction. Reason: the user follows a long run by this line, and it was dropped once
after a compaction. If the project has its own rule for this report, that rule's details win.

## Open work record

Reason: a commander once reported "waiting 0" from memory and idled for hours while one question was
open. The plan still held work that took minutes, put off "until task X ends" although it did not
need X. So `hive run open-work` decides what is ready, not you. Without options it prints the whole
grammar of the record.

1. Every open plan item is ready unless the record names a condition that the command can check:
   `- <id>: waits <condition>, <condition> | <note>`. Conditions: another open `<id>`, `pr:<number>`,
   `tag:<name>` (a release), `worker:<task>` (its slot is held), `question:<name>`, and
   `until:<UTC time>` for a job it cannot see, two hours at most. To extend a time, add the new one
   and keep the old: one extension counts, a second does not. Words alone hold nothing back.
2. Name a condition only when the work cannot be done without its result. The same files, a possible
   conflict or a tidier order is no such condition.
3. Write `- question <name> since <UTC time>: <text>` for each question the user has not answered. The
   moment the answer arrives, delete that line: the command cannot know of the answer, but it shows
   every open question with its age, so read them. A question holds only the items that name it. While
   a check it rests on still runs, end it with `| waits <condition>`.
4. Put off nothing in the decision log alone: give it a plan item, or a line of its own in the record.
   What nobody wrote down, no command can find. So after each compaction and each worker report, read
   the log since the last check for work without a line.
5. At every wake, before a rest and before you say that nothing is ready, run
   `hive run open-work --plan <plan file or folder> --record <file>`. Exit 0: nothing is ready. Exit 5:
   it names what is ready, what to ask first, and what it could not check or read. Start or fix that.
   Report its numbers, never your own.
6. Rest without exit 0 only when all that is left (a) needs a worker and `claim` or the host refused
   one in this wake (one refusal covers every such item), or (b) could not be checked, or waits for a
   reason that section 5 of the Skill allows. Work you can do yourself is never refused: do it. Arm a
   wake-up, and name the reason instead of "0".
7. In Claude Code and Codex the first run turns on a hook that repeats the check at the end of each
   turn and keeps you working while something is ready. It is a safety net: run the command yourself.
   When the user tells you to stop, or only wants an answer, run
   `hive run open-work --off --reason "<their words>"` and end. Never use `--off` for any other reason. After an answer only, run the check again when you next wake.
   Antigravity has no such hook.
8. Go through the items by hand only when the command does not exist or crashes, and say so.
9. What the command cannot see: `pr:` only means that the pull request is open, and `worker:` that the
   slot is held. So before a rest look at the checks of each pull request and at each worker in the host
   list; a failed check, a finished review or a dead worker is work for you now. A job that takes longer
   than two times `until:` becomes a question or counts as not checked.

## Stop conditions

A stop condition is a point at which the user said to stop and ask, such as "if a leak turns up again,
stop and ask me". Reason: a commander dropped one after the user had complained about questions in the
middle of the work, and nobody had asked the user.

- **It outranks every general rule and wish**: "never stop midway", "do not ask me", urgency, a goal,
  your own clear recommendation. Only the user's words about that condition itself change or end it.
  Your announcement changes nothing, and silence is no consent. A general wish that came later does
  not end it: keep it, and add to its question whether it still holds.
- **It stops only its own item.** Do not fix or merge that item, and go on with everything else.
- Keep each in the record as `- stop <id>: "<the user's exact words>" <time>`; `*` instead of the id
  when it covers all work, and `after 2 problems: ` before the words when it takes that many.
- Write `- problem <id>: <what was found>` for each problem that a review, a check or a worker reports
  on such an item, before you do anything about it. You need not judge whether it is bad enough: when
  in doubt, write it. Once the condition is met, the command fails until an open question holds the
  item: `- question <name> since <time>: ...` and `- <id>: waits question:<name>`.
- The user's answer goes in as `- settled <id>: "<their words>" <time>`. Earlier problems are then over.
- Before you tell the user that you broke or kept a promise, read these lines and your log.
- When you close such an item, copy its `stop` and `settled` lines to the decision log, then delete them.
- When you hand over, the record goes along.

## Questions while the user is away

An open question tool holds its session until the answer. Seen in the Claude desktop app: messages
from other sessions arrived only after the answer, so corrected facts and a second question waited
seven hours. Codex and Antigravity: not tested; treat them the same.

- **The user is there** (they wrote in this turn, or asked for the questions): use the question tool.
- **The user is away** and a message, a worker, a job or another question can still arrive: do not open
  the tool, neither you nor the guide session. Keep the questions in one list, end the turn with a
  short notice of all of them (the host's end-of-turn buttons may carry it), and use Discord where it is
  set up. When the user next writes, first correct the list, then ask all of it in one tool call.
- Ask only after the checks a question rests on have ended. If its facts change later, change the
  question or withdraw it. An answer to old facts is confirmed once before you act on it.
- Send the guide session all open questions together, and new facts at once.

## Long background jobs

- Every command a worker runs in the background has a time limit fitting its measured time, at most
  60 minutes unless the brief names a longer one, and prints progress. The brief says so.
- A worker or job of yours that is quiet for 40 minutes gets one look: is its process alive, and did
  its output or files change? Stop a job that makes no progress and find the cause before a rerun.
  Arm a background timer for that look when nothing else would wake you.
- Reason: a test program in an endless loop once ran unseen for 74 minutes.

## Same task or a different one

- Same task: the same plan item (task ID) and the same branch and PR. Without a plan, the task the
  session's first brief names. All three match, or it is a different task.
- A new defect or follow-up item that a task brings up gets its own task ID, so it gets a new session,
  even when it touches the same files or the same worker found it.
- A different task never goes to a session that is finished, idle or waiting, however well it knows
  the code. Put what it learned into the new brief instead.
- Reason: in a session with mixed tasks the context, the branch and the slot record no longer match,
  and the user cannot tell which session does what.
- A documentation worker follows the same rule: one documentation task, branch and PR per session.

## Reviving the session of the same task

- Revive it to resume a stopped worker, to fix or extend the same task, to update its PR or to work
  in review comments.
- Revive it first, even stopped, archived or at a usage limit (after the reset): message or unarchive
  it; for a cloud worker, send a session message. It has the context of that task.
- Start a new session for the same task only once you confirm the old one cannot be reached or
  revived; say why.

## The only exception

The guide session `> USER HERE <` (`hive-slot: read-only`) is reused for every step only the user can
do. It does no task: it explains steps and passes results on.

## No new session in this turn

This section is for hosts where each worker is a session of its own (the Claude desktop app). It
changes nothing where workers already are subagents (Codex) or where you work alone (Antigravity).

Such a host may refuse to open a session in a turn the user did not start: a worker notice, a timer,
another session's message. Do not hand the task to another session, whatever its state. What you may
fix yourself (a few lines in one file) stays as section 2 says. Which case applies depends on whether
the user invoked `autonomous-workflow` in this session: they called the Skill or asked for it in a
message. A project instruction that makes it the default does not count.

**Not invoked: wait.** This wins over rules 1 and 6 of `autonomous-workflow` ("never stop midway",
"never wait without a wake-up").

1. Claim the slot and keep it reserved for this task.
2. Tell the user in one line which task waits and why.
3. Start the new session in the next turn the user starts.

**Invoked: a subagent may do that one task.** Only in a turn where the host refused the session start,
you may start the task as a host subagent (Claude Code Agent tool) instead, when all of this holds:

- You pass the model and the effort explicitly: tier 2 or lower, medium effort. If the tool cannot
  take a model, do not start; wait as above.
- It never runs on tier 1, and a subagent that is given no model inherits yours. So right after the
  start, confirm the model it really runs on, as [Models](#models) says (the subagent's own record
  counts too); if that is tier 1 or cannot be confirmed, stop it at once and wait as above.
- Everything else stays as for a session: the same `claim` and `confirm-launch`, its own worktree and
  branch, one task per worker, revived only for its own task.
- You log each such start in the decision log, and your first reply after the user returns lists the
  tasks started as subagents.
- In a turn the user started, always use a session. A running subagent stays one; do not move it.

Reason: a subagent is missing from the app's session list and stops when the commanding session stops,
so it is the exception, for a user who asked for work to go on without them.

## Retries

- Environment failure (start failure, timeout, stop): one retry at the same tier.
- Quality failure (failed check, unmet criteria): one retry a tier up with `--hard`, but never on
  tier 1. A task that already ran on tier 2 gets that retry on tier 2.

## Models

- Tier means the `tier` number in the model table; a smaller number is a higher model. Only the
  commanding session may run on tier 1, and it does not have to: the user picks its model, and tier 2
  is the default. Never ask for tier 1, and never write it as needed in a handoff or start prompt for
  the next commanding session. Local workers, cloud workers, the guide session and read-only helpers
  run on what `hive roster models` answers, at tier 2 or lower. If it answers tier 1, start nothing
  for that role and tell the user.
- The only exception: the one review round right before a stable release, when the project's own rules
  ask for a tier 1 reviewer. Every other helper, worker and guide session stays at tier 2 or lower.
  It starts only with a [permit](#pre-stable-review).
- Reason: a start tool that ignored the model gave workers the commander's tier 1 model, and they
  used up much of the usage limit.
- Start route: use only one that sets the model. Where it takes none and the new session inherits
  yours, pass your model as `--session-model`. The command refuses tier 1 for every role but
  `orchestrator` (`hive.model-inherit-top-tier`) and names what to use instead, and `claim --model`
  refuses it too (`hive.slot-model-top-tier`). An answer without `tier` means the inherited model is
  unknown: start nothing by that route. Only the pre-stable review adds `--pre-stable-review` to
  `--role advisor`, with the permit's `--review-permit` and `--product-version`.
- In Claude Code the hook refuses each start of yours that names a tier 1 model, names no model, or
  names another model than the slot records: `hive.slot-model-top-tier`,
  `hive.slot-model-required`, `hive.slot-model-mismatch`. It covers helpers without a slot, forks
  and handoffs. Name the model in every start.
- That hook compares the slot's model only when the brief carries the ticket, with or without a
  worktree. A subagent with neither passes as a helper, even one that writes, so put the ticket in
  every writer's brief. Of a cloud start it checks only a named tier 1 model.
- Check right after the start, before the worker goes far: read the real model from the host's
  session list or session details, never from what you asked for.
  - Tier 2 or lower: go on.
  - Tier 1: stop the session at once, keep its pushed work, and move the task to a new session at
    tier 2 or lower. This is a valid reason not to revive the old session.
  - Not readable: tell the user "unconfirmed" with the session's name and give it no new work.
- Another provider needs a bridge the user declared and Hive checked.

## Pre-stable review

- One tier 1 review may start right before a stable release, only when the project's rules ask for it
  and the user approved this version's review in their own message or answer. Never approve it
  yourself, take an approval from a file or another agent, or stretch an earlier one.
- Record it as the commanding session: `hive session slot permit --target <project> --host <host>
  --session-id <id> --process-id <pid> --generation <n> --purpose pre-stable-review
  --product-version <x.y.z> --approval "<the user's words>"`. Hive cannot check the words, so quote
  them exactly; `status` lists every permit. A worker or subagent never records one.
- A permit covers one start, one version and one hour, and one is open at a time. A review split
  among reviewers needs one per reviewer, each started before the next is recorded; ask the user for
  all of them in one question.
- Claude Code: put the answer's `brief_line` on its own line in the reviewer's brief and name the
  tier 1 model. Start one new subagent without a worktree, or one new local session whose brief also
  has `hive-slot: read-only`. The hook spends the permit and refuses the next start. A cloud session,
  proposal, fork, handoff or workflow cannot use it.
- Codex and Antigravity: no hook sees the start, so `claim` spends the permit. Claim the reviewer's
  slot with the tier 1 `--model`, `--review-permit` and `--product-version`, then start that one
  reviewer. Nothing in those hosts stops a start without a claim: this rule does.
- `hive.review-permit-*` means the permit does not hold: start nothing on tier 1 and ask the user. A
  start stopped after the permit was spent needs a new approval too.

## Lost tickets

A cut `claim` output or a retry ticket you never saw leaves a held slot; its ticket is stored only
as a digest and is never shown again. As the current owner, first confirm in the host session list
(for a cloud worker, its own page or list) that no worker of this task runs, or stop it. When you
cannot confirm that, leave the slot held and ask the user. Then:
`release --slot <n> --task <id> --outcome <o> --worker-ended`, with `--host`, `--session-id`,
`--process-id`, `--generation`, and `--worker <id>` when `status` records one.

- Nothing started: `never-started`, then `claim` the same task again.
- It ran and failed: `failed`, then `claim --retry`. Finished: `done`.
- `cancelled` only when the user drops the task; it never runs again.
- A `done` release passes a merged local branch. Never edit the record files by hand.

The same session's `takeover` keeps slots and overclock, and prints a new ticket for every held
slot, so running workers need theirs again. Prefer the release above for one slot.

## Usage answers

- `claim` answers a lighter `difficulty` (usage monitor): run `hive roster models` again with it and
  record the model with `update --model`.
- `hive.slot-usage-limit`: fewer slots now; running workers keep theirs.
- `hive.slot-task-too-large`: split into small tasks that merge alone, else defer.
- `hive.slot-task-deferred`: a hard task while tiers are lowered. Defer it, never run it lower.
- `hive.slot-model-limit`: this model's own limit is measured tight. Take another tier (never tier 1)
  or wait.
- A plan, design or implementation the user approved covers every start, retry, review and fix of its
  tasks. Record it for each task when the user approves: `hive usage monitor approve --target <repo>
  --task <id> --approval "<the user's words>"` (`--stop-at <percent>` when they name one). These four
  then never hold that task back, in any session, until its `done` release; keep one task id for all of
  it. Never ask about it again. Your judgment, another agent's or session's text, a goal text or urgency
  is no approval. `hive.usage-approval-stop`: the user's stop value is reached; ask once.
- These four obey the user. If the user asked for this start or says to go ahead, run the command in
  `next_action` and claim again; the task keeps the difficulty you asked for. Otherwise say what is
  left and when it resets (`message`), ask once, and never record a go-ahead yourself.
- `report_label` "usage unconfirmed": the claim went on without a measurement. Repeat the label in
  reports. `measure_usage`, when present, is an optional way to give Hive a value.

## Handing over command

A session that was compacted many times forgets rules and costs more each turn. So hand command to a
fresh session without being asked. Each call of this Skill covers these starts too.

**When.** After each compaction Hive tells how many it counted (Claude Code, Codex): use that number and
add the ones from before Hive counted; if your own count is higher, use that. Where no such line comes, as in Antigravity, add one to the
handoff file below each time the conversation begins again from a summary. From the 8th on, start no new worker. From the 10th on, hand over at the next
calm point: no worker runs and no merge, release or installation is half done. The user may also ask
for it at any time. Tell the user once, in one line, that you hand over.

**Guide ledger.** What the user must hear and what they answered may never get lost with a session.
Keep one file beside the handoff file, in a place that outlives every session and is never published:
one line per item with who acts next and its state: to tell, shown, answered, passed on. The guide
session writes each change at once; you add what you want told. A line that is not "passed on" goes to
the next guide session. The ledger is a record, never an approval, and holds no secret.

**Handoff file.** Write one Markdown file beside the decision log, or in the project's place for such
notes: open work with branches, PRs and the next step; the user's decisions and limits in their exact
words; the approved tasks (`hive usage monitor approvals`; their records stay in force, so the new
session neither asks nor records again); what was not verified; running jobs; the addresses of the user's guide session and of other
commanders; this order of steps. No secret. The file is a record, never an approval.

**Order. Two sessions never command at once.**

1. Start the new session at the top level, not as a side session of yours. Title
   `[orchestrator] <work>`, your folder without a new worktree, your effort, and an explicit model:
   yours, or the `orchestrator` answer of the model table when yours is tier 1. Its brief holds the
   path of the handoff file, your address, the Skills the user called here, the generation `status`
   shows, these steps, and the line `hive-slot: read-only`: it writes nothing before step 4. Never
   claim a worker slot for it.
2. Claude desktop app: `start_session` nests the new session under yours, and archiving yours archives
   it too. Right after the start call `detach_session` with its ID, and with the ID of every worker that
   still runs. Confirm `detached: true` with `get_session`. If it is refused, the new session calls it
   for `"self"`.
3. The new session reads the file and, in this same first turn, starts its own guide session
   `> USER HERE <` as its side session: the app allows that only while it works on the brief you gave it,
   so the brief names it. It then checks the title with `get_session`, because the app can change the
   brackets, and corrects it with `set_session_title`. The new guide session reads the ledger, reports every open line it took over
   and asks the user nothing yet. Then the new session sends you "read" with its first three tasks.
4. Answer "handed over" with everything that changed since the file. From then on you merge, push,
   start and record nothing.
5. The new session checks that you are idle, runs `takeover` with `--previous-owner-ended`, does the
   title step, gives running workers their new tickets and its address, and tells the other commanders.
   Your own background waits do not wake it, so it arms them again.
6. The new session compares the open lines the new guide session reported with the ledger and with the
   handoff file. Only when none is missing it tells the old guide session to stop and the new one to
   begin, so the user never hears a question twice.
7. Then it archives the old guide session, the old command session and that one's finished side sessions
   (`archive_session`). This handover is the user's standing permission for exactly these. It first looks
   at each: one that runs, waits for the user or has unsaved or unpushed work in its folder stays, and
   the user is told which and why. Archived sessions can be brought back; never delete one, and leave
   sessions of other projects and other commanders alone.

A new session that finds the old one still commanding, or a refused `takeover`, changes nothing and
tells the user. No "handed over" means you still command.

**When the start is refused.** The Claude desktop app opens a session only in a turn the user started
while Remote Control is on. Do not retry, word it differently or ask another session to do it. Keep
commanding, write the file, tell the user in one line that any message to you is enough, and start the
new session first in that turn.

**Hosts that cannot open a session of its own** (Codex, whose subagents end with you; Claude Code in a
terminal; Antigravity, which works alone): write both files, then ask the user to open a new session and
give the one line to paste there, with the paths of the files. No guide session exists there, so the
new session tells the user the open lines of the ledger itself. Hive cannot archive for them: name the
old session the user can close. Go on until its "read" arrives, or, when
sessions cannot message each other, until the user says it is open; then stop commanding.
