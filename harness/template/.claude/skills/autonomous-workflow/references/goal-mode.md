# Goal mode

How `autonomous-workflow` uses the app's own goal mode. The app keeps starting turns; this Skill
decides what "done" means and proves it. "Seen in a run" and "documented" below are as of
2026-12-28. Never promise the user something marked unconfirmed.

## Write the end condition

One command that exits 0 only when the work is done, and a turn limit. The app's judge reads the
conversation only and runs nothing, so run the command where its result shows.

- Several checks: put them in one script or one test command, so that there is one exit code.
- Turn limit: 20 unless the task clearly needs fewer or more. In the line, write the number.
- No check fits: propose a small one, such as a short script that looks for the wanted result, and
  write it first. It must fail before the work and pass after it. Choosing it is yours; log it.
- `<document>` names where the work is described. It is no condition. Without one, leave that
  sentence out.
- No secret in the command or the line.

Good:

- `/goal python check.py exits 0, or stop after 20 turns. TASK.md describes the work.`
- `/goal npm test exits 0, or stop after 8 turns.`

Bad, because the judge must weigh more than one result. In one run the check passed, but the judge
went on refusing over rules in the document until the app paused the goal after 9 blocked turns:

- `/goal TASK.md is done and python check.py exits 0`
- `/goal npm test exits 0 and npm run lint exits 0, or stop after 20 turns.`
- `/goal everything in PLAN.md follows the rules, or stop after 20 turns.`

## Turn it on

A worker session shows no line to anyone: the check in its brief is its end condition.

| App | How | Limits |
| --- | --- | --- |
| Codex | Call `create_goal` with the line without `/goal`. Set no token budget the user did not ask for | It fails while an unfinished goal exists: read that one with `get_goal`. Same work: go on with it. Other work: leave it, never mark it complete to make room, and use the Skill rules alone. `/goal` written as text in a `codex exec` prompt starts nothing |
| Claude Code | The user sends the line once | You have no tool for it, the Skill tool refuses it, and the line in your own text or in a Skill starts nothing. Seen in a run in the terminal only; the desktop app is documented but unconfirmed. A new line replaces the active goal |
| Antigravity | The user sends the line once, in a conversation a person opened | Documented only, never seen in a run. No documented way for you to start it. A new goal cancels the active one |

Goal mode changes no permission: an approval prompt still waits for the user, and every approval
rule of the Skill stays.

## While it is on

- A question tool call holds the turn open (seen in Claude Code). A question in plain text does not:
  Codex spent two more turns on it and then set the goal to `blocked`.
- Codex `blocked` means unfinished, even when `codex exec` exits 0. The user's answer does not turn
  automatic continuation back on, so finish the rest in that same turn. Only the user can resume the
  goal.
- Claude Code ends a goal at its turn limit too. "Goal ended by its own stop rule" means the work may
  be unfinished: report what is left.
- A usage limit stops or pauses the goal. That it goes on by itself after the reset is unconfirmed.

## Wait

First let the command decide whether something is left to do:
`hive run open-work --plan <file or folder> --record <file>`. Every open plan item is ready unless your
record names a condition that the command can check. Without options it prints the grammar:

- `- <id>: waits <condition> | <note>`, with another open `<id>`, `pr:<number>`, `tag:<name>`,
  `worker:<task>`, `question:<name>` or `until:<UTC time>` (a job it cannot see; two hours, one
  extension). Give work you put off a line too: words alone leave it ready.
- `- question <name> since <UTC time>: <text>`: delete it when the answer arrives.
- `- stop <id>: "<the user's exact words>"`, `- problem <id>: <what was found>` for every problem on such
  an item before you touch it, and `- settled <id>: "<the user's answer>"`. Once a stop condition is
  met, the command fails until an open question holds the item.

Exit 0: nothing is ready. Rest without it only when all that is left needs a worker or a host start that
was refused in this wake, or could not be checked; work you can do yourself is never refused. `pr:` only
means that the pull request is open: look at its checks yourself before a rest. Exit 5: start what it names as ready, ask what it says to ask, and correct
what it could not read or check. In Claude Code and Codex a hook repeats this check at the end of each
turn; when the user tells you to stop or only wants an answer, run `hive run open-work --off --reason "<their words>"` and end,
and never use `--off` for any other reason. After an answer only, run the check again when you next wake. Go through the items by hand only when the command does not exist or
crashes, and say so.

Then write the line: what you wait for and the next action.

| App | Wait with |
| --- | --- |
| Claude Code | A background command that ends with the job, or `/loop` when no command can wait for it |
| Codex | A foreground command that blocks until the job ends |
| Antigravity | Only the waiting the app itself offers |

## Questions while the user is away

Seen in the Claude desktop app: while a question tool was open, messages from other sessions arrived
only after the answer, seven hours later. Codex and Antigravity: not tested; treat them the same.

- The user wrote in this turn, or asked for the questions: use the question tool.
- The user is away and a job, a worker, another session or another question can still arrive: list all
  open questions at the end of the turn as a notice. The host's end-of-turn buttons may carry it. When
  the user next writes, correct the list first and ask all of it in one tool call.
- The user is away and nothing can arrive any more: the question tool may stay open.
- A changed fact changes the question. Confirm an answer to old facts once before you act on it.

## End

Run the check command after the last change, even when the app says the goal is met, and report the
command, its exit code and what is not done. At the turn limit with the check still failing, the
report starts with "unfinished".
