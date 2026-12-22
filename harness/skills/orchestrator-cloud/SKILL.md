---
name: orchestrator-cloud
description: "(orchestrator-cloud) Command worker sessions that run in the cloud: give each independent task to a cloud session or a task issue a cloud agent picks up, under the same worker cap, slot record, model table, usage protection and merge review as orchestrator. Use only when the user explicitly calls orchestrator-cloud or asks for cloud workers in the current message; never infer it from parallel work, speed, or a large backlog."
---

# Orchestrator (cloud)

This is the orchestrator Skill with one change: workers run in the cloud, not on this computer.
Read [orchestrator](../orchestrator/SKILL.md) and follow every section there; only the launch place
below differs. Hive keeps the slot record, the model table and the usage decision; it delivers no
run and claims no receipt or exactly-once launch.

## 1. When this applies

1. Start only when the user explicitly called `orchestrator-cloud` or asked for cloud workers in the
   current message. Orchestration, parallel work or "hurry" alone use `orchestrator`, which keeps
   workers local. Reason: cloud work runs away from this computer and its checks, so only the user
   turns it on.
2. The request covers this run only; the next orchestration request is local again unless the user
   calls this Skill again.
3. Role check as in orchestrator: a worker never launches workers, local or cloud.

## 2. Launch place

- Claude Code desktop: start each worker with the host's new-session tool and a cloud target
  (`start_session` with `target: "cloud"`). A cloud session starts from a pushed branch or the
  repository's default branch: push first and name the branch in the brief.
- A task issue a cloud agent picks up, only when the project gives that route; the issue carries
  the whole brief.
- A cloud scheduled task only when the user asked for a scheduled run; the brief names its schedule
  and when it stops.
- Codex: cloud tasks only when the host reports a cloud task tool. Antigravity works alone and
  reports `terms-unverified`.
- No cloud tool, no pushed branch, or host policy blocks it: launch nothing in the cloud, say why,
  and ask whether to run the same tasks locally with `orchestrator`. Never fall back silently.

## 3. Same rules as orchestrator

- Slots: `hive session slot claim` before every launch and `confirm-launch` after it, under the
  same worker cap. Cloud and local workers share one slot record and one cap.
- Usage protection: the same `claim` decisions, refusals and lowered tiers; cloud sessions spend the
  same plan. On `hive.usage-relay-required`, `get_usage` and `hive usage relay` come before the next `claim`.
- Models: `hive roster models` per task; pass its model and effort where the cloud tool takes one,
  and say so when it does not.
- Brief: the orchestrator brief with its wake and no-delegation rules. Each worker pushes its branch
  and opens the PR; read the PR itself, since a cloud session's report may never reach you.
- Merge review: the same light review, one merge queue, retries and cleanup. Release a slot after
  merge, archived worker session and deleted branch.
- Never run `hive overclock on`; only the overclock Skill does, at the user's explicit request.
- No provider API calls or credentials. Approval-gated steps stay gated.
