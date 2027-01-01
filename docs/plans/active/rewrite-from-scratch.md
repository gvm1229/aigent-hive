# Hive rewrite from scratch

> State: built as 0.17.0-test.42, 2027-01-02. What is left before stable is the maintainer's trial and approval.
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
| Setup: language, persona, features | One settings schema. `hive setup` asks on the checklist page, so an agent cannot fall back to plain text |
| Projections for three hosts | Generated from one source by host manifests (section 9) |
| Skills | Each of the 34 is re-judged by the same rule. A host-native equivalent wins only when every host has one |
| Commitments, intent store, question queue | Core model. Replaces run checkpoints, handoff prose and the decision log |
| Orchestrator and worker slots | Slots and status in code. The commander only decides |
| Session workspace | Kept. Reports, does not block |
| Usage monitor | A sensor, notices at levels the user sets, and one limit: above the level no extra worker starts. The session's own work is never stopped |
| Model table | Kept. Defaults live in this repository, are checked every day against the providers' lists and reach users without a Hive release. The user's choice wins; the maintainer can hold a family back for one version |
| Knowledge as Markdown with prompt injection | Kept, and since 2027-01-02 a second brain: sources, links, topic pages, weekly upkeep with the user's consent, history, connected folders. With the rules against stale memory. Text search with words the agent chooses; in a test on real facts, small models for meaning search added nothing |
| Discord notices and answers | Ported after core |
| Korean language core | A message catalog |
| Interactive checklist | Added by the maintainer on 2027-01-01. A skill and `hive checklist`: questions as a page with buttons, every click saved to JSON, no answer means postponed |
| Added by the maintainer on 2027-01-02, feature by feature | Confidential knowledge, knowledge sync through the user's private Git repository, file protection, AI co-author block, handover between hosts, ten callable names, visible notices with a coloured box in Claude, `hive update`, restore, removal of old Hive files from projects. Section 12 has the shape of each |

Not built:

| Out | Reason |
| --- | --- |
| `orchestration` envelopes (4k lines) | No activation path today |
| Role messages and mediation (14k), judge quorum (3k) | Experimental. The intent store and question queue cover the need |
| Custom agents (3k) | Later, not never: a user's own helpers are tied to one host today |
| Vector database, cloud sync to Neon, MongoDB and Supabase | With knowledge, 128k lines, 30% of the code |
| Project sync and per-project setup | Hive writes no files into projects. A team's rules belong in its own AGENTS.md |
| Background usage monitor | Hooks inside a session give the moment to speak |
| Usage permits and `authorize` | Left over from stopping the user's work, which was already removed |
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

- **One toolchain.** Tooling is `cargo xtask`. No Python scripts. One exception: a single JavaScript file without a build step for Claude's own interface, counted in the line budget.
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
7. The rest of the keep list, in the phases below, with a numbered test at the end of each.
8. Real-host acceptance per feature, automated where the host allows.

### Phases to stable 0.17.0 (decided 2027-01-02)

The maintainer judged 78 old features one by one. Stable needs every item below. Progress is the milestone "Stable 0.17.0", one issue per item. Every item says what happens on a host without the feature, and is checked on a real host: Claude Code and Codex by an agent, Antigravity by the maintainer. A new field in a stored file is optional with a default, and old files are kept as test fixtures. Secrets and values of one computer live in a file that sync and backup never read. Sizes are guesses in product lines.

### Facts that shape it

M measured, D documented by the vendor and not run, I inferred.

| Fact | Source |
| --- | --- |
| A deny from a pre-tool hook holds on Claude with all permissions bypassed | D |
| The same on Codex (`never` + full access) and Antigravity (Turbo) is likely, not stated | I |
| Hooks fail open on all hosts. Only Claude has `onFailure: "block"`. Antigravity ignores exit code 2; only exit 0 with JSON denies. Codex needs a reason in the deny | D, vendor issues |
| Codex reports limit windows by duration; `primary` is not always 5 hours. Our manifest assumes it is, so it can mislabel today | D, M |
| Claude desktop: a mod can read usage (`$.session.usage()`) and draw coloured boxes | D |
| Antigravity CLI gives `quota` to a status line command. Its app has no documented source | D |
| Codex has no local switch for AI co-author lines and may tell the agent to ignore the user's instruction | vendor source |
| An instruction alone failed in the past: an AI co-author line reached `main` of another repository | M (old record) |
| Old facts: 1,265 files with YAML front matter, 739 active, 526 retired. Project folders carry only a hash; the 12 names are in an old backup of `collections.yml` | M |
| Preview browser: Claude desktop was solved with deny entries; the Codex app failed with instruction, command and hook | M (old record) |
| Old search records: words alone found 78 to 80% of reworded and cross-language questions, meaning search 93 to 97%. It cost a 3 second query and a Python helper, and was never used for showing facts automatically. The later work on stale memory fixed most of the harm without it: facts shown automatically were right for 35 of 44 questions instead of 15, and contradictions fell from 4 of 10 to 0. What still failed was rewording and Korean against English | M (old records) |

#### Phase 0. Documents and the recorded bug
- 0.0 Done in #931: the key principle in the plan, principles, AGENTS and both READMEs, and the two lines that contradicted it.
- 0.1 Plan section 6 and `principles.md`: move file protection, cloud sync and usage levels to the keep list; drop project sync; "sends nothing" becomes "sends nothing except to places the user set up (sync remote, Discord) and one daily version check that can be turned off"; the "never holds a key" line gets the Discord webhook exception; "one toolchain" gets the one-file Claude module exception.
- 0.2 Codex usage windows by duration.

#### Phase 1. Gate: two new hook events (about 350)
- 1.1 `prompt` and `pre-tool` in the manifests. Tool names are grouped as data: `edit`, `shell`, `spawn`, `ask`. The core returns nothing, context, or deny with reason. Antigravity has no prompt event, so `PreInvocation` runs it when the user input changed.
- 1.2 Hook failures: an error inside Hive is told to the user in the same reply. Nothing fails closed, because one Hive bug would then block every edit. A hook that never ran is caught by 1.3.
- 1.3 "Last ran" stamp per host and event, compared with the time the hook file last changed, because Codex silently skips changed hooks until approval. Written at most once an hour. Doctor and every `hive` command report "not running since the last change", which covers the Codex approval check and silent failures on every host.
- **Stop point:** deny, context and notice proven on each host in its most open mode, with a measured time limit per tool call. If one host cannot deny, that host gets recovery only and says so.

#### Phase 2. What the user sees (about 800)
- 2.1 Messages in Korean and English for what people read: doctor, install, errors, help. Agent-facing hook text stays English. Early, because every later string uses it.
- 2.2 One notice: name, role, what ran, why, result. Sent in the host's user-visible field where there is one, otherwise printed by the command. Text-only skills call `hive notice`, so they show it too.
- 2.3 The ten names: one data table and ten generated short skills, so `/hades` works and the user can say the name. One short line of description each. A skill name that already belongs to someone else is skipped and reported; today it aborts the whole install. Names are checked against host built-ins (`ship` exists in Claude Code).
- 2.4 Claude module, one plain JavaScript file without a build step, delivered as a Claude plugin: usage in the desktop app first, then the coloured box. Everything works without it.

#### Phase 3. Knowledge (about 950)
- 3.0 Before any file is written: folder layout (shared, private) and project identity across computers (same first commit and same origin, otherwise one question). ASCII file names, title inside the file.
- 3.1 Store and text search. One Markdown file per fact. Scope is project or global.
- 3.1b Rules against stale memory, all proven in the old records: not saving is the default; a changed fact replaces the old one under the same key; an instruction with an end date expires; a fact that the repository already states is not saved; no note that says "this was deleted"; Korean word endings are ignored; up to three other names per fact in Korean and English; a fact is shown automatically only when two words match; near-duplicates fold into the newest.
- 3.2 Convert the old files once, after a backup, and delete the reader later: retired ones go to the backup, respect visibility, take the 12 project names from the backup, tolerate a wrong digest. Codex's sandbox check also covers the knowledge folder.
- 3.3 Confidential is a place: `~/.hive/private/`. It may sync to one destination only, the user's own private knowledge repository, and the sync refuses when that repository is not private. Never to Discord, project repositories or anywhere else. Two settings, sync and backup of confidential facts, both on, each shown with what the user gains and risks either way. `add` refuses text that looks like personal data unless the caller says confidential or not personal. Doctor fails if the folder is inside a project's Git work tree.
- 3.4 Show related facts on each prompt: at most 5, a length limit and a score floor.
- 3.5 Capture skill.
- 3.6 Host memory: setup asks. Recommend moving what is there into Hive once, then off, where a switch exists (Claude, Codex). Where none is documented (Antigravity), both stay, and the agent is reminded to move new host memories into Hive. The agent changes the setting on a yes. Each old memory is compared with Hive's facts on the same subject: the newer one wins by date and the older is retired, a memory that points at something gone is dropped, and what the dates cannot settle goes to the user on one checklist page. Nothing is lost: retired text goes to the backup.
- 3.8 Where a fact comes from: who said it and when, or the file or link that shows it. The source itself is not copied.
- 3.9 Links between facts, written `[[key]]`. A search also names the linked facts. No picture of them.
- 3.10 Topic pages: when several facts share a subject, one page sums them up and links them. A new session sees the list of page titles, so it knows what there is to know.
- 3.11 Upkeep once a week: Hive finds facts that ended, say nearly the same, have broken links or no source. The agent proposes changes on a checklist page, and only what the user allows is done. Contradictions are shown side by side and never merged on their own.
- 3.12 History of changed and removed facts with reason and date, never shown to agents. Forgetting for good clears it there too.
- 3.13 Other folders of Markdown that the user connects, read only. Setup asks, skipping is fine, and it can change at any time. Hive never changes, copies or syncs them, and shows title, first lines and place.
- 3.7 The search test. Done on 2027-01-02, see [search-test.md](../../research/search-test.md): with words that an agent chooses, the right fact is among the ten shown for 35 of 40 reworded or cross-language questions. Small models for meaning search find 22 alone and do not add to the 35. So no meaning search. Agents are told to search with their own words, and facts get names in both languages.

#### Phase 4. Guard checks on the gate (about 900, 4.1 on its own)
- 4.1 File protection. Prevention: deny edits of protected paths, and shell commands that name them delete a folder above them, or run `git clean -x`. `git reset --hard` and similar are refused only when uncommitted changes would be lost at that moment. Recovery on every host: a comparison at stop and a loud report; files the user protects by name also get a copy and `hive protect restore`, refreshed only when the user accepts a change. Secret files such as `.env*` are only remembered by name: one that is gone or empty is reported, and Hive never stores their content. An ordinary edit of one is not reported. Default list: `.env*`, Hive's state and settings, the hosts' hook files. Honest promise: detection always, restore for files the user names, prevention mostly.
- 4.2 AI co-author lines: deny a commit command that contains one, and at stop remind once about commits made on this branch since the session began. Amend only the last, unpushed commit; otherwise tell the user. Text that cloud sessions add to pull requests is out of reach and is said so. The block is on by default for everyone and can be turned off. Claude's own `attribution` setting is offered in setup.
- 4.3 Worker limit at the moment a worker starts, commander session only.
- 4.4 Show the matching instructions before the agent asks a question.
- 4.5 Workspace: outside a project, results go to a dated folder; report, do not block.
- 4.7 Claude desktop: a rule that blocks the built-in preview browser when the user prefers their own. The Codex app is a stated limit.
- 4.6 Likely conflicts when an instruction is added: show similar ones, the agent asks.

#### Phase 5. Usage (about 350)
- 5.0 The reading is cached for a minute. An unknown reading never counts as over the level.
- 5.1 Warning levels per host and window. 80 is only the recommended value.
- 5.2 Reminder inside a session, once per window, at prompt and pre-tool.
- 5.3 Advice computed by code. Above the user's hold level a new extra worker is refused. The session's own work is never stopped.
- Never for usage: reading a sign-in token or calling an undocumented address.
- 5.4 Claude desktop through 2.4, Antigravity through `agy usage`, its documented read-only command, the only `agy` command Hive may run. Whether the app shows the same numbers needs a check.
- 5.6 Model table that stays current without a Hive release. Defaults live in one file in this repository. A daily GitHub Action compares it with the providers' official model lists and updates it. It writes to the branch `chore/models`, since no Action may open or merge a pull request. GitHub runs schedules only from `main`, so the job starts with the stable release. Hive fetches it with the daily version check. The user's own choice always wins. The maintainer can hold a family back: "GPT stays at 6.1, skip 6.2" holds until a version after 6.2 appears, then updates resume.
- 5.5 Each notice names what is left on the other hosts.

#### Phase 6. Setup without typing (about 350)
- 6.1 `hive setup` builds the questions from the settings and opens the checklist page, so the agent cannot fall back to plain text. The page gets choices and numbers. Covers language, style, work style, levels, memory, backup place, attribution.
  Without a browser the same questions are printed for the terminal. Work style is one setting and one briefing line.
- 6.2 user-setup skill for changes by talking.
- 6.4 A host installed after Hive has no hooks. The next session elsewhere, and every `hive` command, says "found Codex; run `hive install`".
- 6.3 `slots N --hours 4` returns by itself, on its own.

#### Phase 7. Safety of data and updates (about 500)
- 7.1 Backup list and restore, present state copied first.
- 7.2 Backup place and limits chosen by the user.
- 7.3 Space used in doctor and cleanup of Hive's leftovers.
- 7.4 `hive update`: backup, install, check. Windows cannot replace a running program, so this is tested first on Windows.
- 7.5 New version notice, once a day, can be turned off.
- 7.6 Remove old Hive's files from a project the user names: marked blocks only, edited files kept, list shown first, knowledge moved into the store, nothing deleted. Uses the import file that exists today.

#### Phase 8. Skills (about 300 plus text)
- 8.1 autonomous-workflow, wrap-up, ship, research-best-practices. Skills name capabilities, not host tools.
- 8.2 Upstream lock: repository, commit, licence, hash. Fetched from upstream, never from legacy. `cargo xtask upstream check` is part of every check; `update` fetches the newest text, and a person reviews the difference in a pull request.
  Hive's own rules sit in a separate file per skill and win over the upstream text.
- 8.3 humanize-kor on im-not-ai. 8.4 ai-slop-cleaner on oh-my-claudecode and hallmark. 8.5 design-curate on three sources: frontend-design, impeccable and hallmark. The fourth of the old skill, web-artifacts-builder, is mostly scripts for one host and stays out.

#### Phase 9. Changing hosts and computers (about 700)
- 9.1 Handover that is always ready, so nobody has to stop early. While working, the agent keeps a short note (done, next, why) on the work item, or one per project. Hive keeps the user's last five messages per project on this computer only. It never blocks or ends a session because of usage: the user can go on to 100%. At the level it says once that the work can move at any time. The next host shows the note, also for work another session held, and can take it over. Today that is refused. Branch, changed files and last commit are read from Git at that moment, never stored. The text says: do not ask again, do not start over, check what is already done.
- 9.2 Review by another provider: a work item with a note, described in a skill: only the diff, only faults against the request, breakage and things that must not be published, at most two rounds, and say openly when no review happened. No new mechanism, no automatic start.
- 9.3 Sync through a private Git repository. The agent sets it up after one yes, credentials stay with Git. Runs in the background, one fact per file, both versions kept on conflict, never a forced push. Knowledge, instructions and shared settings sync; values of one computer, secrets and the last messages do not. The personal-data check runs before each push.

#### Phase 10. Discord, then release
- 10.1 Notices through a webhook (about 200).
- 10.2 Answers by emoji, in 0.17.0. The bot token stays on this computer. `hive question wait` runs in the background of a session and ends when the answer arrives, which wakes the agent where the host supports that. A session that already ended sees the answer when it next opens. Hive says so.
- 10.3 Stable release path, notes for 0.16.1 users, a trial by the maintainer, then the explicit approval.

Order: 7.1 to 7.3 come before 3.2 and 4.1, which rely on restore. These need no gate and run beside phase 1 while it waits for host checks: 0.2, 2.1, 3.0 to 3.3, 4.6, 7, 8.1, 8.2, 9.1.

It works when:

| Phase | It works when |
| --- | --- |
| 1 | On each host in its most open mode, an edit of a protected test file is refused and the user sees why. A changed, unapproved Codex hook is reported |
| 2 | The same function gives the same notice text on all three hosts, in Korean and English |
| 3 | A fact saved in Claude Code shows up in the first prompt of a Codex session. One with a phone number is refused without a flag |
| 4 | A protected file deleted in a way the gate cannot see is named at stop. No copy of `.env` exists under `~/.hive` or the backups |
| 5 | The reminder appears once. A second worker is refused and the first keeps running |
| 6 | The settings match every click, with no agent turn between |
| 7 | Restore brings old settings back and keeps a copy of the newer ones. Update works on Windows with another session open |
| 8 | One changed byte in an upstream file fails the check |
| 9 | Work and its note from a closed Claude session are taken over in Codex. A fact from computer A is on B after one session start; a confidential one too, and only when the repository is private |
| 10 | A question reaches Discord without confidential text |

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

- The keep list cuts features some users may rely on, chiefly custom agents. Their data stays importable as Markdown.
- The 20k line budget is a guess.
- Hook capability differs per host. Step 3 exists to find out early.
- Cause labels for the 57 corrections are one reviewer's judgment.
- The throughput comparison's last two periods are 2 to 3 days and overlap a CI change.
- Replacing `main` breaks every existing clone and worktree of the old branches. Other sessions must stop before the branch steps run.
- The 12 unmerged branches hold unfinished 0.17.0 work (project knowledge columns, cloud marks). It is kept as history only and is not built on.
- Work runs in one session through step 6. The foundation is shared by everything, and the old run lost 58% of syncs to conflicts. Parallel sessions start at step 7, one feature per crate.
- Assumed, not decided: the rewrite continues the 0.17.0 version line, and common CLI command names stay where sensible.
