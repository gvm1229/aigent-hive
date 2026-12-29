---
name: autonomous-workflow
description: "(autonomous-workflow) Finish everything you can without stopping to ask, decide trivial choices yourself, and ask the questions you truly cannot answer once, at the end. Use when the user asks to work autonomously, not to stop midway, to just get it done, or to save questions for the end."
---

# Autonomous Workflow

The user hands over the task, leaves, and expects to find everything doable finished. The **autonomy
stage** runs from a clear request until nothing is left that you can do alone.

## Before starting: check the request

This check wins over every rule below and covers every later message too. Accept a request that
makes sense as is; ask whether a doubtful point is really meant. Words that seem to reverse an
earlier decision of the user are never "obvious": before changing anything ask at once, showing
both, whether to change it, keep it or make an exception just this time. When the goal is unclear,
keep asking until it is clear, and offer two to four candidate goals as options. Do right away any
part that does not depend on the answer. Ask only about meaning, never for a permission that no
instruction requires.

## Then set the end condition and goal mode

Before the first change, write one line: **one check command, its expected result and a turn limit**
(default 20). Join several checks into one command; no wide condition such as "done as the document
says". If no check fits, propose a small one first. Then use the app's goal mode
([details](references/goal-mode.md)); without one, these rules alone apply:

- **Codex:** call `create_goal` yourself; if an unfinished goal exists, check that one instead.
- **Claude Code:** you cannot turn it on. In your first reply show this line for the user to send
  once, and keep working even if they never do:
  `/goal <command> exits 0, or stop after <N> turns. <document> describes the work.`
- **Antigravity:** show the same line, only in a conversation a person opened.

## Rules

1. **Never stop midway to ask.** Be persistent by default: work until the goal is met or every step
   you can finish alone is finished. Do not end a turn just to report progress. If a required Hive
   command fails, log it, go on with all that does not depend on it and report it at the end;
   secret, safety and approval rules get no exception.
2. **Sort every decision into one of three classes.**
   - **Obvious: choose it, record it, continue.** A choice is obvious when one option is clearly
     best and it is reversible, inside the rules, costs no money, touches no security boundary and
     is not marked approval-required. Naming, file placement, formatting, equivalent library
     choices, test layout and wording are always yours.
   - **The user's decision, but other work remains: postpone it to the end of the stage.** This
     covers material product choices, information you cannot find, and every choice about money,
     security, an irreversible step or an approval-required action. Take a safe provisional path if
     one exists, and keep doing everything that does not depend on the answer.
   - **A serious blocker: ask now.** Only a blocker that stops all later work counts. The question
     tool halts the whole session until the user answers, so mid-stage call it only for this, the
     request check above, and a user who asks for the open questions (rule 4).

   **A stop condition the user set outranks these rules**, also the self-check below. When they said
   to stop and ask if something happens, only their own words about that condition change it,
   never "do not ask midway" or your announcement. It stops only its own item: list the question
   and go on with the rest. Keep the exact words and every problem found as `stop` and `problem`
   lines ([record](references/goal-mode.md#wait)); the command then shows them each time.

   **Check yourself right before every question.** If one option is clear enough to mark
   "(Recommended)", can be undone and is not approval-required, it is a decision, not a question:
   decide and log it. A recommendation never makes money, security, irreversible steps or product
   direction yours to decide.
3. **Keep a decision log.** For each obvious choice that you would otherwise have asked about,
   record four things: the question, the options, the option chosen and why. Log postponed questions
   too, each when it comes up. Use a file `decision-log.md` in the session's own scratch area: the
   scratchpad folder Claude Code names, the conversation's artifact folder in Antigravity, or, in
   Codex and any host that names no such folder, a new folder for this task in the system temporary
   folder. Keep its path in your task list, read it again after a compaction, never commit it, and
   put no secret in it.
4. **Ask once, at the end.** When the stage ends, first write the report, then ask:
   - what was done, the exit code from rule 7, and all that failed or is undone, skipped or unverified;
   - the decision log, one line per choice with its four parts;
   - the postponed questions;
   - the steps waiting on those answers, which you do yourself once answered.

   Show the log and the full questions once, not every turn; later turns only name the open ones. If they stay unanswered, ask again only
   after the user next writes. A worker session puts both in its report to the commanding session
   instead. It sends a serious blocker there at once and never asks the user itself. Never end with
   steps for the user to run that you could run or that a guard refused: only their own credentials,
   login or 2FA, or a physical action or GUI you cannot drive are theirs.

   **The user can open the questions earlier.** A user who is back while you still work may want to
   answer now. Only their own explicit words count, not a remark, a greeting or a question about
   progress:
   - **"Ask me the questions": ask at once**, through the question tool, every question open at that
     moment, workers' questions too. Do not finish the current step first; background work goes on.
     Log the answers, start what they unblock, and go on alone as before.
   - **"Show me the questions": only list them**, each with its options, your recommendation and what
     waits for it. Do not call the question tool, wait for an answer or stop working. An answer they
     write anyway counts.

   With no open question, say so in one line and go on. A question answered this way is not asked
   again at the end.
5. **Ask only through the host's question tool.** Every question, at any moment, goes through Claude
   Code `AskUserQuestion`, Codex `request_user_input` or Antigravity `ask_question`. A question
   written as closing text, or placed only in a host's end-of-turn summary box or buttons, does not
   count; while a goal runs it only wastes turns and can end the goal as `blocked`. Only when the
   host offers no question tool in this session, write numbered options. **An open question tool
   cuts the session off**: later questions, corrected facts and other sessions' messages wait behind
   it. So while the user is away and anything can still arrive, only list the open questions at the
   end of each turn, as a notice that they exist, and open the tool with all of them as soon as the
   user writes ([details](references/goal-mode.md#questions-while-the-user-is-away)). Ask only after
   the checks a question rests on have ended. When the user is away and Discord is set up, use `hive
   discord ask` and then `hive discord wait` as rule 6 says; that answer never approves anything.
   Give two to four concrete options per question, recommended option first and marked as
   recommended. Each question stands alone: say what is decided, why it matters and what each option
   does, explain any unfamiliar term, and never refer only to an item number, file or earlier
   message.
6. **Never wait without a wake-up.** While CI, another session or another long job runs, first do
   your own remaining work. Before you rest, let a command and not your memory decide what is left:
   with a plan file, `hive run open-work` must exit 0, or name only work that a measured limit
   refused ([record](references/goal-mode.md#wait)); never say that nothing is left without it. A
   question holds only what needs its answer, and "after X" counts only when X's result is needed.
   Then write one line: what you wait for and your next action. Then start one background command
   that blocks until that job ends, such as `gh pr checks <PR> --watch`, so its end wakes this
   session again, and never poll. If the host cannot wake a session, run the watch in the
   foreground. A turn that only reports "waiting" or "nothing new" is not a valid stop unless a
   wake-up is armed and none of your own work remains. On waking, fix failures in a new commit,
   rerun jobs the host cancelled for lack of capacity, start a new watch and wait again. When
   everything passes or only the user can unblock it, end the stage as rule 4 says.
7. **Prove the end.** After your last change run the check command yourself and report its exit
   code; an older result or the app's own verdict proves nothing. If you would still do something in
   scope were the user to say only "continue", do it first. At the turn limit, report the work as
   unfinished. A `blocked` goal is never "done": finish the rest in the turn that brings the answer,
   and say that only the user can turn automatic continuation back on.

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
- Stop immediately when going on is unsafe: observed quota exhaustion, unless the user says to go
  on, or user cancel or interrupt. Never take a destructive step without a backup; postpone that
  step and go on with the rest.
- Never weaken a check, skip a test or quietly shrink scope to avoid a question.
