---
name: orchestrator-cloud
description: "(orchestrator-cloud) The orchestrator Skill with one difference: a task that can run in the cloud goes to a cloud worker session, and only a task that needs this computer goes to a local worker. Every other rule is read from orchestrator. Use only when the user explicitly calls orchestrator-cloud or asks for cloud workers in the current message; never infer it from parallel work, speed, or a large backlog."
---
# Orchestrator (cloud)
Read [orchestrator](../orchestrator/SKILL.md) now and follow every section there as written:
"1. Role check and when this applies", "2. What you do yourself", "3. Models", "4. Brief",
"5. Slots and ledger", "6. Retries and documents" and "7. Other Skills, loops and boundaries".
This Skill repeats none of those rules, so it cannot fall behind them. It adds only where a worker
starts. If a line here seems to disagree with orchestrator on anything else, orchestrator wins.

The one difference, in the same words as in orchestrator: orchestrator and orchestrator-cloud
differ in one thing only: orchestrator gives every task to a local worker; orchestrator-cloud gives
each task that can run in the cloud to a cloud worker.

## When this applies
- Start only when the user explicitly called `orchestrator-cloud` or asked for cloud workers in the
  current message. A request to orchestrate, to work in parallel or to hurry is not such a call.
  Reason: cloud work runs away from this computer and its checks, so only the user turns it on.
- The call covers this run only. The next orchestration request is local again.
- The role check of "1. Role check and when this applies" comes first: a worker starts no worker,
  local or cloud.

## Cloud first
- Ask of each task: does it need this computer? It does when it needs a build installed here, the
  real user settings or files outside the repository, a signed-in app or browser here, a device
  attached here, or a key kept offline.
- No: give it to a cloud worker (see Cloud launch).
- Yes: give it to a local worker in the same run, started exactly as orchestrator says, and tell
  the user the reason in a short line.
- Cloud and local workers share one slot record and one cap. Every start, cloud or local, first
  passes "5. Slots and ledger" and takes its model from "3. Models".

## Cloud launch
- Claude Code desktop: the host's new-session tool with a cloud target (`start_session` with
  `target: "cloud"`) and always a title that begins with `[cloud] `, so the user sees in the session
  list which work runs in the cloud. Pass the cloud environment the user or the project names; when
  several exist and none is named, ask which.
- A cloud session starts from a pushed branch or the repository's default branch, never from work
  that exists only here. Push what the task needs first. The brief names start branch and PR base.
- A cloud session, too, holds a single task: follow "6. Retries and documents".
- The top model tier is barred here as well. If the cloud start tool takes no model or ignores it,
  start nothing in the cloud, tell the user why and ask whether the task should run locally.
  The permit for a pre-stable review opens no cloud session; that reviewer runs locally.
- Task issue that a cloud agent picks up: only when the project gives that route. The issue body
  is the whole brief.
- Cloud scheduled task: only when the user asked for one. The brief names the schedule and its end.
- Codex: a cloud task only when the host reports a cloud task tool. Antigravity: no cloud worker.

## What a cloud worker cannot do

Write these into the brief of "4. Brief" for each cloud worker:

- It has no local `hive` program and no slot record. Its ticket is in the brief for the record
  only; it skips every `hive` step, and you do those steps for it: check its slot before the start
  and before the merge, and move its slot state yourself.
- It cannot reach this computer, so it leaves any step that needs it to you and names that step.
- A message may not reach it, and its report may never arrive. It posts each question, with options
  and its own pick, and its full report as PR comments, and goes on with a safe choice meanwhile. At
  every wake read the PR, its checks and comments yourself, never wait for a notice, and answer in a
  PR comment by "2. What you do yourself".
- It has no worktree here, so there is none to remove when its slot is freed.

## No cloud route
When no cloud tool exists, host policy blocks it, or the needed branch cannot be pushed, start
nothing in the cloud and tell the user why. Never fall back silently. Such a task then runs on a
local worker only when orchestrator allows a local worker for it now; say that it runs locally and
why. Otherwise it waits, and you report it as not started.
