# Development workflow

Permanent workflow for all work in this repository (maintainer, 2026-12-11). It replaces the
overhaul-only rules in [the overhaul plan](../../../docs/plans/overhaul/README.md); those rules
ended on this date. `gate/release-approval`, 05 safety and the [Git commits](git-commits.md)
attribution rules stay unchanged.

## Behavior

- [`autonomous-workflow`](../../skills/autonomous-workflow/SKILL.md) applies to all work in this
  repository, not only to one version.
- The user decides structure choices. Do not continue on a structure choice by recommendation
  alone; park it as a question under `autonomous-workflow` and continue independent work.

## Backward compatibility

Maintainer decision, 2026-12-17:

- Backward compatibility is owed only to what shipped in a stable release (npm `latest`, a
  stable tag).
- Before saying a change breaks compatibility, check whether the feature, name, key, file format
  or behavior exists in any stable release, for example with `git grep` on the stable tags.
- Anything that first appears in the version now being built, or only in its numbered test
  releases, is brand new. Change it freely. Keep no old names, conversion code, aliases or read
  paths for it, and raise no compatibility objection.
- Test-channel installs are not owed migration.

## Where work runs

Owner of `gate/delegation` (maintainer, 2026-12-21). It replaces the cloud-first default of
2026-12-18.

- When to delegate (maintainer, 2026-12-23): work directly by default. Delegate only sizeable,
  independent tasks, such as unrelated modules or a wide multi-file investigation, not work that
  takes a handful of tool calls. Reason: a handoff costs time and usage, and detail gets lost.
- Default: work runs on this computer. An orchestrator delegates each such task to a local worker
  session here, in its own worktree at medium effort ([Sessions](#sessions)). It starts no cloud
  session, cloud scheduled task, cloud routine or `cloud-worker` issue. Reason: the maintainer
  chose local sessions as the delegation default; cloud-first tasking belongs to one Skill.
- Cloud work runs only when the user explicitly calls
  [`orchestrator-cloud`](../../../harness/skills/orchestrator-cloud/SKILL.md) or asks for cloud
  workers in the current message, and only for that run. Then the [cloud rules](#cloud-rules)
  apply as well.
- The two Skills differ in one thing only (maintainer, 2026-12-24): `orchestrator` gives every
  task to a local worker; `orchestrator-cloud` gives each task that can run in the cloud to a cloud
  worker, and a task that needs this computer to a local worker in the same run. Every other rule
  is `orchestrator`'s: `orchestrator-cloud` cites its sections and restates none of them, and
  `tests/conformance/contracts/test_hive_skills.py` fails when it does. Reason: restated rules
  fell behind four `orchestrator` changes in one day.
- An OS-specific test runs now only when it can be automated without a real machine of that OS
  (mocked platform behavior, or a Windows or Linux CI runner). Otherwise open a `local-windows` or
  `local-mac` issue with its item ID ([Local checks](local-ci.md)), and
  run that OS's whole list at once when a machine with it is available; meanwhile finish
  everything the current machine can do (maintainer, 2026-12-21). Reason: one batch per machine
  wastes no PC time and no check gets lost.

### Cloud rules

These rules apply only during an `orchestrator-cloud` run (maintainer, 2026-12-18, scoped
2026-12-21). Reason: such a run keeps going while the maintainer PC is off to save electricity.

- "Cloud" means Claude cloud sessions and GitHub Actions. Work that can run in either runs there,
  never on the maintainer PC.
- The run first splits its work into cloud tasks and local tasks. Cloud tasks go to cloud
  workers first. Local tasks go to local workers in the same run when the commanding session runs
  on that PC; under a cloud coordinator they wait until the PC is on (maintainer, 2026-12-24).
- A local task needs that specific PC: installing a test release on it, its real user settings
  (`~/.claude`, `~/.codex`, `~/.gemini`, `~/.hive`), backups to its `F:` drive, real host app
  sessions (Claude desktop, Codex, Antigravity), the Whale browser, or offline signing keys.
- Each local task the cloud coordinator leaves is one GitHub issue labelled `local-windows` or
  `local-mac` with exact steps, why it is local and what it blocks. When the PC is on, the maintainer reviews the
  open issues and approves; then an agent runs the approved tasks under the
  [05](../05-security-safety.md) backup rules. Never run a local issue without that
  approval. Hand the maintainer only steps an agent cannot run ([Sessions](#sessions)).
- A cloud scheduled coordinator may review and merge PRs into `develop` while the PC is off, each
  after review and green CI on the exact head SHA. It runs only while development is in progress
  and stops when no cloud-doable work remains. Reason: an idle schedule spends usage for nothing.
  It never does the `main` merge, stable tags, stable releases, npm `latest` or the subscriber
  notice; those keep needing the maintainer's explicit approval (`gate/release-approval`).
- While a host still adds its own AI footer to GitHub posts and no setting turns it off, cloud
  merges into `develop` continue; the local coordinator removes those footers when the PC is on
  (maintainer, 2026-12-18). Reason: commits stay clean through CI, and the footers are removable
  text. The PR-body check (`branch-policy.py text --pr-body`) therefore exempts exactly one
  trailing host footer block and nothing else (maintainer, 2026-12-18). The watermark rule
  itself: [Git commits](git-commits.md).
- One issue per task: every cloud task is one GitHub issue handled by one cloud worker session.
  - Cloud work: an issue labelled `cloud-worker`, set when the issue is created. Three worker
    routines (A, B and C) wake every hour at :15, :35 and :55 Seoul time; each claims the oldest
    `cloud-worker` issue with no `claimed` label and works it in one session, or ends at once when
    none is waiting. A new issue therefore waits up to about 20 minutes (maintainer, 2026-12-19).
    Reason: an issue the cloud coordinator opens through the Claude GitHub App never starts the
    `issues.opened` routine; only issues opened from the maintainer's PC did. An issue opened from
    the PC still starts a worker at once.
  - The cloud coordinator never does a `cloud-worker` issue's work itself and never closes and
    reopens an issue to restart it. An issue still without `claimed` two hours after it opened is
    listed as "unclaimed worker issues" in the coordinator's RUN END comment on the coordinator
    log, and the local coordinator fixes the routines. When the cloud coordinator stops for good,
    the routines to turn off are the coordinator and worker routines A, B and C.
  - PC work: a `local-windows` or `local-mac` issue as above. When the PC is on, the local coordinator starts one
    local worker session per approved issue, at medium effort in its own worktree. An issue that
    needs only the maintainer's own action, such as moving a signing key to USB, starts no session.
  - The issue body is the brief and stands alone (see [Sessions](#sessions)).
  - A worker on an issue marks it `claimed` with a `CLAIMED` comment and reports results as an
    issue comment, besides the worker rules in [Sessions](#sessions).

## Sessions

The split into two session roles is permanent.

- **Orchestrator session:** reviews PRs, makes technical decisions and asks the user questions.
- **Worker sessions:** write code, open PRs, build and release.
- An orchestrator session with two or more independent tasks uses the
  [`orchestrator`](../../skills/orchestrator/SKILL.md) Skill by default. That Skill owns the slot
  count, the slot ledger, slot refill and model tiers. A worker session or a one-task request works
  as a single agent. Each worker has its own worktree and branch from the latest `develop`
  ([06](../06-session-coordination.md) rule 7). Parallel tasks may touch the same files
  ([Parallel work and conflicts](#parallel-work-and-conflicts)).
- One worker session per delegated task (maintainer, 2026-12-18): each task worth delegating
  ([Where work runs](#where-work-runs)) is handled by one separate worker session, which the maintainer can see and run in parallel in the Claude
  app. Reason: the maintainer can follow each task apart from the others. By default it is a
  local session on this computer ([Where work runs](#where-work-runs)); only an
  `orchestrator-cloud` run uses cloud sessions and task issues ([Cloud rules](#cloud-rules)).
  - A session never gets a second task, finished or idle; it is revived only for its own task
    (maintainer, 2026-12-25). What counts as the same task, and the one exception:
    [worker sessions](../../skills/orchestrator/references/worker-sessions.md).
  - The brief stands alone: goal, exact steps, files or area, done criteria, checks, branch name,
    and which shared document the worker may edit (normally none).
  - A worker, local or cloud, changes only its task's files, sends its questions to the
    commanding session, never to the user, and opens a non-draft PR into `develop`. The
    orchestrator posts important answers to the Decision inbox and merges the PR. Who answers:
    [`orchestrator`](../../skills/orchestrator/SKILL.md) section 2 (maintainer, 2026-12-24).
  - The orchestrator starts no worker session in any other way. Agent tool subagents serve only
    small helper work, except when the host refuses a session start and the user invoked
    `autonomous-workflow` (maintainer, 2026-12-26):
    [no new session in this turn](../../skills/orchestrator/references/worker-sessions.md#no-new-session-in-this-turn).
- Tests before the report (maintainer, 2026-12-24, OV170-301): a pull request into `develop` runs
  on GitHub only fast checks, the documentation tests of the changed files and, for a usage monitor
  change, its Linux check, so each worker, local or cloud, tests its own change before it reports:
  - Run `python scripts/test-lanes.py --related --base origin/develop </dev/null`. It runs the
    linked Python modules and the Rust tests of the changed crates.
  - Copy its `related:` lines into the report: the result, the OS and each test that did not run.
    Say plainly that those tests are unverified until the full run of `develop`.
  - Add the label `full-ci` to a pull request that changes workflow files, runners, shared test
    helpers or Cargo settings. Related tests cannot prove such a change.
  - Reason: only the product that ships to users must be stable, and test runs of many open pull
    requests blocked each other for over an hour.
- Model tier (maintainer, 2026-12-25): no session but the commanding one starts on tier 1, local or
  cloud. The commanding session may use tier 1 but does not have to; the maintainer picks its model,
  tier 2 by default (maintainer, 2026-12-27). The only exception is the Fable review right before a stable release ([Review](#review)),
  each reviewer started with a [permit](../../skills/orchestrator/references/worker-sessions.md#pre-stable-review); every other subagent, worker and guide session uses tier 2 or lower. How to check, after every subagent start too (2026-12-26): [models](../../skills/orchestrator/references/worker-sessions.md#models).
- Effort (maintainer, 2026-12-18): only the coordinator session runs at high effort. Every worker
  session and subagent runs at medium effort; pass the effort explicitly on each launch, because a
  subagent otherwise inherits the coordinator's. Reason: workers do not need that much thinking,
  and high effort costs usage.
- Before starting any new worker session, worktree or subagent, check free space on the drive
  that holds the repository (`C:` on the maintainer PC). When free space is below 10% of that
  drive's total size, start no new work; finish and clean up running work first. This rule is
  permanent (maintainer, 2026-12-16).
- Start worker sessions, worktrees and subagents for unblocked plan items without asking the
  user; the maintainer has given standing approval (maintainer, 2026-12-16). Only the free-space
  rule above and actions that need approval elsewhere (stable release, `main`, npm `latest`)
  still stop a start. When the app refuses a start on a turn the user did not begin (a timer or
  another session's message), follow
  [no new session in this turn](../../skills/orchestrator/references/worker-sessions.md#no-new-session-in-this-turn);
  never give the task to another session instead.
- A worker opens its PR, reports once and stops. All cleanup after the merge belongs to the
  orchestrator: it deletes the branch and the worktree registration, archives that worker session
  without asking (the app deletes the folder), removes any empty folder left under
  `.claude/worktrees/`, and confirms `git worktree list` holds no finished worktree. Then it fills
  the freed slot with the next unblocked plan item in a new session (maintainer, 2026-12-15 and 2026-12-16).
  Reason: a worker cannot delete the folder it runs in.
- Archive a worker session only after all its work is committed and pushed, so no progress is
  lost. Before archiving, check its worktree: `git status --porcelain` is empty and every commit
  on its HEAD is on a remote branch (`git branch -r --contains HEAD` is not empty). If either
  check fails, do not archive; tell the user what is unsaved (maintainer, 2026-12-16).
- Before suggesting, reporting or doing an archive, and before calling any session done, idle with
  nothing left, or finished, read that session's latest report and result (its transcript, not
  only its title, state or PR status). A session that reports a failed, skipped, unverified or
  not-done item is not finished: do not archive or suggest archiving it until that item passes or
  is tracked in an open issue or PR that names it, and name the item to the user with its link
  (maintainer, 2026-12-18). Reason: a session was once called finished while its report showed a
  failed check.
- Merge reviewed PRs into `develop` as one batch, then merge and push nothing more until the full run
  of that newest commit has ended (maintainer, 2026-12-28, OV170-430):
  - Each PR keeps its own merge commit, so one faulty PR can be reverted alone. A PR that is not
    ready or still conflicts waits for the next batch
    ([Parallel work and conflicts](#parallel-work-and-conflicts)).
  - Prepare the next batch locally while the run goes. A failed run gets its fix, or the revert of
    the PR that caused it, in the next batch.
  - A numbered test candidate may build beside the full run of the same commit; publication needs
    both to pass ([Ci and candidates](ci-and-candidates.md)). A push cancels that run.
  - Reason: a push for each PR cancelled 32 of 40 full runs on 2026-12-27, so most merges had no
    proof.
- Never poll CI. A worker or loop never ends a turn while CI or another long job still runs
  unless a wake-up is armed: one background command that blocks until the job ends, such as
  `gh pr checks <PR> --watch --interval 60; gh pr checks <PR>`, so its end wakes the session. On
  wake it fixes failures in a new commit, reruns macOS jobs cancelled with "job was not acquired
  by Runner", arms a new watch, and when done reports by ending its turn. Reason: a turn that ends
  with only "waiting" is never woken (maintainer, 2026-12-17).
- Report to the user only at milestones, such as a merged task, a published test or a blocker.
- Never hand the user a step you can run, such as git, install, hook or cleanup commands: run it
  yourself. Only a step needing the user's own login or 2FA, or a physical action or GUI you cannot
  drive, goes to the user. Ask an approval-gated step as a choice question when no work is left that
  you can do alone, or at once if it blocks all later work, then run it; never park it in a plan or
  notes; under a cloud coordinator a PC-only task alone waits as its
  local issue ([Cloud rules](#cloud-rules)). A step waiting only for a merge is your own follow-up after the
  merge. A step a safety check refused is no exception: never bypass the check; name the cause and
  ask once how to fix it for good. If permissions or the command changed since, try again before
  calling it blocked. Reason: a session handed over the same check three times, the last one after
  it had stopped being refused (maintainer, 2026-12-18 and 2026-12-23, OV170-203).

## Progress report after each task

A worker reports when its task is complete. The orchestrator reports at the end of every turn,
wake-up turns and turns with no merge included (maintainer, 2026-12-24). Each reads the plan items
for the current version in `docs/plans/active/` and reports progress toward the next stable
release to the user.

- Measure: closed plan items ÷ all plan items for that version, rounded to a whole percent.
- Show the counts with the percentage, for example "63% (24/38)".
- Name the remaining open items.
- Items differ much in size. After the percentage, name the largest remaining item in plain
  words, for example "biggest left: the 3.5 h 25×3 update matrix".
- When items were added since the last report, say so, for example "+2 new items". A lower
  percentage then reads as new scope, not lost progress.
- Source of truth: the plan files of the version (`docs/plans/active/<version>-*.md`), never
  session memory.
- Approval-gated release steps, such as the stable go, the `main` merge, the tag and the
  `latest` publish, count as items.
- The product form of this rule is in the orchestrator Skill's
  [worker-sessions reference](../../skills/orchestrator/references/worker-sessions.md#progress-report).

## Documents in parallel work

Parallel work never loses a document.

- Each feature task writes only its own record file, such as `docs/research/<area>/<ID>.md`.
- Shared documents have one owner, the coordinator session (maintainer, 2026-12-18): the
  orchestrator session on this computer, or the cloud coordinator during an `orchestrator-cloud`
  run.
  Shared documents are `docs/state/`, `docs/plans/`, `docs/decisions/`, `AGENTS.md`, `CLAUDE.md`,
  `.agents/directives/` and `.agents/skills/`, with their `.claude/` copies. Other sessions change
  only the files of their own task. When a worker PR touches a shared document, the coordinator
  moves that change into its own follow-up PR, or reviews it like any other change when it is only
  the plan or state entry of that PR's own item. After merges the coordinator updates
  `docs/state/CURRENT.md` and the plans in a `docs(state)` PR that batches several items. Reason:
  two writers of one shared document conflict and lose entries.
- Decision inbox (maintainer, 2026-12-18): the maintainer answers questions in the Claude app, in
  whichever session asked, not on GitHub. A session that receives an important answer (it changes
  product behavior, a rule or a plan, or other sessions must know it) posts one comment on the open
  GitHub issue `Decision inbox` with the question, the answer word for word, the date, the session
  and the related PR. The coordinator writes each such decision into its plan, decision record or
  directive in its next documentation PR, then edits that comment to start with
  `[recorded] <path>`. Reason: a decision kept only in one session is lost to the others.
- Values that a tool computes from the whole repository stay out of worker PRs (OV170-297).
  Reason: unrelated PRs conflict on them, and each conflict costs a new CI run.
  - Plan counts are stored nowhere: `python scripts/check-plan-state.py --summary` prints them.
  - A worker does not run `scripts/repin-fact-sources.py` for a changed source. It repins only a
    fact page whose text or source location it changes. The coordinator repins all pages in the PR
    that changes `docs/test-release-intent.json`, or in a PR that changes only `docs/facts/`.
    Before a stable release it does this on `develop` before the `main` merge.
  - `scripts/computed_state.py` checks this in `dev-check.py quick`, each PR and the release build.
- At each merge the orchestrator checks that every record file of the merged task is on `develop`
  and linked from the shared documents.

## Parallel work and conflicts

Maintainer decision, 2026-12-18. Reason: progress first, without losing any side's work.

- Never block or delay a task because another open PR touches the same files. Separate branches
  and worktrees may edit the same file. Order, without blocking, only two tasks that would both
  heavily rewrite the same core logic.
- Protect progress at merge time. Never rebase, force-push or rewrite history. Resolve a conflict
  by merging the latest `develop` into the PR branch with a normal merge commit, so both sides stay
  in history.
- After resolving, check that every change of the PR (its diff against its merge base) is still in
  the result, and that the other side's changes are too. Run the tests of the touched crates and
  the checks of both sides.
- When the two sides change the same behavior differently and the right result is unclear, do not
  merge that PR. Ask the maintainer and continue other work.

## Review

- Each PR gets a light review by the orchestrator before merge.
- Right before `develop` merges to `main` for a stable release, run a Fable review split by area,
  one reviewer per area. Check usage under [07](../07-installed-usage-monitor.md) first. Briefs and
  proposal handling: [Agent delegation](agent-delegation.md#review-and-release).
- The per-stage Fable review ended with the overhaul.

## Branches

- Use one normal task branch from `develop` per task, named under
  [Git branches](git-branches.md). The `feature/overhaul-N` stage branches ended with the overhaul.
- Completion chain: `commit -> origin push -> develop PR` is pre-authorized without asking
  (unless explicitly forbidden). Merge to `develop` and merged-branch cleanup need no approval
  once the branch's assigned task is complete (no WIP merges) and no CI check fails; `main` merge/stable publication require `gate/release-approval`.

## App-screen checks

- Agents may do app-screen checks for the user, such as host Skill display, app windows and
  terminal screens. Record the scope and limits of each check in its evidence.
- Agents never accept a permission prompt or a trust prompt. Stop at the prompt and give the user
  the exact action.

## Test release install

Owner of installing numbered tests on the maintainer's Windows PC (maintainer, 2026-12-18).
[Release qualification](release-qualification.md) keeps the latest published test installed there;
this section says how.

- Install every numbered test release on that PC right after it is published. This is standing
  maintainer approval under `gate/release-approval`: do not ask again for the version or for its
  issue. Reason: the PC is off most of the time, and a test not yet verified there blocks stable.
- Run it on that PC right after publication. Only when an `orchestrator-cloud` run published the
  version while the PC is off, open one GitHub issue labelled `local-windows` for the version with
  the steps below and run it the next time the PC is on; cloud work never waits for it
  ([Cloud rules](#cloud-rules)).
- Run the steps in order and stop at the first failure; report it (on the issue, if any, and keep
  that issue open). Reason: an install over a missing or bad backup can lose the maintainer's settings.
  1. Backup: copy `~/.hive`, `~/.claude/settings.json`, `~/.claude/CLAUDE.md`,
     `~/.codex/AGENTS.md` and the guidance files under `~/.gemini` (such as `GEMINI.md`) to a new
     dated folder `F:\hive-backups\<YYYY-MM-DD>-<version>\`. Verify that every file is there with
     the same SHA-256 as its source, then record the path. Reason: `F:` keeps the copy off the
     drive the install rewrites (the maintainer's choice for this PC, in place of 05's default
     `~/hive-backups/`).
  2. Install that exact version, such as `npm install -g aigent-hive@<version>`, never `@test`.
  3. Check: `hive --version` shows that version; the files backed up in step 1 keep the user's own
     content, with changes only inside Hive marker blocks or Hive paths; `hive doctor` passes and
     each host Hive set up on that PC (Claude, Codex, Antigravity) reports connected.
- Record the results and the backup path in the run's report, or on the issue and then close it.
- The stable release, the `main` merge, the stable tag and npm `latest` stay outside this
  approval; each needs the maintainer's explicit go for that version (`gate/release-approval`).

## Stable release

- No standing pre-approval exists for the subscriber notice. Show its draft together with the
  stable-go question; the stable go under `gate/release-approval` covers the notice.
- Stable readiness includes checks on each host that Hive supports
  ([host coverage](product-rules.md#host-coverage)).
- One recorded `main` exception: on 2026-12-18 the maintainer approved taking only `.gitignore`
  and `.claude/settings.json`, copied whole from `develop`, to `main` in one commit. It is not a
  precedent. Before any `develop → main` merge, read the
  [exception record](../../../docs/decisions/main-attribution-cherry-pick-2026-12-18.md); keep the
  `attribution` block and that `main`-only commit. Reason: a wrong merge of those two files drops
  the permission list or the attribution setting.

## Codex

- Codex use resumed on 2026-12-11 (the maintainer subscribed again). Scope and launch:
  [Agent delegation](agent-delegation.md#roles-and-launch).
- Model names: [model table](../../../harness/roles/model-tiers.toml). Until the maintainer's own
  `[model_policy.codex]` exists, Codex work defaults to GPT 6.1 Terra at medium or GPT 6 Luna at
  light effort. Keep Codex token use low. Reason: maintainer plan cost (2026-12-11).
- Never use the GPT 6.2 family (GPT 6.2 Sol included; it is faulty) or Astra models. When the
  lower tiers cannot solve the task, use another model outside those two; if that tier's newest
  model is in the GPT 6.2 family, use the same tier's previous version (GPT 6.1 Sol, not GPT 6.2
  Sol). A model the maintainer names explicitly wins (maintainer, 2026-12-17).

## Antigravity / Gemini

- Human-interactive Antigravity / Gemini sessions take role tiers and models from the
  [model table](../../../harness/roles/model-tiers.toml) (`orchestrator`, `worker`).
- Antigravity orchestration is allowed only in a limited form after its terms and features are
  checked; Hive never launches Antigravity sessions automatically. Reason: until checked, what the
  terms allow is unclear, and automated launch risks account suspension (ADR-0028).
