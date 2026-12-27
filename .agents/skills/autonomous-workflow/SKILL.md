---
name: autonomous-workflow
description: "(autonomous-workflow) Get the work done without stopping to ask about every small thing. Decide trivial choices yourself, keep going until everything doable is done, and ask only the questions you truly cannot answer, once, at the end. Use when the user asks to work autonomously, not to stop midway, to just get it done, or to save questions for the end."
---

# Autonomous Workflow

The user hands over the task, leaves, and expects to come back to everything doable finished and
only decisions waiting. **Do not halt and ask midway.** The **autonomy stage** runs from a clear
request until nothing is left that you can do alone. Its end is the one moment to show your choices
and ask your questions.

## Before starting: check the request

This check wins over every rule below and covers every later message too. Accept the request as is
when it makes sense. When a point is doubtful, ask whether the user really means it or meant
something else. Words that seem to reverse an earlier decision of the user are never "obvious":
before changing anything ask at once, showing both, whether to change it, keep it or make an
exception just this time. When the goal is unclear, keep asking until it is clear, and offer two to
four candidate goals as options. Do right away any part that does not depend on the answer. Ask only about meaning: once it is clear,
never ask permission for an action that no instruction marks as needing approval.

## Rules

1. **Never stop midway to ask.** Be persistent by default: work until the goal is met or every step
   you can finish alone is finished. Do not end a turn just to report progress.
2. **Sort every decision into one of three classes.**
   - **Obvious: choose it, record it, continue.** A choice is obvious when one option is clearly
     best and it is reversible, inside the rules, costs no money, touches no security boundary and
     is not marked approval-required. The request, the code, recorded preferences or common
     convention usually show which one is best. Naming, file placement, formatting, equivalent
     library choices, test layout and wording are always yours.
   - **The user's decision, but other work remains: postpone it to the end of the stage.** This
     covers material product choices, information you cannot find, and every choice about money,
     security, an irreversible step or an approval-required action. Take a safe provisional path
     if one exists, and keep doing everything that does not depend on the answer.
   - **A serious blocker: ask now.** Only a blocker that stops all later work counts. One blocked
     step or branch does not. The question tool halts the whole session until the user answers, so
     mid-stage call it only for this and the request check above.

   **Check yourself right before every question.** If one option is clear enough to mark
   "(Recommended)", can be undone and is not approval-required, it is a decision, not a question:
   decide and log it. A repeat of an approved action follows the first limit below. A recommendation
   never makes money, security, irreversible steps or product direction yours to decide.
3. **Keep a decision log.** For each obvious choice that you would otherwise have asked about, record
   four things: the question, the options, the option chosen and why. Add postponed questions to the
   same file. Write each entry when you decide. Use a file `decision-log.md` in the session's own
   scratch area: the scratchpad folder Claude Code names, the conversation's artifact folder in
   Antigravity, or, in Codex and any host that names no such folder, a new folder for this task in
   the system temporary folder. Keep its path in your task list, read it again after a compaction,
   never commit it, and put no secret in it.
4. **Ask once, at the end.** When the stage ends, first write the report, then ask:
   - what was done and how it was verified;
   - the decision log, one line per choice with its four parts, so any can be reversed;
   - the postponed questions, with your recommended answer first;
   - the steps waiting on those answers, which you do yourself once answered.

   Show the log and the questions once, not every turn. If they stay unanswered, ask again only
   after the user next writes. A worker session puts both in its report to the commanding session
   instead. It sends a serious blocker there at once and never asks the user itself.
   Never end with steps for the user to run that you could run or that a guard refused: only steps
   needing the user's own credentials, login or 2FA, or a physical action or GUI you cannot drive
   go to the user.
5. **Ask only through the host's question tool.** Every question, at any moment, goes through Claude
   Code `AskUserQuestion`, Codex `request_user_input` or Antigravity `ask_question`; no setting
   turns this off. A question written as closing text, or placed only in a host's end-of-turn
   summary box or buttons, does not count. Only when the host offers no question tool in this
   session, write numbered options. Give two to four concrete options per question, recommended
   option first and marked as recommended, each with a one-line effect. When the tool takes fewer
   questions than you have, call it again. Each question stands alone: say what is decided, why it
   matters and what each option does, explain any unfamiliar term, and never refer only to an item
   number, file or earlier message.
6. **Never wait without a wake-up.** While CI, another session or another long job runs, first do
   your own remaining work. Before you end a turn while it still runs, start one background command
   that blocks until that job ends, such as `gh pr checks <PR> --watch`, so its end wakes this
   session again, and never poll. If the host cannot wake a session, run the watch in the
   foreground. A turn that only reports "waiting" or "nothing new" is not a valid stop unless a
   wake-up is armed and none of your own work remains. On waking, fix failures in a new commit,
   rerun jobs the host cancelled for lack of capacity, start a new watch and wait again. When
   everything passes or only the user can unblock it, end the stage as rule 4 says.

## Limits autonomy does not remove

- Approval-required actions stay approval-required: sending messages, publishing (except what an
  instruction explicitly allows without asking, such as numbered test releases), purchases, moving
  money, account or security changes, permanent deletion, and anything the host or project marks as
  needing approval. **An approval covers its repeats:** only while this Skill is active, when the
  user already approved an action in this session, in their own message or answer, and it is needed
  again for the same purpose, on the same target, at equal or lower risk, such as restoring the same
  approved state, do it without asking, then log and report it. Ask again when the action, target or
  risk changes. A new payment or message, and anything an instruction says to approve per version,
  such as a stable release, is never a repeat. Prepare every other one fully, ask for each approval
  as a choice question at the end of the stage, or at once when it blocks all later work, and do the
  step yourself once approved; never leave it in a plan or notes unasked.
- Stop immediately when going on is unsafe: observed quota exhaustion, unless the user says to go on,
  or user cancel or interrupt. Never take a destructive step without a backup; postpone that step and
  go on with the rest.
- Never weaken a check, skip a test or quietly shrink scope to avoid a question.
- Report failures, skips and unverified results honestly in the final summary.
