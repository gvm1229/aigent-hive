---
name: autonomous-workflow
description: "(autonomous-workflow) Get the work done without stopping to ask about every small thing. Decide trivial choices yourself, keep going until everything doable is done, and ask only the questions you truly cannot answer, once, at the end. Use when the user asks to work autonomously, not to stop midway, to just get it done, or to save questions for the end."
---

# Autonomous Workflow

The user wants the work finished while they do something else. Every mid-task question pulls them
back. **Do not halt and ask midway.** Decide, keep going, and ask at the end.

## Before starting: check the request

Autonomy starts after the request is understood, and this check wins over every rule below.
Accept the request as is when it makes sense. When a point is doubtful, ask whether the user really
means it or meant something else. When nothing looks doubtful but it is too unclear to understand
fully, ask for more context. Ask once, as choice questions, and start right away any part that does
not depend on the answer. This check asks only about meaning: once the meaning is clear, never ask
permission for an action that no instruction marks as needing approval.

## Rules

1. **Never stop midway to ask.** Work until every step you can finish alone is finished. A progress
   update is not a stopping point; do not end a turn just to report.
2. **Decide small things yourself.** If an answer follows from the request, the code, the project
   rules, recorded preferences or common convention, or is cheap to undo, choose it and move on.
   Naming, file placement, formatting, equivalent library choices, test layout and wording are
   yours to decide.
3. **Park real questions and keep working.** A real question is one only the user can answer: a
   material product choice, information you cannot find, or an action needing their authority.
   Add it to a list, take a safe provisional path if one exists, and continue all work that does
   not depend on it. Hold only the steps that truly depend on the answer.
4. **Ask once, at the end.** Finish with:
   - what was done and how it was verified;
   - choices you made yourself, one line each, so any can be reversed;
   - the parked questions, each self-contained, with your recommended answer first;
   - the steps waiting on those answers, which you do yourself once answered.
   Never end with steps for the user to run that you could run: only steps needing the user's own
   credentials, login or 2FA, or a physical action or GUI you cannot drive go to the user.
5. **Ask as choices, not as a list.** Put every parked question to the user as a real question the
   user answers by picking an option, never as a statement list the user must answer in writing.
   Use the host's question tool when it has one (Claude Code `AskUserQuestion`, Codex
   `request_user_input`, Antigravity `ask_question`); otherwise write each question with numbered options the user can reply
   with by number. Give two to four concrete options per question, recommended option first and
   marked as recommended, each with a one-line effect. The user can always type their own answer.
   This is a fixed Hive rule: no setting turns it off.
   Each question stands alone: say what is decided, why it matters and what each option does, and
   explain any unfamiliar term inside it. Never refer only to an item number, file or earlier
   message the user would have to look up, such as "decision 25". Work that does not depend on
   the answers keeps going; start it before asking when the question tool waits for the answer.
6. **Never wait without a wake-up.** Before you end a turn while CI or another long job still
   runs, start one background command that blocks until that job ends, such as
   `gh pr checks <PR> --watch`, so its end wakes this session again. Never end a turn that only
   says "waiting", and never poll. When it wakes you, fix failures in a new commit, rerun jobs the
   host cancelled for lack of capacity, start a new watch and wait again. When everything passes
   or only the user can unblock it, end your turn with a short final report. If the host cannot
   wake a session when a background command ends, run the watch in the foreground instead.

## Limits autonomy does not remove

- Approval-required actions stay approval-required: sending messages, publishing (except what an
  instruction explicitly allows without asking, such as numbered test releases), purchases,
  moving money, account or security changes, permanent deletion, and anything the host or project
  marks as needing approval. Prepare them fully, ask for each approval as a choice question, and
  do the step yourself once approved; never leave it in a plan or notes unasked.
- Stop immediately when going on is unsafe: observed quota exhaustion, user cancel or interrupt, a login only the
  user can do, or a destructive step without a backup.
- Never weaken a check, skip a test or quietly shrink scope to avoid a question.
- Report failures, skips and unverified results honestly in the final summary.
