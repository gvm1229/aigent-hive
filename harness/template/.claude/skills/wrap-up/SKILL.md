---
name: wrap-up
description: "(wrap-up) Close this session safely: start nothing new, let work that is already running finish, keep every result, and write a handoff another AI session can continue from, with a prompt to start it, and say whether the computer can be turned off. Use when the user asks to wrap up, close or hand off this session. Not for finishing all remaining work, a commit alone, or an ordinary final answer."
---

# Wrap Up

End this session so that another AI session can continue without reviewing or redoing its work.
Finish what is already running; never cut it off. Everything not yet started goes into the handoff.

Calling this Skill grants no new authority: approval-required actions stay approval-required.
Observed quota exhaustion outranks it unless the user says to go on: make no tool call, not even to
save a handoff; give a short notice only.

## 1. Stop starting new work

Start no new plan item, worker, loop pass or scheduled task. Work the user adds after the call goes
into the handoff, unless they say to do it first.

## 2. List what is still running

Check the host's own task, worker and terminal lists, not memory. Sort each item this session
started:

| Item | What to do |
| --- | --- |
| The step in progress, a build, test, install or migration | Let it finish and read its result |
| A worker or subagent | Let it finish its current task and report; give it no further task |
| Work that runs outside this session, such as CI | Leave it running; record its link, what a pass means and the next step |
| A server or watcher that never finishes by itself | Stop it through the host once nothing needs it and it holds no unsaved state; record how to start it again |
| Anything this session did not start, or whose owner is unclear | Never touch it; record it if it matters |

## 3. Finish the current unit

- The current unit is the smallest piece that leaves files consistent and checkable. Finish that
  unit, not the whole task list.
- Never stop, kill or time out a running task to close sooner. Before waiting on a long job, arm the
  wake-up the `autonomous-workflow` Skill describes, or wait in the foreground.
- A job that ends with this session makes closing unsafe until it finishes. Say what it is and what
  closing now would lose; only the user may choose to cut it off.
- A task that hangs or fails is not finished. Record the exact error and state; do not begin a new
  repair that is larger than the unit.

## 4. Check and keep the results

- Run the checks the finished unit needs. Report a failed, skipped or unrun check as exactly that.
- Look at `git status` in every worktree this session used. Commit, push or open a pull request only
  as the project rules and the user's authority allow, through the `ship` Skill when it is
  installed. Never discard, stash or overwrite changes to get a clean state; when they cannot be
  committed, record the folder, the files and the reason.
- Leave other sessions' changes alone.

## 5. Close only what is finished

Close a worker, terminal or temporary worktree only when this session owns it, its work is finished,
its report has been read, and its results are saved. Keep anything else open and record it. When
this session leads workers, the `orchestrator` Skill's slot rules still apply: free a slot only as
they allow, and record held slots for the next leader.

## 6. Write the handoff

Write for a session that has seen nothing of this conversation. Write the handoff text and the
pointer's `--summary` and `--next` in the user's language; keep only commands, paths and identifiers
as they are. A project document that has its own language rule follows that rule. Include only the
parts that apply:

1. Goal, and what is finished, with the evidence.
2. Unfinished work, and the exact point where it stopped.
3. Failed, skipped or unverified checks.
4. Still running: what, where, how to check it, and what to do with the result.
5. Where the work is: folder, branch, commit, pull request, uncommitted files.
6. Decisions and their reasons, including approaches that failed and must not be tried again.
7. Questions and approvals waiting for the user.
8. The first next step, concrete enough to start at once.

Save it in this order:

- The full text goes into the handoff or state document the project already uses, updated in place.
  With no such document, put the full text in the prompt from section 8, once, and create no new file
  unless the user asks for one. Inside that prompt the text follows the prompt's language (section 8).
- An existing Hive run also gets its checkpoint through the `athena` Skill's checkpoint reference.
- Last, after any commit, save the short pointer that a new session in the same folder receives
  automatically:

  ```text
  hive run auto-handoff save --target <folder> --summary <text> --next <text> --output json
  ```

  Add `--task` and `--pull-request` when they exist. Each text holds at most 500 characters and no
  absolute path, so name the full document by its project-relative path. Run it once per worktree
  that still holds work. If the command is missing or fails, say so and rely on the full text.

The pointer stays on this computer. When the work continues on another computer, the document and
the commits must be pushed; say so if they are not. Never write secrets, raw conversation or tool
output into a handoff. A lasting fact or preference goes through `knowledge-capture`, not here.

## 7. Give one verdict

Re-check the running list and `git status`, then give exactly one of these, in the user's language:

- **Safe to close:** nothing that needs this session is running, and every result is saved.
- **Not safe to close yet:** name each blocker, what closing now would lose, and what ends the wait.

Add the handoff location and the first next step. Do not close or archive this session yourself
unless the user asks. After the verdict, start no other work; only the prompt and the
power-off notice below follow.

## 8. Give the user a prompt for the next session

Give every wrap-up one copy-ready prompt in a fenced code block, which the user sends as the first
message of a new session. Only the notice from section 9 follows it. Give it with either verdict;
when it is not yet safe to close, say above it what to wait for before sending it.

- Write the prompt in English unless the user asks for another language, also when it carries the
  full handoff. The rest of the reply stays in the user's language.
- Make it work without this conversation: the project and its folder, the handoff document and its
  branch when that is not merged yet, the first next step, work still running and who owns it, and
  the limits and deadlines that still apply.
- Tell the new session to check the recorded state first, because it may have changed since.
- Keep it short: point to the handoff document instead of repeating it. Only when no document holds
  the handoff does the prompt carry the full text.
- The prompt grants no new authority. Name each approval that is still missing as missing. Include
  no secret and no raw conversation.

## 9. Say whether the computer can be turned off

End every wrap-up with this notice, after the prompt. Nothing follows it. Section 7 answers for this
session; this notice answers for the whole computer the user is at. The user may act on it at once,
so check again right before the reply. Only look: never message, stop or close another session.

| What you find | Effect |
| --- | --- |
| This session has a job running on this computer, or a result that is not saved | Not yet |
| Another AI session or worker on this computer is working, by the host's session list | Not yet; name it |
| A needed result exists only in a temporary folder that a restart may clear | Save it first, otherwise not yet |
| Another session only waits for the user's answer | No blocker; name it |
| Work that runs elsewhere, such as CI or a cloud session | No blocker; say that it continues |
| A scheduled run on this computer | No blocker, unless missing its time loses something that cannot be redone; give its time |
| The host cannot show other sessions, or this session runs on another computer | Check first; say what to look at |
| Scheduled runs cannot be listed, another AI app is open whose sessions you cannot see, or any check failed or did not run | Check first; say what to look at |

When several rows apply, "not yet" wins over "check first", and either one wins over yes.

Write this whole notice, banner included, in the user's language; keep only commands, paths and
identifiers as they are. Start with exactly one of these banners. Each `<...>` gives the meaning, not
the wording: replace it with one short sentence in the user's language and never print it as it
stands. Red means yes and nothing else, so that the user can spot it; never use red for the other two.

```text
🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴

# 🔴 <yes: the PC can be turned off now> 🔴

🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴
```

- `# 🟡 <not yet: keep the PC on> 🟡`: name each blocker, what turning it off now would lose, and
  how the user can see that it has finished.
- `# 🟡 <check first, then turn off the PC> 🟡`: name what you could not see and where to look.

Print the banner as normal text, not in a code block. Below it, in a few short lines, give only what
applies: what you checked, what continues while the computer is off, and what waits until it is on
again, with the time and any deadline. Speak only for AI work; do not claim that other programs are
saved. Never answer yes from memory or a guess.
