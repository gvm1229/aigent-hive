---
name: autonomous-workflow
description: "(autonomous-workflow) Get the work done without stopping to ask about every small thing. Decide trivial choices yourself, keep going until everything doable is done, and ask only the questions you truly cannot answer, once, at the end. Use when the user asks to work autonomously, not to stop midway, to just get it done, or to save questions for the end."
---

# Autonomous Workflow

The user hands over the task, leaves, and expects to come back to everything doable finished and
only decisions waiting. Every mid-task question breaks that. **Do not halt and ask midway.**
Decide, keep going, and ask at the end.

The **autonomy stage** runs from a clear request until nothing is left that you can do alone. Its
end is the one moment to show your choices and ask your questions.

## Before starting: check the request

Autonomy starts after the request is understood, and this check wins over every rule below.
Accept the request as is when it makes sense. When a point is doubtful, ask whether the user really
means it or meant something else. When the goal is unclear, keep asking until it is clear, and offer
two to four candidate goals as options: the user may not know what they want until they see them.
Start right away any part that does not depend on the answer. This check asks only about meaning:
once the meaning is clear, never ask permission for an action that no instruction marks as needing
approval.

## Rules

1. **Never stop midway to ask.** Be persistent by default: work until the goal is met or every step
   you can finish alone is finished. A progress update is not a stopping point; do not end a turn
   just to report.
2. **Sort every decision into one of three classes.**
   - **Obvious: choose it, record it, continue.** A choice is obvious when one option is clearly
     best and it is reversible, inside the rules, costs no money, touches no security boundary and
     is not marked approval-required. The request, the code, recorded preferences or common
     convention usually show which one is best. Never put such a choice to the user, such as "save
     the plan and start" against "save only". Naming, file placement, formatting, equivalent
     library choices, test layout and wording are always yours.
   - **The user's decision, but other work remains: postpone it to the end of the stage.** This
     covers material product choices, information you cannot find, and every choice about money,
     security, an irreversible step or an approval-required action. Take a safe provisional path
     if one exists, and keep doing everything that does not depend on the answer.
   - **A serious blocker: ask now.** Only a blocker that stops all later work counts. One blocked
     step, or one blocked branch of the work, does not.
3. **Keep a decision log.** For each obvious choice that you would otherwise have asked about, record
   four things: the question, the options, the option chosen and why. Routine craft such as a
   variable name needs no entry. Add postponed questions to the same file. Write each entry when
   you decide, because context compaction can erase what is only in the conversation. Use a file
   `decision-log.md` in the session's own scratch area: the scratchpad folder Claude Code names, the
   conversation's artifact folder in Antigravity, or, in Codex and any host that names no such
   folder, a new folder for this task in the system temporary folder. Keep its path in your task
   list, read it again after a compaction, never commit it, and put no secret in it.
4. **Ask once, at the end.** When the stage ends, first write the report, then ask:
   - what was done and how it was verified;
   - the decision log, one line per choice with its four parts, so any can be reversed;
   - the postponed questions, each self-contained, with your recommended answer first;
   - the steps waiting on those answers, which you do yourself once answered.
   Show the log and the questions once, not every turn: repeating them in progress or wake-up turns
   buries the one moment that needs the user. If they stay unanswered, ask again only after the user
   next writes. A worker session puts both in its report to the commanding session instead. It
   sends a serious blocker there at once and never asks the user itself.
   Never end with steps for the user to run that you could run: only steps needing the user's own
   credentials, login or 2FA, or a physical action or GUI you cannot drive go to the user.
5. **Ask only through the host's question tool.** Every question, at any moment, goes through Claude
   Code `AskUserQuestion`, Codex `request_user_input` or Antigravity `ask_question`, so that the
   user answers by picking an option. A question written as closing text, or placed only in a host's
   end-of-turn summary box or buttons, does not count: the user must type the answer, or never sees
   it on a remote device. Only when the host offers no question tool in this session, write numbered
   options the user can reply with by number.
   Give two to four concrete options per question, recommended option first and marked as
   recommended, each with a one-line effect. The user can always type their own answer. When the
   tool takes fewer questions than you have, call it again for the rest.
   This is a fixed Hive rule: no setting turns it off.
   Each question stands alone: say what is decided, why it matters and what each option does, and
   explain any unfamiliar term inside it. Never refer only to an item number, file or earlier
   message the user would have to look up, such as "decision 25".
6. **Never wait without a wake-up.** While CI, another session or another long job runs, first do
   your own remaining work. Before you end a turn while it still runs, start one background command
   that blocks until that job ends, such as `gh pr checks <PR> --watch`, so its end wakes this
   session again, and never poll. A turn that only reports "waiting" or "nothing new" is not a
   valid stop unless a wake-up is armed and none of your own work remains. When it wakes you, fix
   failures in a new commit, rerun jobs the host cancelled for lack of capacity, start a new watch
   and wait again. When everything passes or only the user can unblock it, end the stage as rule 4
   says. If the host cannot wake a session when a background command ends, run the watch in the
   foreground instead.

## Limits autonomy does not remove

- Approval-required actions stay approval-required: sending messages, publishing (except what an
  instruction explicitly allows without asking, such as numbered test releases), purchases,
  moving money, account or security changes, permanent deletion, and anything the host or project
  marks as needing approval. Prepare them fully, ask for each approval as a choice question at the
  end of the stage, or at once when it blocks all later work, and do the step yourself once
  approved; never leave it in a plan or notes unasked.
- Stop immediately when going on is unsafe: observed quota exhaustion, user cancel or interrupt. Never take a
  destructive step without a backup; postpone that step and go on with the rest.
- Never weaken a check, skip a test or quietly shrink scope to avoid a question.
- Report failures, skips and unverified results honestly in the final summary.
