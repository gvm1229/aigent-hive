---
name: usage-monitor
description: (usage-monitor) Control the installed Hive usage monitor and run its automatic-dispatch preflight; also use it when the user wants usage suggestions or the automatic work limit off, another threshold, or to go ahead past a held start.
---

# Hive Usage Monitor

Check or control only the installed Hive usage policy and the current host session binding. It never runs a model, continues a task, or owns orchestration. Details: [control reference](references/control.md); read only the named section.

## Workflow

1. An explicit global request about the background measurement, such as “백그라운드 측정을 꺼 줘”,
   means the monitor's `disable`, not the session's. Read
   *Windows midway monitor*. If the request could mean either control, ask which one.
2. Otherwise classify the target first: installed project harness, Hive source workspace, or
   non-Hive folder. In a non-Hive folder do not invoke threshold, session, status, or check,
   and create no runtime state. Read *Target and policy*.
3. Run `hive usage check --help`. If unavailable, report the release unsupported; never
   reconstruct the control format. Take the exact current session ID and process ID
   from the host context. Never invent, reuse, persist, or transfer a binding.
4. Run `hive usage check` before automatic dispatch, and in a Hive source workspace once before file edits, subagent delegation, or automatic loops; skip it for quick answers, ordinary read-only audits, other non-dispatch manual work. Non-Codex automatic dispatch fails closed when required sensing has no qualified
   local sensor. Read *Automatic-dispatch preflight*.
5. Exit `0` from `check` never authorizes dispatch. Require a fresh same-binding
   `hive run resume --dispatch-intent automatic` result with
   `data.usage_monitor.policy_evaluated=true`, one authorization ID, and exactly one dispatch brief.
   Other automatic starts: `hive usage authorize` (*One automatic check*).
   Accept `evaluated=true` with `outcome=authorized`; `outcome=disabled`, `evaluated=false`,
   `observation_required=false` for disabled checks (`monitor_enabled=false` is the v2 master
   opt-out); or `outcome=observation-unavailable` for missing usage or the v2 warning
   policy; report cause and fix. Never
   fabricate an observation or turn on a check.
6. If native sensing is unavailable or unsupported, read [sensor fallback](references/sensors.md).
   Never install a fallback without explicit current-action acceptance.
   The user decides last: when they say to go ahead after a held start, or asked for that start
   themselves, read *The user's go-ahead* and obey. “사용량 제안 꺼 줘” or a similar request: read
   *Switching suggestions and the limit off*.
7. Before any explicitly requested threshold or session control, read the control sections. Never
   guess a percentage. Without a held start, a bare continue, resume, finish, urgency, or an active run
   switches nothing off.
8. To read `data.auto`, use *Automatic work limits*.
9. `status` is inspection only. Treat `session_override=absent` or `stale` as enabled.
10. Report saved thresholds, window, session state, changed path, and exact CLI code.
    Discord receives only run title and checklist count, never raw prompts or credentials.

## Boundaries

- Change usage settings and bindings only through installed CLI flows; never edit them directly
  or persist the raw session identifier.
- Never install a fallback hook, rewrite a prompt, activate another Skill, start a watcher, spawn a
  subagent, create an orchestration loop, continue a stopped task, or invoke OMX/OMC.
- It never stops a session or refuses work the user asked for; only new automatic work is held
  back, until the user says to go ahead.
  Paid credits never replace quota; never claim it prevents spending.
- Also: *Setup and manual inspection* and *Boundaries detail*.
