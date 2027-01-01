# Hive rewrite from scratch

> State: draft 3, 2026-12-31. Planning only. No code changed.
> Draft 3 fixes the branch layout: `legacy`, `main` (new default) and `develop` only (section 8).
> Draft 2 applies the from-scratch review: code budget, feature keep list, no copied files, old todo dropped, plan in GitHub issues, one toolchain, hosts as data, rot control, thin slice first. The repository itself stays (maintainer decision).
> Supersedes the gradual approach in [solid-rewrite.md](solid-rewrite.md). Its design criteria are kept (section 4).
> Evidence base: `origin/develop` at `38052e990` (2026-12-29) and session transcripts from 2026-12-23 to 12-29.

## 1. Goal

Build Hive again from scratch, in this repository, as a small harness for Claude Code, Codex and Antigravity. It stops agents from ignoring rules, losing context and stalling on choices. It ships through a CI, build and release pipeline designed from the ground up. Code is a liability: every feature and every line has to earn its place, and the structure keeps old code from piling up again.

## 2. Evidence

All numbers are measured unless labeled.

| Belief | Finding |
| --- | --- |
| CI and release caused over 90% of the delay | Not supported. Release dispatch to publish took 57 of 713 hours (8%). Some CI run was in flight for at most 52% of the time. Scope grew from 35 to 414 plan items and Rust from 228k to 425k lines |
| Orchestrator sessions collided and slowed work | Not the main cause. Merged PRs per day rose from 9.1 to 30.8 after the skill. The tax is real: 58% of develop syncs conflicted, 84% of those in docs only |
| Agents ignored rules | Partly. Of about 57 user corrections (hand-classified, ±20%): no decision criteria 16, rule ignored 10, rule conflict 6, relay loss 6, context loss 5 |
| 0.17.0 is 70% done | Develop shows 316 of 397 (79.6%). Of the 81 open items, 74 await real-host proof on merged code |

Other findings:

- One question window blocked a commander for 552 minutes, another for 420 minutes. 61 of 106 answers took the recommended option.
- A stop condition and its later withdrawal were both lost in a compaction summary. This caused a seven-hour stall.
- Skill text was re-injected at every compaction and breaches still happened. Forgetting the text does not explain them.
- 61% of commander turns were no-ops, status polls or relays.
- 36% of commits touched only plans, state, facts or rules.
- `develop` was red for 209 of 785 hours. The most frequent failures were tests on docs wording and directive size.
- About 13% of tests assert CLI behaviour a user can observe (inferred).
- `user_install.rs` is 22.8k lines. It conflicted in only 7 of 869 replayed syncs. Its cost is agent context, not collisions (inferred).
- The repository also holds 24k lines of scripts, 59k lines of tests, 4.4k lines of workflows and about 3,750 old-version baseline files.

The measured rot is mostly scope and process. Cleaning the code without sections 6, 8 and 11 would rebuild the same project.

## 3. Why a harness and not a skill

Skill text cannot keep a mode across compaction, start itself at session open, re-assert each turn or reach subagents. The caveman project solved these with hooks, a state file and per-host installers (inferred from its docs). Hive's own transcripts agree: rules as text did not hold.

## 4. Design principles

**Key principle (maintainer, 2027-01-02): Hive uses what Claude Code, Codex and Antigravity provide, but never relies on it.** The user may change hosts at any moment, and their preferences and workflow come along with nothing to import. It wins over everything below and over any row in section 6 that leaves a feature out because one host has it. [principles.md](../../principles.md) has the full words and the test.

1. **Commitments are typed.** A user instruction is stored with scope, trigger, precedence and what supersedes it. Code resolves conflicts.
2. **State is computed by code.** Ready work, progress and stop conditions come from the CLI, never from agent memory.
3. **Asking does not block.** Questions go to a queue. Only work that depends on the answer waits. Reversible choices with a recommendation proceed and report.
4. **Checks run at the action.** Hooks check spawn, ask, stop and idle. A failing hook fails. Hosts without a hook get the check at the CLI call, and the gap is stated.
5. **One intent store.** Every session reads and writes the same store. A separate human-facing session is a view, not separate state.

Hive fixes what is true and what is forbidden. How to solve the task stays with each host's model. Model choice stays with the user. Hive uses a host feature where there is one, and keeps whatever the user would lose by changing hosts.

Kept from solid-rewrite.md: the SOLID and deep-module table with the deletion test, commands as one exhaustive `enum`, injected network, clock, process, env and home dir with the filesystem root passed as an argument, a don't-do list where every row names its automated check, and the easy install target.

Dropped from solid-rewrite.md: strangler phases, freeze windows, ratchets, characterization tests that pin odd old behaviour, and deprecation periods for old CLI commands.

## 5. Decisions (maintainer, 2026-12-31)

- **Repository.** This repository lives on. Its name and stars stay.
- **Branches.** New code starts with fresh history. The repository ends with three branches: `legacy` (all old work, frozen), `main` (new, default) and `develop` (new, integration).
- **Who commands.** Hooks and CLI only for now. Hive stays inside host sessions. The core is a library so a desktop app can add a launcher later.
- **Release order.** A thin slice on all three hosts first, then the core features, then the rest one per numbered test (section 12).
- **Existing installs.** Clean install. Settings and knowledge must carry over. No in-place upgrade from any old version.

Migration split:

- The agent interprets. It reads the old install, whatever its shape, and writes one import file in the new format.
- Code does the destructive steps. Backup, removal, install and import are CLI commands with the same result every time. The import file is schema-checked.
- Knowledge is Markdown and is copied as it is.

## 6. Feature keep list

The default is out. A feature is built only if it is on this list. Anything else returns when a user need is shown and the maintainer adds it.

| Keep | Shape in the new code |
| --- | --- |
| Install, doctor, backup, import | One command to a green `hive doctor`. Storage cleanup folds into doctor |
| Automatic backup | Added by the maintainer on 2027-01-01. Once a day and before install, uninstall, import and update. At most 10 copies and 200 MB (a setting); the newest always stays. Things that import moved away are the only copy, so Hive never removes them |
| Setup: language, persona, features | One settings schema |
| Projections for three hosts | Generated from one source by host manifests (section 9) |
| Skills | Each of the 34 is re-judged by the same rule. A host-native equivalent wins only when every host has one |
| Commitments, intent store, question queue | Core model. Replaces run checkpoints, handoff prose and the decision log |
| Orchestrator and worker slots | Slots and status in code. The commander only decides |
| Session workspace | Kept, hook-enforced where the host allows |
| Usage monitor | A sensor and a notice. No stop logic |
| Model table | Kept |
| Knowledge as Markdown with prompt injection | Kept. Text search only |
| Project sync | Kept |
| Discord notices | Ported after core |
| Korean language core | A message catalog |
| Interactive checklist | Added by the maintainer on 2027-01-01. A skill and `hive checklist`: questions as a page with buttons, every click saved to JSON, no answer means postponed |

Not built:

| Out | Reason |
| --- | --- |
| `orchestration` envelopes (4k lines) | No activation path today |
| Role messages and mediation (14k), judge quorum (3k) | Experimental. The intent store and question queue cover the need |
| Custom agents (3k) | Hosts have native ones |
| File-protection policy hooks (5k) | Hosts have permission systems |
| Vector search, RAG, cloud sync to Neon, MongoDB and Supabase | With knowledge, 128k lines, 30% of the code. No shown user need yet |
| Usage thresholds, permits and `authorize` | Left over from stopping the user's work, which was already removed |
| Old-version recovery and baselines (34k lines, 3,750 files) | Clean install |
| `hive loop` | Already deleted on develop (ADR-0037) |

## 7. Code structure

Enforced by CI from the first commit, blocking:

- **A line budget per crate and in total.** The first release targets at most 20k lines of product Rust (a guess, set in step 2; step 6 ended at 2.3k). Raising a budget needs a maintainer decision.
- A product file warns at 500 lines and blocks at 1,000.
- Tests live in `tests/` against the public interface.
- Crates are split by domain with a dependency-direction check. The CLI crate only parses and routes.
- No `#[allow]` without a reason and an expiry.
- The size limit is a smell detector. Splitting into shallow files to pass it fails review.

## 8. Repository and process

### Branch layout

Measured on 2026-12-31: 172 remote branches, 160 already merged into `develop`, 12 not merged, 5 open PRs (879, 883, 884, 902, 904), 172 tags, 15 local worktrees. The old `main` is fully inside `develop`. The default branch is `main`. Three rulesets are active: "Protect main", "Develop safety" and "Hive branch naming".

End state: `legacy`, `main`, `develop`. Nothing else.

1. Rename the old `develop` to `legacy`. GitHub retargets the open PRs with the rename.
2. Record the 12 unmerged branch tips on `legacy` with `git merge -s ours`. Their commits become reachable from `legacy` and the `legacy` tree does not change. A real merge would put unreviewed, half-done work into the reference tree and need conflict fixes for no gain.
3. Check: `git branch -r --no-merged origin/legacy` lists nothing except the new branches. No old commit is lost.
4. Close the 5 open PRs with a note that points to `legacy`.
5. Create the new root commit with no parent. Set the default branch to `legacy` for a moment, delete the old `main`, push the new `main`, set it as default, and create `develop` from it. No force-push is used.
6. Delete the other 170 remote branches. Remove the local worktrees and local branches of old work.
7. Re-point the rulesets at the new `main` and `develop`. Make `legacy` read-only.

Tags stay. Published releases and npm versions point at them. `legacy` gets a README line saying it is frozen reference and takes no PRs.

Steps 1, 5, 6 and 7 are hard to undo and run only on the maintainer's word. A ruleset that blocks a step is changed by the maintainer, never worked around.

### Process

- **Old code is reference only.** No file is copied. The one exception is this plan, which the new root commit carries until its items are GitHub issues. Each feature is written from a short behaviour spec. A CI check fails if an old path appears in the new tree.
- **The plan lives in GitHub issues and milestones.** One issue per work item. Progress is the milestone count. The repo holds short ADRs and one `AGENTS.md` of about 50 lines. No `docs/state`, fact fingerprints, source-wiki or decision log.
- No committed derived state. Anything computable is computed on read.
- Scope freeze per version. New findings go to the next milestone by default.
- The commander is woken by events: a decision, a failure or a mergeable PR.
- Rule text stays short. A rule that code can enforce leaves the text.

## 9. Hosts as data

- One declarative manifest per host: file locations, hook events available and the fallback where a hook is missing.
- A host change is a manifest edit, not a code change. No `if host == ...` in callers.
- Skill and directive text has one source. Host copies are generated and never edited by hand.

## 10. CI, build and release

- **One toolchain.** Tooling is `cargo xtask`. No Python scripts.
- **Release tool.** npm packaging is a small `cargo xtask` step. cargo-dist 0.34.0 does not support npm trusted publishing, which this repository uses instead of a stored token (checked in step 2). One distribution channel first: npm.
- Fast checks on a PR. `develop` requires them on an up-to-date branch, so each PR is tested on the merged result. A merge queue is not possible: GitHub offers it only to repositories owned by an organization (maintainer decision, 2026-12-31).
- One release workflow: build once, test those bytes, publish. Cut from a pinned commit.
- The everyday feedback loop is a local or CI build installed on the PC. Numbered public tests are milestones.
- Tests are behaviour tests against the real binary, plus host contract tests. No test reads source text, docs wording or plan state.
- Kept: backup and rollback, checksums, and explicit approval for stable.

## 11. Rot control

- A nightly contract test runs against the latest Claude Code, Codex and Antigravity. A changed hook format shows up there first.
- A dependency update bot opens PRs.
- Unused code and unused dependencies block CI.
- Every compatibility shim carries an expiry date. CI fails after it.
- Settings support the current and the previous schema only. No historical baseline is ever stored.
- Each release notes lines added and lines deleted against the budget.

## 12. Order

1. Freeze scope and the old code. No stable release from it. Close the OV170 list. Collapse the branches into `legacy` (section 8, branch layout).
2. New `main` and `develop`, crate layout, budgets and checks, `cargo xtask`, CI and the release workflow. Size the line budget.
3. **Thin slice on three hosts.** One commitment is stored, injected at session start and enforced at stop, on Claude Code, Codex and Antigravity, and shipped through the new pipeline. This tests hook capability, the largest unknown.
4. Widen the core model: work items, question queue, intent store, settings schema.
5. Install, doctor, import and the agent migration skill.
6. Orchestrator, usage monitor and model table. First numbered test.
7. The rest of the keep list, one feature per numbered test.
8. Real-host acceptance per feature, automated where the host allows.

Remaining work is derived from behaviour specs, not from the old todo. The 74 open proof items covered old code and are void.

## 13. Backlog mapping

All 39 rows of `docs/state/BACKLOG.md` on develop, mapped from their one-line text.

### A. Dissolved by the design (23 rows)

| Backlog row | Where it goes |
| --- | --- |
| Split the `hive-cli` crate | Section 7 |
| Config v1/v2 code, unknown fields kept read-only, `usage_stop` rename | One new settings schema |
| Merge judge and inbox receipt checks | Not built (section 6) |
| Remove `authorize` | Not built (section 6) |
| Changelog fragment per PR | Release notes from merged PRs |
| Full test before merge, batch PRs | Required checks on an up-to-date branch |
| Update sample test as gate, drop version matrix | Clean install removes the matrix |
| Old-version pty check (0.9.0, 0.9.4), nightly update matrix check | Dropped with clean install |
| Split old-version data from product code | Not carried over |
| Interrupted `hive update` finishes itself | Idempotent install steps |
| Session lock fixes, sandbox lock-file failure, `knowledge_lock` Windows flake | Read commands write no lock. One lock design, tested under load |
| Output location inside the work folder | Workspace model |
| Keep earlier instructions, ask on conflict | Typed commitments with precedence |
| Host rule-file length and duplicate check | Build-time check on generated text |
| Stale checkout alert | Session-start hook check |
| `hive plan ready` for product users | State computed by code |
| Raise fixed-rule notice to block | Hook enforcement, decided per rule |
| Remove `website/` | Not in the new tree |
| 0.16.1 owner suggestions | Re-read against the new design |
| `sync-upstream` licence file names | Re-judged with the skills |

### B. Features after core (8 rows)

- Discord notice language, then the Discord server template (0.17.1 plan, 7 items)
- Antigravity built-in workers (0.17.1), blocked until the terms recheck after 2027-01-05
- `StopFailure` limit record
- Skip background measurement when an unselected Codex runs
- Project-only knowledge writes with global read-only
- Desktop app, last. The core is a library so it can attach

### C. Real-host checks (8 rows)

Old proof is void on new code. Each becomes an automated acceptance test where a host allows it, manual otherwise: the eight host checks from 0.12.0, Claude allow, deny, timeout, cancel and resume, Windows and Mac local issues, and monitor recovery under Windows Task Scheduler. Publisher signing waits on a certificate.

## 14. Risks and unknowns

- The keep list cuts features some users may rely on, chiefly vector search and cloud sync. Their data stays importable as Markdown.
- The 20k line budget is a guess.
- Hook capability differs per host. Step 3 exists to find out early.
- Cause labels for the 57 corrections are one reviewer's judgment.
- The throughput comparison's last two periods are 2 to 3 days and overlap a CI change.
- Replacing `main` breaks every existing clone and worktree of the old branches. Other sessions must stop before the branch steps run.
- The 12 unmerged branches hold unfinished 0.17.0 work (project knowledge columns, cloud marks). It is kept as history only and is not built on.
- Work runs in one session through step 6. The foundation is shared by everything, and the old run lost 58% of syncs to conflicts. Parallel sessions start at step 7, one feature per crate.
- Assumed, not decided: the rewrite continues the 0.17.0 version line, and common CLI command names stay where sensible.
