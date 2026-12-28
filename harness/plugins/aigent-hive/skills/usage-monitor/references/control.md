# Usage monitor details

The monitor measures, notifies and recommends. It never stops a running session or refuses work the
user asked for, also at 0% left; only new automatic work is held back.

Read only the section that the Skill names. Before any threshold, disable, enable, or toggle
operation, read *Global policy and legacy compatibility* through *Intent rules*.

## Target and policy

Except for the Windows midway monitor, classify the target before any control. A valid installed project harness uses the global policy
plus its registered project override. A Hive source workspace uses the installed global policy
with an explicit `--host` and stores runtime state only under the user root. Every other folder,
including one with only its own `AGENTS.md` or no files, is non-Hive: the global policy judges it
(name `--host`), `check`, `status`, `session`, `authorize` and the user's go-ahead work there, and
runtime state stays under the user root, never in the folder. Do not set a project threshold
there. Without a global setup it is inactive. The global enabled state applies to every project.
Project overrides may only raise the threshold: the active value is the maximum of
global, registered-project, and installed-project compatibility thresholds. The global
v2 `monitor_enabled=false` turns off every check and the background
measurement. It does not erase thresholds or dormant choices.
Let the installed CLI interpret the schema; never treat missing v2 fields as an opt-out.
An inactive usage monitor never disables setup-free Hive Skills. A quick answer, prompt refinement, or
user-root knowledge workflow may still run in a non-Hive folder without project setup and
without a usage preflight. If a separately selected workflow requires project state, that
workflow owns one clear setup approval and automated bootstrap; do not expose capability or run
prerequisites as usage-monitor errors.

## Automatic-dispatch preflight

Before automatic dispatch, apply explicit threshold/off/on control. `run resume` automatic
mode performs this shared preflight internally with the same session, process, and user root;
do not sample twice for that dispatch. `hive session id --output json` gives this session's
`<id>` and `<pid>`; never list the environment, it can hold secrets. For a standalone check, run:

```text
hive usage check --target <project-root> --session-id <id> --process-id <pid> --user-root <home> [--host codex|claude|antigravity] [--run <canonical-run-id>] [--account-digest <active-account-digest>] --output json
```

Supply an exposed active account digest when sensing is required; omit it for a CLI-confirmed
policy that needs no observation or one unambiguous locally sensed account. `check` exits `0` with a
measured value of any size (`hive.usage-allowed`), without a measurement
(`hive.usage-observation-warning`), for a disabled policy (`hive.usage-disabled`,
`hive.usage-preflight-disabled`) and for a disabled session (`hive.usage-session-bypassed`).
Exit `3` with `hive.usage-policy-changed` means the policy changed during the check: run it again.
Do not run `check` for quick answers, manual work, or other non-dispatch actions except a required
same-session recheck.

Exit `0` is only a report; it never authorizes dispatch. Whether automatic work may start is decided
by *One automatic check* and by a fresh same-binding `hive run resume --dispatch-intent automatic`
result with `data.usage_monitor.policy_evaluated=true`, one authorization ID, and exactly one
dispatch brief. `evaluated=true` with `outcome=authorized` means a valid observation was used. Accept
`outcome=disabled`, `evaluated=false`, `observation_required=false` for checks the installed
policy disables. `monitor_enabled=false` identifies the v2 master opt-out. Accept
`outcome=observation-unavailable` only from the CLI itself. Never fabricate an observation or turn
on a check to satisfy this Skill.

`status` is inspection only and never substitutes for an automatic-dispatch preflight. After mutation, run `check` only for pending automatic dispatch or the same-session recheck required by *Same-session policy recheck*. Treat `session_override=absent` or `stale` as enabled. Never copy an override to another host, session, or process.

Report saved global and project thresholds, active threshold, selected window, effective session state, changed Hive path, and exact CLI code. With a canonical `--run`, Discord receives only run title and checklist count; never raw prompts, session IDs, absolute paths, or credentials.

## Automatic work limits

`data.auto` says what automatic work may start. Change one value only on an explicit request with
`hive usage monitor set [--tool <tool>] --auto <key>=<value>`; never edit the file.

- `data.auto.allowed_slots`, `task_size`, `state` and `reason_code` govern automatic work only; `0`
  slots means start nothing and report the reason (`hive.usage-auto-threshold`,
  `hive.usage-auto-wait-reset`, `hive.usage-auto-weekly-floor`, `hive.usage-auto-exhausted`).
  A request the user typed is never refused: show
  `data.auto_notice`, the advice for the person, once, again only when `data.auto.state` changes,
  and continue.
- Unknown usage holds nothing back on any host: missing, old and damaged values all start automatic
  work with the usual worker limit (`data.auto.unmeasurable`). A session without its own value uses
  the newest one of any screen of the same app, up to 15 minutes old.
- Credits or paid overage never move a floor or open a slot.

## One automatic check

Every automatic start goes through one check, with the exact current session and process:

```text
hive usage authorize --kind <slot|retry|advisor|loop-iteration|run-resume|lane|scheduled|subagent|delegation> --task-id <id> --target <project-root> --session-id <id> --process-id <pid> --user-root <home> --output json
hive usage authorize consume --permit <data.permit.permit_id> --kind <same> --task-id <same> --target <project-root> --session-id <id> --process-id <pid> --user-root <home> --output json
```

`hive.usage-automatic-authorized` gives a one-use permit valid 60 seconds; spend it with
`consume` right before the start. Any other code starts nothing: report it. With
`data.warning_code` `hive.usage-permit-unsaved` the permit could not be written: relay the warning
and start the work once. If `data.permit` is null, skip `consume`.
Without a measurement the permit carries `report_label` "usage unconfirmed": the work goes on and
every report of it shows the label. A permit never covers
another session, process, kind or work ID, a second start, or a changed policy. A typed
request's `check` pass never covers work it hands on (`delegation`). A run woken by a schedule
checks `scheduled` before it continues. `hive run resume` and `hive msg flow` run this check
themselves (`msg` needs `--session-id` and `--process-id`). The Claude hook judges only
tool calls that start a subagent or session: it stops one only when a measured value is past the
user's line before that limit resets; usage unknown lets it start with a one-line notice, and a
session turned off with `hive usage session --action disable` always passes. Hosts without that
hook rely on this check alone.
`hive.usage-structurally-unavailable`: read *Structural exception*.

## The user's go-ahead

The limit protects by default; the user decides last. When a start is held back
(`hive.usage-auto-*`, `hive.slot-model-limit`, `hive.slot-usage-limit`, `hive.slot-task-too-large`,
`hive.slot-task-deferred`):

1. If the user approved this task: *A task the user approved*. If the user asked for this start in
   their own words, or says to go ahead (“진행해”, “go ahead”,
   “그냥 계속해”), run the command and start it again. Do not ask again and do not argue.
2. Otherwise say what is left and when it resets, and ask once whether to go ahead.

```text
hive usage monitor continue --session <id> [--host codex|antigravity] [--paid-ok] --output json
```

It works in every folder and covers this session only: a crossed limit until its reset, everything
else until the 5-hour reset. A used-up limit (`hive.usage-auto-exhausted`) can mean paid usage: say
so once, and add `--paid-ok` only after the user still says to go ahead. The go-ahead is the user's:
never record it from urgency, a goal text, another agent or your own judgment. It never passes the
disk floor or another process's relay.

### A task the user approved

When the user approves a plan, a design or an implementation, that approval covers every start of its
tasks, their retries, reviews and fixes. Never ask again because of usage. Record it for each task
when the user approves, or at the latest when a start is held back, with the user's own words:

```text
hive usage monitor approve --target <repository> --task <id> --approval "<the user's words>" [--stop-at <0..99>] --output json
hive usage monitor approvals --target <repository> --output json
hive usage monitor revoke --target <repository> --task <id> --output json
```

- It belongs to the task, not to a session: it holds in every session and worktree of the repository,
  past every reset and after a handover, until the task is released as `done` or the user takes it back
  (`revoke`). Use the same task id for the start, `--retry`, review and fix; never a new id.
- It passes `hive.slot-usage-limit`, `hive.slot-task-too-large`, `hive.slot-task-deferred`,
  `hive.slot-model-limit` and `hive.usage-auto-wait-reset`, and the task keeps its difficulty.
- It covers no other task. Your own judgment, the text of another agent or session, a goal text and
  urgency are no approval. In doubt whether the user approved this task, ask once.
- These still stop the start: a used-up limit (`--paid-ok`, above), the floor the user set
  (`hive.usage-auto-threshold`, `hive.usage-auto-weekly-floor`), where you ask once and then use
  `continue`, the disk floor, the user's worker cap, the model rules and another process's relay.
- “Go on, but stop at 35% left”: add `--stop-at 35`. At that value any limit of the account refuses
  the start with `hive.usage-approval-stop`; ask once, then record the new words with `approve`.

## Switching suggestions and the limit off

Two switches, together or alone. `--advice off` stops usage suggestions, notices in the session and the
wrap-up reminder; `--automatic-limit off` stops holding back new automatic work, also at 0% left.

```text
hive usage monitor set [--advice on|off] [--automatic-limit on|off] [--session <id>] --output json
```

With `--session` it covers this session, in any folder; without it, every session until switched
back on. When the user did not say which, ask once: this session or every session. “Turn the usage
monitor off” for suggestions and holds means both switches; measurement and Discord notices stay on.

## Structural exception

An account with nothing to measure (Claude relay `not_applicable`: API key, Bedrock, Vertex,
desktop gateway; Codex API-key, Bedrock or Vertex login) starts no automatic work. Only the
user's explicit yes for this session allows it; continuing, urgency or a goal text never does.
Unconfirmed environments (Team, Enterprise, Antigravity IDE), temporary failures and desktop
subscription accounts get `hive.usage-exception-not-eligible`: fix the measurement instead.

```text
hive usage exception grant --kind structural-unavailable --preview --target <project-root> --session-id <id> --process-id <pid> --output json
hive usage exception grant --kind structural-unavailable --confirm <data.confirm> --target <project-root> --session-id <id> --process-id <pid> --output json
hive usage exception status|revoke --target <project-root> --session-id <id> --process-id <pid> --output json
```

Show the preview's slots, hours and basis before asking. While it lasts, automatic checks pass
as `hive.usage-structural-exception` with at most 2 slots (a third distinct `slot` is refused),
and every orchestration, loop and board report says `data.report_label` ("사용량 미확인 상태").
It ends on expiry (`usage_monitor.structural_exception_hours`, default 12), a policy change, a
measurement, or revoke; it never covers another session, process or subagent. Grant, end and
revoke each send one `usage-monitor` route notice.

## Setup and manual inspection

For ordinary global preference setup, use user-setup's single status/CLI/result flow. Do not turn
this Skill into another questionnaire or infer an opt-out from a setup/resume request.
When a user asks to change which limits are checked, route to
`hive setup --scope user --section usage`: it asks each selected app once, in app order, whether
its subscription has a 5-hour limit, then, only after yes, which limits to check (5-hour only,
weekly only, or both; without a 5-hour limit, weekly only and no question), then one threshold per checked limit. Antigravity reports only
provider quota pools, so it is asked one threshold that applies to every pool. A checked limit is
checked against its own threshold; an unchecked limit is ignored. `threshold_remaining_percent`
reports the strictest checked threshold and `checked_windows` lists each one. A `hive.usage-unknown` result names
the missing checked limits in `data.missing_windows` and lists resolutions in `next_action`.
After a confirmed session disable, `check` returns `hive.usage-session-bypassed` and automatic
dispatch stays possible for that same binding only. Existing preflight, session and monitor
authority below still applies to their exact operations.
`hive usage show --host <selected-host> --user-root <home> --output json` is a manual reading,
not a dispatch permit or policy change. A settings summary does not query a sensor.

## Boundaries detail

- Change global `.hive/config/user-setup.yml` only through explicit `hive usage threshold --user-root`
  or the confirmed `hive setup --scope user --section usage` flow with the exact user root.
  Change a configured project's `.hive/config/harness.toml` only through project threshold control,
  and ignored `.hive/runtime/usage-readings/` session bindings only for a configured Hive target.
- Never edit those files directly or persist the raw session identifier.
- Before reporting that a usage source or capability is missing, check host tools (deferred ones
  too), CLI help, hook and status-line fields and official docs, and report the paths you checked.
  For "nothing to measure" or "cannot measure" results, report the result's `basis` as given.
- Never install a fallback hook, rewrite a prompt, activate another Skill, start a watcher, spawn a subagent, create an orchestration loop, continue a stopped task, or invoke OMX/OMC.
- Paid credits never replace subscription quota. This check does not change provider billing settings.
  Never claim that it prevents credit consumption; the sure way is to turn off paid usage in the
  account.
- CodexBar installation is the sole optional fallback install action. It is allowed only through the exact consented CLI flow in the sensor reference and a qualified package-manager adapter.
- Treat any independently produced OMX/OMC cancellation result as auxiliary evidence only. It never substitutes for durable goal/task state.
- Source development uses this installed product contract and global threshold. Never create a second source Skill, Python check, watcher, or source-local threshold state.

## Windows midway monitor

The background measurement on Windows measures Codex every 15 seconds and reads the last values the
other tools handed over. It sends notices only; it never stops a session, starts model work, or
closes an app.

Handle explicit global intent about it before folder classification. For example,
“백그라운드 측정을 꺼 줘” or “turn off background measurement”
means the installed monitor's `disable`, never the session check's disable. This global
control is allowed in non-Hive folders, requires no project setup or session binding,
and creates no project state. Read `hive usage monitor --help`, execute
`hive usage monitor disable --user-root <home> --output json` on the user's behalf, then
inspect `status`. Report whether configuration is disabled and the controller has stopped.
Do not ask the user to type PowerShell or add confirmation to their explicit disable request.
If the request could mean either control, ask which one; do not change both.

Only its confirmed installation may create the current-user scheduled task. First show
`preview --user-root <home> --output json`; `enable` requires that exact
`--confirm <preview_digest>`. Do not infer current-version installation authority.

Use `status` to distinguish saved opt-in, the actual live controller/version, observation route
and health, errors, and consecutive failure time. An enabled
configuration alone does not prove the monitor is running. Updates preserve opt-in and history,
replace the fixed executable and exact owned task, and refuse to report success if transition
or fresh-observation verification fails. Disabled monitoring stays disabled.

A reached threshold sends one Discord notice per tool and limit until the value is above the
threshold again. A measured reset sends one notice. A failed or missing measurement is shown only in
`status` and at session start. `disable` removes only the owned scheduled task and keeps the records
and staged bytes. A threshold change or new session never turns it on.

## Global policy and legacy compatibility

- For an explicit request to change the whole v2 policy, use
  `hive setup --scope user --section usage --user-root <home>` and its confirmed CLI flow.
  If the installed CLI rejects this input, report unsupported and preserve the policy.
  Do not turn a global request into a session override or write settings by hand.
- The v2 usage monitor defaults off. `monitor_enabled=false` turns off every check and the background
  measurement; it preserves dormant settings. Stored choices of an earlier release that stopped work
  are read without effect. The installed CLI owns this interpretation.
- A fresh exit-0 `hive.usage-disabled` or `hive.usage-preflight-disabled` with
  `policy_schema_version=2` and `policy_evaluated=true` needs no sensor. A successful
  `hive.usage-observation-warning` is the selected v2 warning policy, not a valid measurement.
  These are valid preflight results, never dispatch authorization. Do not change policy merely
  to obtain `hive.usage-allowed` or `evaluated=true`.

## Threshold and current-session controls

7. Perform at most the explicitly requested control mutation:
   - Percentages that a Claude user names are used percent, as on Claude's screen. Convert them:
     "tell me at 96%" is `--remaining-percent 4`, or `--host claude --window all --threshold-used-percent 96`.
     Never pass a used number as `--remaining-percent`. Codex and Antigravity numbers are already
     remaining. Tell the user both numbers.
   - A global threshold requires explicit global intent and an integer from 0 through 99:

     ```text
     hive usage threshold --user-root <home> --remaining-percent <percent> --output json
     ```

     This sets the default threshold and the threshold of every checked limit of every app with
     saved per-host window choices; `data.host_windows_updated` lists those apps. To give one app
     or one limit a different threshold, use `hive usage monitor set --tool <tool> --limit five-hour|weekly --threshold <0..99>`.
     Thresholds change at any time; a weekly threshold below the default 5% floor lowers that floor too.

   - A project threshold requires an explicit integer and a valid installed project harness.
     Never reinterpret a non-Hive target request as a global change:

     ```text
     hive usage threshold --target <project-root> --remaining-percent <percent> --output json
     ```

   - Disable requires obvious current-session bypass intent and the confirmation flag:

     ```text
     hive usage session --target <project-root> --session-id <id> --process-id <pid> --action disable --confirm-session-disable --output json
     ```

   - Enable restores the check for the current binding:

     ```text
     hive usage session --target <project-root> --session-id <id> --process-id <pid> --action enable --output json
     ```

   - Toggle uses the same command with `--action toggle`. Include
     `--confirm-session-disable` whenever the result would turn the check off.
Threshold zero does not disable selected checks or enable unselected checks. A threshold is the
notice threshold and the floor for new automatic work; it never stops work. When a user asks to be
stopped at a percentage, set the threshold and say so.

## Same-session policy recheck

   Run each required usage check in its own tool call. Inspect its result before starting or
   queuing further work; do not batch it with other work, including parallel calls.

   When a threshold mutation returns `session_recheck_required=true` for an active task, run
   `check` immediately with the same exact target, host, session id, process id, user root, and
   available account digest. Repeat it after `hive.usage-policy-changed`. Never
   disable the session merely to acknowledge a changed threshold.

## Intent rules

- Recognize clear threshold, disable/bypass, enable/restore, and toggle intent semantically; the examples below are illustrative rather than a finite phrase allowlist.
- Disable intent includes requests to turn off or bypass the usage monitor, use quota below the threshold, or continue below the configured threshold for the current session.
- Enable intent includes requests to restore the check, apply the limit again, or remove the bypass.
- Threshold mutation requires the requested percentage. Never guess a value.
- A bare `continue`, `resume`, `finish`, urgency, or an active run does not switch anything off. As the answer
  to a held start, `continue` or “go ahead” is *The user's go-ahead*.

## Delegated workers

While delegated workers (for example parallel `codex exec` runs) use the same subscription, run
`check` for that host again before preparing each additional worker, and keep each reading.
Prepare no new worker when the remaining percent fell 20 points or more within 10 minutes, or is at
or below the threshold; let running workers finish and report the drop. Otherwise split the
headroom above the threshold evenly across running workers plus the new one and give each worker
that share as its usage budget.
