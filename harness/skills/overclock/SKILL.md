---
name: overclock
description: (overclock) Temporarily lift the orchestrator worker limit with `hive overclock`. Use only when the user explicitly asks for overclock in the current message; never infer it from urgency, speed, or a large backlog.
---

# Overclock

Overclock lifts the orchestrator's worker limit for a limited time. It never lifts the usage monitor or the disk floor. It is risky: more workers spend usage and disk faster.

## Workflow

1. Start only when the user explicitly asked for overclock in the current message. Never turn it on yourself, never renew an ended one, and never treat "hurry" or "keep going" as a request.
2. Run `hive overclock --help`. If unavailable, report the release unsupported; never edit the state file.
3. On: run `hive overclock on --user-root <home> --output json`, adding `--for <duration>` only when the user gave one (default 4h, max 24h) and `--task <id>` when the user named the task or goal. Do not raise the duration on your own.
4. After `on`, tell the user every entry of `data.overclock.end_conditions` in plain words, the time limit, the current usage-monitor state, any `data.workers.measurement_cap` that still limits workers, and that running workers keep going when it ends.
5. Right after `on`, in the same turn, give every ready task a worker. "Ready" and the launch steps are in section 5 of the orchestrator Skill. Reason: the lifted limit ends with time, so an empty slot wastes it. Only measured limits (usage, disk, model) and the reasons listed there hold a task back; never a guess about usage or disk, and never a worker count of your own. Report each ready task you did not start with its reason.
6. `on` works without a usage measurement: `usage_monitor_state` is then `unknown`, and claims are refused until usage is known (step 9). If `on` is refused, report the exact code and `next_action`. Never retry with other options to get around a refusal.
7. Off: `hive overclock off`. Status: `hive overclock status`. Report the end reason when it has ended.
8. While orchestrating with overclock on, run `hive overclock renew` at least every 10 minutes, including each wake-up while waiting for CI. If it returns `hive.overclock-off`, go back to the setting limit and tell the user why it ended.
9. These claim refusals mean only that usage is not known or the check must run again. Overclock stays on, and there is nothing to turn on again:

   | Code | Do |
   | --- | --- |
   | `hive.usage-relay-required`, `hive.usage-unknown-automatic` | Follow the answer to get a measurement, then claim again |
   | `hive.usage-relay-session-mismatch` | Relay this session's own measurement, then claim again |
   | `hive.usage-policy-changed` | Claim again |
   | `hive.usage-structurally-unavailable` | Follow the answer; this account has no limit to measure |

## Boundaries

- Overclock lifts only count limits: the setting limit, the usage monitor's pacing slot count, and the limit (3 by default) of usage relayed in a desktop session. Each claim still needs a current usage measurement; a missing one refuses the claim but does not end overclock. A usage limit that is reached and the disk floor end it. The automatic work limit of the usage monitor, the limits for a window of unknown length or no measurement, the disk floor, model limits, and the one-orchestrator rule still apply.
- Antigravity does not start automatic workers yet, so overclock has no effect there.
- Discord and reports carry only the state, times, counts, and end reason.
