# Aigent Hive 0.17.0 migration guide for AI agents

This guide tells an AI agent how to finish an update of Aigent Hive from 0.16.x or an older
supported version to 0.17.0. Hive does most steps by itself. Some steps need a person: the agent
must stop and ask the user at each of them.

Print this guide at any time with `hive migration guide`. The JSON form is
`hive migration guide --output json`. After a user installation or update, the same file is also
at `~/.hive/marketplaces/<host>/plugins/aigent-hive/docs/migrations/0.17.0.md`, where `<host>` is
`codex`, `claude` or `antigravity`.

## Hard rules

Obey these rules in every step.

1. Use only the installed `hive` CLI. Do not copy, re-implement or script around its migration,
   backup, verification or activation logic.
2. Never hand-edit `.hive/project.lock`. Hive writes it. A Git conflict in it has its own remedy
   (see "Refusal codes").
3. Never delete `.hive/project.toml` after Hive created it. From 0.17.0 it holds the project's
   setup answers and approvals.
4. Never approve on the user's behalf. Only the user decides, in their own message or their answer to
   your question:
   - `--approve-protected <digest>` for `hive project upgrade`;
   - `--confirm <digest>` for a preview that changes host settings, the project registry,
     the message archive or the home folder;
   - the update itself (you then pass `--non-interactive --confirm`);
   - a session workspace folder question.
   Show the preview, ask, and wait. After the user approves that exact preview, run the command with
   its digest yourself; never hand it to the user. A changed preview needs a new approval.
5. Never run `claude -p`, never call a model provider API, and never ask for or store provider
   credentials. Never route automated work to Gemini or Antigravity.
6. Keep foreign bytes. Do not change text outside Hive marker blocks, user files, `.omx/`,
   `.omc/` or other tools' settings.
7. Report, do not force. When Hive refuses, read the result `code`, `message` and `next_action`,
   follow the remedy below, and tell the user. Never delete a file, reset Git or edit Hive state
   files to make a refusal go away.
8. Never commit, push or discard changes unless the user asks you to. Show `git status` and the
   exact files, and let the user decide.

## Step 1. Before the update

1. Find the installed version: `hive --version`. Write it down as `<old>`.
2. Check that a route exists:
   - Project harnesses migrate from 0.9.1 through 0.16.1 to 0.17.0
     (route `same-major-0-to-0-v1` in the release migration table).
   - User installations recorded by 0.9.0 or later are updated in place or adopted. An older user
     installation is reinstalled with its knowledge and saved preferences kept.
   - If `<old>` is older than 0.9.1 and a project must move, stop and tell the user: there is no
     automatic project route. Setting up the project again is the user's decision.
3. In every project you will touch, run `git status`. Ask the user to commit or stash open work.
   Hive skips automatic project sync while Hive files have uncommitted changes.
4. Note the newest backup: `hive storage backup list --output json`. Hive writes new verified
   copies to `~/hive-backups/` during the update; this lets you find them later.
5. Optional: if the user wants an extra copy, copy `~/.hive/config/`, `~/.hive/roster.toml` and
   `~/.claude/settings.json` to a folder the user chooses. Never copy credentials.

## Step 2. Update the program

1. Show the user the new version and ask whether to update. After a yes, either
   - run `hive update --non-interactive --confirm` yourself (add `--channel test` for a test
     release). It never waits for an answer. Do not use `--confirm` alone: in a terminal, also a
     pseudo terminal, it still asks setup questions and waits; or
   - let the user run `hive update` in their own terminal, where they see every question.

   If an earlier update stopped at a question, the same command finishes it.
2. Read the result:
   - `hive.update-complete`: continue.
   - `hive.update-complete-pending-input` or `hive.update-input-pending`: optional questions
     remain. The user answers them by running `hive update` again in a terminal.
   - `hive.update-cleanup-pending`: the old program image is still in use. Run the same command
     after it exits.
   - `hive.update-declined`: stop. The user said no.
   - `data.user_edits` in any of these: the update kept Hive files that the user changed. Merge the
     new Hive content into them now, without a separate go-ahead. The `product-update` Skill has the
     steps under "Merge the user's changed Hive files"; they start with
     `hive update repair --output json`.
   - Any other error: stop and report the message.
3. Check `hive --version` shows 0.17.0, then read this guide with
   `hive migration guide --from <old>`.

## Step 3. User-level migrations

Hive changed these things for the user (the `~/.hive` user root and host settings). Do each
check in order.

### 3.1 User installation

- What changed: the plugin package, Skills and the Hive block in the host guidance file
  (`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md` or `~/.gemini/GEMINI.md`) are rewritten for
  0.17.0. Text outside the Hive marker block is kept.
- Automatic: `hive update` refreshes the user installation. An earlier install record that no
  release table knows is adopted when its Hive-only files are unchanged
  (`hive.user-install-complete-after-adoption`). Otherwise Hive backs up to `~/hive-backups/`
  and reinstalls while keeping knowledge and saved preferences
  (`hive.user-install-complete-after-preserving-reinstall` or
  `hive.user-update-complete-after-preserving-reinstall`).
- Verify: `hive install --scope user --hosts <hosts> --validate --output json` must return
  `hive.user-install-valid` or `hive.user-install-multi-host-valid`. Also run `hive doctor`.
- If it exits 5 with `hive.user-install-unverified` or `hive.user-install-multi-host-unverified`,
  a selected host was not checked. This is not a pass. Follow its one `next_action`, then verify
  again.
- If validation reports drift: run `hive update --scope user --hosts <hosts> --dry-run`, show the
  plan to the user, then `hive update --scope user --hosts <hosts> --apply`.
- If a user install was interrupted: `hive install --scope user --hosts <hosts> --recover`.

### 3.2 Host settings ledger (OV170-043)

- What changed: Hive keeps one record of what it changed in `~/.claude/settings.json` (status
  line and browser deny entries) in `~/.hive/state/host-settings.json`. The older per-owner
  files `~/.hive/state/claude-statusline.json` and `~/.hive/state/claude-browser-deny.json` are
  read and move into the ledger at the next write.
- Automatic: everything. `hive uninstall --confirm` reverts exactly what Hive added, and keeps
  and reports entries the user changed later.
- Never edit or delete these state files by hand.

### 3.3 Browser choice and status line (consent)

- What changed: the user setup can deny the browser tools that the user did not choose, and can
  connect the Hive status line in Claude Code. The Hive plugin measures Claude usage by itself
  (terminal 2.1.287, desktop app 2.1.286), so the status line serves only an older Claude Code or
  a place where plugin code is blocked. Both change `~/.claude/settings.json`, so both need
  the user's consent.
- Automatic: nothing is applied without a confirmed preview.
- Commands (before approval the agent runs only `preview` and shows the result):
  - `hive setup --scope user --section tools --claude-browser-deny preview`
  - `hive setup --scope user --section usage --claude-statusline preview`
- The user decides. After the user approves the preview, run
  `... apply --confirm <approval_digest>` or `... revert --confirm <approval_digest>` yourself.
- If the user changed the browser choice, Hive refuses a new apply until the old entries are
  reverted. Report it; do not edit the settings file.

### 3.4 Session workspace folders (OV170-046 to OV170-050)

- What changed: new rules in the Hive guidance block.
  - Rule 1: a session that starts in the home folder itself keeps new files in
    `~/hive-workspace/<YYYY-MM-DD>-<short-name>/`. In Claude Code a Hive hook refuses new items
    directly under the home folder.
  - Rule 2: in any other folder, ask the user once whether to use `<folder>/hive-workspace/` or
    to work directly. A folder with `.hive/` in it or above it is a project and is never asked.
- Answers are saved in `~/.hive/config/folder-workspaces.toml`. In Claude Code a Hive hook saves
  the option the user picks in Hive's question, also when the shell is sandboxed; elsewhere
  `hive workspace set --target <folder> workspace|direct|project` does. Check one folder with
  `hive workspace show --target <folder>`. Save an answer only after the user gave it.
- Tidy the home folder only on request: `hive storage home` previews candidates and changes
  nothing. Moving needs the user's chosen names:
  `hive storage home --move <name> --confirm`. Hive never deletes these items.

### 3.5 Skill renames and removals (OV170-020, OV170-021)

| Old name | 0.17.0 name |
| --- | --- |
| `verified-workflow` | `autonomous-workflow` (removed; the new Skill replaces it) |
| `code-polish` | `ai-slop-cleaner` (the earlier name is restored) |
| `clean-ai-slop`, `engineer-run`, `ralph-loop`, `iterative-execution`, `hive-loop-engineering` | `ai-slop-cleaner` or `autonomous-workflow` |

- Automatic: a request for an old name routes to the new Skill. Saved user setup answers with an
  old name keep working. The full list is in Hive's `retired-names.yml`.
- Agent action: use the new names. If the user's own notes or scripts use an old name, tell the
  user; edit them only when the user asks.

### 3.6 Sub-function roles (OV170-015 to OV170-019)

| Sub-function | 0.17.0 work | Commands |
| --- | --- | --- |
| Apollon | knowledge | `knowledge`, `source-wiki`, `index` |
| Demeter | writing | `prompt`, `korean` |
| Aphrodite (new) | design | `design` |

- Automatic: during 0.17.x an old call such as `hive demeter knowledge` still runs. It prints a
  one-line notice that the command moved. 0.18.0 removes this bridge.
- Agent action: use the new owner in new calls and tell the user about old calls in their
  scripts.

### 3.7 Roles that selected Gemini or Antigravity (OV170-028, OV170-038, OV170-045)

- What changed: Hive refuses Gemini and Antigravity as automated workers, reviewers, judges or
  delegation targets. People can still use agy themselves.
- Automatic: a 0.16.x `roster.toml` still loads. `[providers.gemini]` is ignored. A workspace or
  role provider of `gemini` or `antigravity` falls back to the layer before it (user roster or
  default), with a notice. A custom role that selected Gemini stays, but is refused when it is
  used.
- Verify: `hive roster --target <project> --user-root <home> --output json` and read `notices`.
  `hive msg` and `hive summon` results carry the same notices in `data.roster_notices`.
- Agent action: tell the user which roles fell back. A refused custom role needs a provider,
  model and effort under `[roles.<name>]` that the user chooses.

### 3.8 Earlier installs and the project registry (OV170-024, OV170-026)

- Automatic: adoption and the location rule are part of 3.1.
- If `~/.hive/config/projects.yml` is missing projects, preview a rebuild:
  `hive project registry rebuild --scan <folder> --user-root <home>`. It only adds entries.
  Show the preview; add them with `--confirm <approval-digest>` only after the user agrees.

### 3.9 Message inbox housekeeping (OV170-013, optional)

- `hive msg prune preview --target <project> --user-root <home>` lists finished messages that
  can move to the archive. Nothing is deleted.
- Apply only when the user wants it:
  `hive msg prune apply --confirm <approval-digest> --target <project> --user-root <home>`.
  Undo with `hive msg prune restore --archive <archive-id> --target <project> --user-root <home>`.

### 3.10 Usage notices move to Discord (OV170-053)

- Automatic: `hive update` replaces the Windows background measurement task. The old
  `powershell.exe -WindowStyle Hidden` action is removed by its exact saved form; the new
  action starts the measurement with `conhost.exe --headless`, so no console window appears.
- Hive no longer opens a notice window for usage on any OS. Reached thresholds and quota resets are
  sent as Discord notices. `hive usage monitor status --user-root <home>` shows the current
  readings and thresholds.
- If the user wants these alerts and Discord usage notices are off, tell the user and point
  to `hive setup --scope user --section notifications`.

### 3.11 One Discord bot replaces the webhook

- What changed: Hive uses one Discord bot for every Discord purpose (usage monitor notices,
  mediation notices, decision questions) and no webhook. The token is always read from the
  user environment variable `HIVE_DISCORD_BOT_TOKEN`; the user never chooses a variable name.
  The settings hold only plain channel IDs, which are not secrets.
- Automatic: a saved `usage_monitor.discord.webhook_url_env` and its choice record are dropped
  when Hive reads the settings. Discord stays enabled, and alerts report
  `channel-not-configured` until a channel ID is saved. A project `harness.toml` that still has
  `discord_webhook_url_env` is accepted and the value is ignored until the next project sync.
- Agent action: tell the user to create one bot (Developer Portal → New Application → Bot →
  Reset Token; OAuth2 URL with scope `bot` and View Channel, Send Messages, Add Reactions,
  Read Message History; invite it to their server), set `HIVE_DISCORD_BOT_TOKEN` themselves,
  and enter the channel ID in `hive setup --scope user --section notifications`. The old
  webhook variable is no longer read; the user may delete it. Never ask for, print or store the
  token. `hive discord bot-check` checks its shape locally without calling Discord.

### 3.12 Discord channels follow the user's layout (OV170-060)

- What changed: Hive imposes no channel layout. The user setting `usage_monitor.discord` holds one
  default channel (`default_channel_id`) and, with `layout: split`, an own channel for each
  category given one (`category_channels.<category>`; no entry means the default).
  Categories: `usage-monitor` (reached thresholds and quota resets), `decision` (questions answered by an emoji
  reaction), `mediation` (`hive msg` notices) and `orchestrator` (the worker slot dashboard). A
  saved `loop` channel stays, and the dashboard still follows it. A category goes to its own
  channel when set, else to the default. With no
  channel at all the outcome is `channel-not-configured` and Discord is not called.
- Automatic: a saved single `usage_monitor.discord.channel_id` (and its choice record) moves to
  `default_channel_id` when Hive reads the settings, so every message keeps arriving where it
  did. Nothing is split out automatically.
- Agent action: none required. If the user wants separate channels, point to
  `hive setup --scope user --section notifications` in a terminal. It asks "one channel" or "a
  channel for each kind", then lists the text channels the bot can see by name (read-only
  Discord calls with `HIVE_DISCORD_BOT_TOKEN`), so the user picks instead of typing IDs. Each kind
  offers "Default" first, and a summary is confirmed before saving. Without the token, network or
  a visible channel it asks for channel IDs. Agents and answer files set the IDs directly.
  Example: default `#sessions` for decision and mediation messages, and only usage
  notices in `#usage-monitor`. Test each route with
  `hive discord test --category <usage-monitor|decision|mediation|orchestrator>`.
- Decision answerers (OV170-074): new optional user key `usage_monitor.discord.allowed_user_ids`
  (0 to 8 unique Discord user IDs, absent while empty, removed when Discord is turned off).
  To fill the key, the user runs `hive discord register` (or the new setup step "Decision
  answerer"): the bot posts one message in the decision channel, and the first person who presses
  the check-mark reaction is saved. The found ID is always shown so the user can check it is theirs.
- Message separator: every Hive Discord message now starts with one heavy line
  (`━━━━━━━━━━━━━━━━`) so consecutive messages are easy to tell apart. Nothing to do.
- No-reply choice and waiting time (OV170-075): two new optional user keys.
  `usage_monitor.discord.no_reply_mode` is `auto`, `manual` or `independent` (absent means
  `auto`), and `usage_monitor.discord.decision_wait_seconds` is 60 to 86400 (absent means 1800).
  Both are removed when Discord is turned off. Setup asks them after "Decision answerer" as
  "When nobody answers" and "Waiting time" (30 minutes, 1 hour, 4 hours, 24 hours or typed
  minutes).
  - `auto`: other work continues; the agent stops only when everything left waits for the answer.
  - `manual`: every question stops all work until the answer.
  - `independent`: work that does not need the answer continues.
  - `hive discord ask`, `wait` and `answer` send a question, wait for its emoji answer and record
    an answer given in the session (OV170-417). Without a saved mode the work style "together"
    holds all work and every other one acts as `auto`. An answer is never an approval.
  - Agent action: none required. To change the choice, point to
    `hive setup --scope user --section notifications` in a terminal.

### 3.13 Sub-function names in data (OV170-072)

- What changed: Apollon, Hades and the others are sub-functions. From 0.17.0-test.9 the data
  names say so. The names themselves and headings such as `Apollon 호출` stay.

| Old name | New name | Where |
| --- | --- | --- |
| `[gods]` | `[sub_functions]` | `~/.hive/roster.toml` and `.hive/roster.toml` |
| `god` | `sub_function` | message senders, flow steps, `hive msg` results, alias call `data` |
| `god_display` | `sub_function_display` | `hive msg` flow step results |
| `requester_god` | `requester_sub_function` | decision requests and results |
| `gods` | `sub_functions` | `hive roster` result |

- Automatic: every old name is still read. `hive update` renames `[gods]` in
  `~/.hive/roster.toml` after a verified copy in `~/hive-backups/roster-rename-…/`. The result
  lists it in `data.renamed_settings` (`status` `renamed`, or `refused` with a `reason`). A
  roster that still uses `[gods]` loads with a notice in `hive roster` `notices`.
- Stored messages, flows and decisions keep their old key: their digests cover it, and a
  rewrite would break their receipts. Results always show the new key.
- Agent action: read the new keys in results. If `renamed_settings` says `refused`, show the
  user the reason; the user renames the table by hand. Never edit message, flow or decision
  records.

### 3.14 The usage guard becomes the usage monitor (OV170-254, OV170-255)

- What changed: Hive measures usage, tells the user when a threshold or a quota reset is reached
  and starts no new automatic work at or below it. It never stops a running session or work the
  user asks for. `hive usage-guard status|set|hook` is `hive usage monitor status|set|hook`,
  `hive usage enforce` is `hive usage check`, and the Skill `usage-guard` is `usage-monitor`. An
  old command does not run; it prints one line with the current name.
- Automatic: `hive update`, or the first ordinary command after another kind of install, backs up
  `~/.hive/config/user-setup.yml` and stores it as `schema_version: 3` with `usage_guard` renamed
  to `usage_monitor`. Saved thresholds stay the notice threshold and the automatic-work floor.
  Discord channel IDs and choice records stay. Saved choices to stop work are dropped. A project's
  `harness.toml` keys `usage_guard_enabled` and `discord_guard_enabled` become
  `usage_monitor_enabled` and `discord_notice_enabled` at the next project sync or upgrade.
  Unedited copies of the old Skill are removed; an edited copy stays.
- Agent action: use the new names in scripts and instructions the user owns, after showing the
  user each change. If the command reports that the rename did not finish, the settings still
  apply; show the reason and run `hive update` with the user's approval.
- Before a downgrade below 0.17.0: restore the backed-up settings file. Older releases refuse
  `schema_version: 3`.

### 3.15 One question about a cloud copy (OV170-284)

- What changed: Hive can keep a copy of the knowledge in a free cloud database of the user. It is
  off until the user chooses it, and everything works without it.
- Automatic: `hive update` in the user's terminal asks once at its very end. A run without a
  terminal does not ask; the next session gets the question instead. While a project still waits
  for its conversion, nobody asks and nothing is synced. A computer that is connected already stays
  connected and gets no question.
- Agent action, after every other step: run `hive setup feature claim --id cloud-copy --output json`.
  Only when `data.question_required` is true, ask `data.question` once as a choice question, with its
  `help`, and run only the `command` of the answer. Never answer for the user. No answer means that
  the knowledge stays on this computer; do not ask again.
- A cloud that cannot be reached is no failed update. Report it and go on.
- Before a downgrade below 0.17.0: restore the backed-up `~/.hive/config/user-feature-answers.yml`.
  Older releases refuse its `schema_version: 2`.

### 3.16 `hive loop` is removed (OV170-432)

- What changed: every `hive loop` command ends with `hive.loop-removed` and exit 2. To repeat work
  until it is done, use the app's `/goal` or the `autonomous-workflow` Skill.
- Old records: Hive does not read, move or delete `.hive/loops` or `.hive/runs/*/graph`.
- Agent action: tell the user if their notes or scripts call `hive loop`.

### 3.17 The wrap-up reminder reaches all three apps (OV170-441)

- What changed: the request to finish before a quota runs out now goes to Claude Code, Codex and
  Antigravity. It is a request, not a guarantee. With no saved choice all selected apps get it. A
  saved choice of Claude Code only stays.
- Codex delivers it only after the user approves Hive's hooks (3.18). Antigravity delivers it only
  while its CLI has a measurement from the last 15 minutes.
- Agent action: none required. To add an app or to turn the reminder off, point to
  `hive setup --scope user --section usage`. `HIVE_WRAP_UP_REMINDER=off` also turns it off.

### 3.18 Codex asks again before it runs Hive's hooks (OV170-402)

- What changed: Codex holds back the hooks of a plugin whose files changed, until the user approves
  them again. An update changes Hive's files, so Hive's session notices, automatic handoff and
  wrap-up reminder can stop without a message. The update result and `hive doctor`
  (`hive.doctor-codex-hooks-held`) now say so.
- Agent action: tell the user to approve Hive's hooks, in `/hooks` in the Codex terminal or in
  `Settings > Hooks` in the app. Only the user approves. Never write the approval record and never
  use an option that skips the approval.

### 3.19 Ask before a request reverses an earlier decision (OV170-426)

- What changed: a new rule in the Hive guidance block. When a new request seems to reverse an
  earlier decision of the user, the agent asks before it changes anything, also during
  `autonomous-workflow`. It shows the earlier decision and the new words, and offers: change it,
  keep it, or an exception this time.
- Agent action: apply the rule, also while you finish this update.

### 3.20 One question about the work style (OV170-437)

- What changed: the setup has a work style (`entrust`, `together` or `short`). Whoever updates and
  has not chosen one is asked. Without an answer Hive works as before and asks again later.
- Automatic: `hive update` in the user's terminal asks at its very end. A run without a terminal
  does not ask; the next session asks instead.
- Agent action: in that session, run `hive setup feature claim --id work-style --output json`. Only
  when `data.question_required` is true, ask `data.question` once with the app's question tool and
  run only the `command` of the answer. Never answer for the user. The question about a cloud copy
  (3.15) comes after this one.
- Before a downgrade below 0.17.0 test build 40: restore the backed-up
  `~/.hive/config/user-feature-answers.yml` and `user-setup.yml`. Older releases refuse
  `schema_version: 3` of the first and `work_style` in the second.

## Step 4. Project-level migrations

Do these steps in each project that has a `.hive/` folder.

### 4.1 New project files (OV170-029, OV170-030)

- `.hive/project.toml`: edited by people. It holds `schema_version`, `[hive] range` (for example
  `range = "0.17"`) and, after the move in 4.5, the setup answers and approvals.
- `.hive/project.lock`: written only by Hive. It holds the Hive version, the range, a digest of
  every Hive-managed file and, after the move, the project base ledger.
- Commit both files with the project. Every teammate then needs Hive 0.17.x or later.

### 4.2 Automatic sync at session start (OV170-031, OV170-039)

- The Claude Code plugin runs `hive project sync` when a session opens. Codex can run the same
  command with `--hook codex`. It writes only inside the range and only when no user edit
  overlaps. It never commits.
- It skips the run (`hive.project-sync-skipped`) during a rebase, merge, cherry-pick or revert,
  when Hive files have uncommitted changes, and when Git is not available. It retries at the
  next session.
- `HIVE_PROJECT_SYNC=off` turns automatic sync off. A project without `.hive/` is never touched.
- A project without `project.toml` uses the range of its recorded version. So a 0.16.x project
  is out of range for 0.17.0 until the user accepts it (see 4.3).

### 4.3 Move one project to 0.17.0

1. `git status` must show no uncommitted Hive files.
2. Inspect: `hive project upgrade --target . --scan --output json`.
3. Preview: `hive project upgrade --target . --dry-run --output json`. Show the user the source
   and target version, the changed paths and any `protected_changes`.
4. Apply: `hive project upgrade --target . --apply --output json`.
   - If the result is `hive.project-sync-needs-review` with exit code 3, the update changes a
     file that holds answers or approvals. Show the user `protected_changes` and
     `protected_approval_digest`. Ask the user. After their approval, run
     `hive project upgrade --target . --apply --approve-protected <digest>` yourself.
5. Record and move: `hive project sync --target . --output json`. It creates `project.toml` and
   `project.lock` when they are missing and moves the old settings files (4.5).
   `data.created` and `data.moved_settings` list what changed.
6. Verify (4.7), then show `git status` and ask the user to commit the `.hive/` changes.

Instead of steps 2 to 4, the user may accept automatic sync: create `.hive/project.toml` with
the three lines `schema_version = 1`, `[hive]` and `range = "0.17"`, commit it, and run
`hive project sync --target .`. Raising the range is the user's decision because the whole team
must then use Hive 0.17.x.

### 4.4 Forward only (OV170-040, OV170-045)

- Hive never rewrites a project back to an older render. Package order is
  `-dev` < `-test` < `-test.N` < stable for the same version.
- If the project was synced by a newer Hive or a newer package, sync returns
  `hive.project-sync-older-hive` and changes nothing. Update the global Hive; never downgrade the
  project.
- A project last written by an earlier test package of 0.17.0 syncs forward only when no
  managed file has a local edit.

### 4.5 Old settings files move into project.toml and project.lock (OV170-036)

Each moved setting keeps its old path as its name. Its value is the old file's exact bytes.

| Old path | New location | Protection |
| --- | --- | --- |
| `.hive/config/role-seeds.yml` | `.hive/project.toml` `[sections.roles] content` | user-answer-protected |
| `.hive/config/knowledge-scope.yml` | `.hive/project.toml` `[sections.knowledge] content` | user-answer-protected |
| `.hive/config/approved-skills.yml` | `.hive/project.toml` `[sections.skills] content` | user-consent-protected |
| `.hive/config/approved-hooks.yml` (only when it exists) | `.hive/project.toml` `[sections.hooks] content` | user-consent-protected |
| `.hive/config/project-base.json` | `.hive/project.lock` `[[stored]]` | hive-generated-config |
| `.hive/config/update-state.json` | `.hive/project.lock` `[[stored]]` | hive-generated-config |
| `.hive/config/active-skills.yml` | `.hive/project.lock` `[[stored]]` | hive-generated-config |
| `.hive/config/skill-providers.json` | `.hive/project.lock` `[[stored]]` | hive-generated-config |
| `.hive/config/project-overrides.json` | `.hive/project.lock` `[[stored]]` | hive-generated-config |
| `.hive/setup-answers.yml` | Not moved (Copier answers file); `[sections.setup]` holds only its path and protection | user-answer-protected |
| `.hive/config/capability-resolution.yml`, `.hive/config/harness.toml`, `.hive/config/rag-trust.json` | Not moved | — |

What Hive does automatically:

- `hive project sync` (also the session-start hook) moves the files whenever the version gate
  allows writing: inside the range and not older than the project. It creates `project.toml` if
  it is missing. The result lists `data.moved_settings`. The hook shows a one-time line that
  asks the user to commit.
- `hive project upgrade --apply` moves the files after it applies, but only if `project.toml`
  exists.
- `hive setup` on an existing project and `hive update --target` move the settings back to their
  old files before they write, then move them in again.
- Every reader prefers the new location. For one version it falls back to the old file.
- `hive project sync --check` reports a stale lock on a project that has not moved yet, until
  sync runs.
- A failed move restores every file. A crash between steps leaves at worst identical copies; the
  next sync removes them. The backup in `.hive/backups/project-store/` is removed on success.

What can go wrong, and the remedy:

| Situation | Hive's answer | Remedy |
| --- | --- | --- |
| An old file came back and differs from its stored copy (after `copier update`, a hand edit or a restored old file) | `hive.update-conflict`; nothing changes | Show both copies to the user. The user chooses which copy to delete, then run `hive project sync --target .`. Identical copies are cleaned up without a message. |
| `project.toml` was deleted after the move | `hive.update-conflict`; nothing changes | `git checkout -- .hive/project.toml`, then `hive project sync --target .` |
| `project.lock` has Git conflict markers | The side with the newer Hive version is kept automatically | Same version with different records: the user chooses `git checkout --ours .hive/project.lock` or `git checkout --theirs .hive/project.lock`, then `hive project sync --target .` |
| A teammate uses Hive 0.16.x or older | Their Hive cannot find the base ledger in a moved project | The whole team needs Hive 0.17.x or later. Tell the user before committing the move. |
| A hand-made entry in `project.toml` is below the `# AIGENT-HIVE:SECTIONS` marker line | The write is refused, nothing is dropped | Move the entry above the marker line. Hive rewrites the file from the marker to the end. |
| An agent follows a `harness.toml` `*_file` pointer and finds no file | Expected after the move | Read the matching `[sections.<name>]` in `project.toml` or `[[stored]]` in `project.lock`; its `path` field names the old file. |

Other notes:

- `project.lock` is larger after the move because it contains the base ledger (about 190 KB in
  a typical project).
- Editing a protected section in `project.toml` (skills, hooks, roles, knowledge) keeps the
  approval gate of 4.6.

### 4.6 Protected files need the user's approval (OV170-037)

- Answer-protected: `.hive/setup-answers.yml`, `role-seeds.yml`, `knowledge-scope.yml` and their
  sections. Consent-protected: `approved-skills.yml`, `approved-hooks.yml` and their sections.
- Automatic sync never changes them. A change returns `hive.project-sync-needs-review`,
  `data.protected_changes` and `data.protection_classes`, and writes nothing.
- New schema keys and declared migrations of `.hive/setup-answers.yml` pass without approval.
  Changing or removing an existing answer needs approval.
- Only the user may approve. After they approve the changes you showed, run
  `hive project upgrade --target . --apply --approve-protected <digest>` yourself. The digest is
  `data.protected_approval_digest` from the dry run or the refused apply. Never pass it before that
  approval.

### 4.7 Verify a project (OV170-041, OV170-045)

1. `hive project sync --target . --check --output json`. It writes nothing.
   - `hive.project-sync-checked`: every managed file is `base`, `user-modified`,
     `plugin-provided` or `user-deleted`. A file the user deleted stays deleted; it is listed in
     `data.deleted_files`. Restore it from Git only when the user wants it back.
   - Exit code 5 (`hive.update-release-verification-failed`): the message names each file and
     `next_action` the step that settles it. For a committed local edit that the lock does not
     know, `hive project sync --target .` records it in `.hive/project.lock`, then `--check`
     passes. A protected path returns `hive.project-sync-needs-review` instead (4.6).
2. `hive project upgrade --target . --validate --output json`.
3. `hive doctor`.

### 4.8 Files that stay

- `.hive/config/capability-resolution.yml` stays tracked in Git. It is the record of the
  computer that first set up the project (OV170-033). Do not delete or regenerate it on a
  teammate's computer. Each computer's latest detection is in
  `.hive/runtime/current-capability-resolution.json`, which Git ignores.
- `.hive/setup-answers.yml` stays. It is the Copier answers file.

### 4.9 Project roster renames (OV170-072)

- `hive project sync` (also the session-start hook) renames `[gods]` to `[sub_functions]` in
  `.hive/roster.toml` when the version gate allows writing: inside the range and not older than
  the project. Every other byte, comments included, stays. A copy waits in
  `.hive/backups/project-store/` until the new bytes read back.
- The result lists the file in `changed_paths` and `data.renamed_settings`, and points to this
  section. The hook shows a one-time line that asks the user to commit.
- A form Hive cannot rename exactly (for example a `gods` key inside another table) stays as it
  is with `status` `refused`. The old table still reads.
- Teammates: Hive 0.17.0-test.8 or older cannot read `[sub_functions]`. It stops with
  `unknown field` and writes nothing. Tell the user before committing the rename: the whole team
  needs 0.17.0-test.9 or later. If a teammate cannot update yet, the user may keep `[gods]`:
  `git checkout -- .hive/roster.toml` restores it, and `HIVE_PROJECT_SYNC=off` stops the next
  automatic sync from renaming it again. This Hive reads `[gods]` too.

### 4.10 Repair an upgrade that stopped part-way (OV170-307)

An upgrade can stop when the computer turns off or the program is closed. Hive finishes most of
these by itself. Edits of Hive files alone are no stopped upgrade: the project sync keeps them
and moves the other files forward. When a file changed since the upgrade stopped, the record is
damaged, or only some files moved on, the agent session repairs it without a separate go-ahead:

1. `hive project repair --target <project-root> --output json`. It changes no project file and
   names, per file, the content before the upgrade, from this Hive and now.
2. Decide each file: this Hive's text between the Hive markers, the user's text everywhere else.
   Ask the user only where both changed the same line and the meaning differs.
3. `hive project repair --target <project-root> --finish <decisions.json> --output json`. It backs
   the project up under the backup folder, then finishes or puts every byte back.
4. Verify with 4.7 and tell the user what was merged and where the backup is.

The `project-refresh` Skill has the full steps under "Stopped upgrade repair".

## Refusal codes

| Code | Meaning | Remedy |
| --- | --- | --- |
| `hive.project-sync-skipped` | `data.reason` is `rebase-or-merge`, `uncommitted-hive-changes` or `git-unavailable` | Finish the merge or rebase; ask the user to commit or stash Hive files; install or repair Git. Then run sync again. |
| `hive.project-sync-out-of-range` | The global Hive is outside `[hive] range` | Ask the user. To accept, the user creates or raises the range in `.hive/project.toml`, or runs the steps of 4.3. |
| `hive.project-sync-older-hive` | The project was written by a newer Hive or package | Update the global Hive. Never downgrade the project. |
| `hive.project-sync-needs-review` | Overlapping user edits or protected files | Run `hive project upgrade --target . --dry-run`, show the user, and let the user approve (4.6). |
| `hive.project-sync-no-base` | The project has no Hive base ledger | The project needs one project setup (`hive setup --target .`), which the user starts. |
| `hive.update-conflict` | Two different copies, a deleted `project.toml`, or a lock conflict with equal versions | Follow the message and the table in 4.5. |
| `hive.update-recovery-required` | An interrupted project upgrade left a journal | `hive project upgrade --target . --recover` |
| `hive.project-repair-needed` | An upgrade stopped part-way and needs a decision per file | Follow 4.10. |
| `hive.project-repair-waits` | The user has uncommitted changes in Hive files; nothing changed | Tell the user once. The next session repairs the project after they are committed or undone. |
| `hive.project-repair-refused` | A decision is missing or breaks a rule; nothing changed | Correct each entry of `data.problems` as its `fix` says, then finish again. |
| `hive.project-repair-failed` | The repair could not finish; every byte is back | Correct what the message names, then start 4.10 again. |
| `hive.update-repair-needed` | New Hive content waits for Hive files that the user changed | Merge them as step 2 of "Update the program" says. |
| `hive.update-repair-refused` | A decision is missing or breaks a rule; nothing changed | Correct each entry of `data.problems` as its `fix` says, then finish again. |
| `hive.update-repair-failed` | A host refused the merged files; its files are back | Correct what the message names, then run `hive update repair --output json` again. |
| `hive.doctor-codex-hooks-held` | Codex holds back Hive's hooks until the user approves them | Follow 3.18. |
| `hive.doctor-files-unreadable` | This account may not read the Hive files in `data.unreadable_files` | Tell the user which files. Hive never changes permissions. After the user gives this account permission to read and write them, run `hive update`. |
| `hive.doctor-install-record-damaged` | The record of the Hive files installed in an app is damaged or gone | Run the `hive install` command from `next_action` yourself. It rebuilds the record and keeps the content of files that the user changed. |
| `hive.cloud-update-unfinished` | A project still waits for its conversion, so the optional cloud copy pauses | Finish the update first: run `hive update` and follow what it names. The knowledge on this computer keeps working. |
| `hive.update-invalid-input` | For example an invalid `project.toml`, a missing `schema_version`, or a `schema_version` from a newer Hive | Fix the named line (a missing `schema_version = 1` may be added). For a newer `schema_version`, update the global Hive. Then run `hive project sync --target .`. |
| `hive.update-release-verification-failed` | `--check` found a difference, or a verification failed | See 4.7. |
| `hive.update-migration-unsupported` | No route from the source version | Stop and tell the user. |
| `hive.user-install-conflict` | An installed file lacks exact Hive ownership | Report the path. Do not delete it. |
| `hive.user-install-verification-failed` | The installed files differ from the plan | Run the dry run of 3.1 and report. |
| `hive.msg-flow-provider-refused` | A stored flow step uses Gemini or Antigravity | Tell the user; the user picks another provider (3.7). |
| `hive.loop-removed` | A `hive loop` command, removed in 0.17.0 (3.16) | Use the app's `/goal` or the `autonomous-workflow` Skill. |

## If something went wrong

- Do not try to repair Hive state by hand. Stop and report the code, message and next action.
- User-level copies: `~/hive-backups/<operation>-<unix-time>-<id>/` (for example `install-…` or
  `reinstall-…`) holds verified copies made before Hive changes user files. Host-settings changes
  and registry rebuilds also copy into `~/hive-backups/`. Hive never removes them.
  - List: `hive storage backup list --output json`
  - Restore what a person owns:
    `hive storage backup restore --id <backup>` previews the restore and prints the approval
    digest; `hive storage backup restore --id <backup> --confirm <sha256>` restores. Add `--path <file>` for one file. The user approves the restore.
- Project-level copies: `.hive/backups/project-store/<time>-<pid>/` exists only while a settings
  move runs or after a crash. It holds `project.toml`, `project.lock` and the old files. Prefer
  Git: `git checkout -- .hive/` returns the last committed state; ask the user before you
  discard anything.
- An interrupted project upgrade: `hive project upgrade --target . --recover`. If that fails,
  follow 4.10.
- The first-run migration keeps failing on one machine and blocks other work: set
  `HIVE_FIRST_RUN_MIGRATION=off` for that one command to run it without the migration, then
  report the migration line (it names the backup under `~/hive-backups/<date>/first-run-0.17.0/`).
  Remove the setting afterwards; the next Hive run tries the migration again.
- An interrupted user installation: `hive install --scope user --hosts <hosts> --recover`.
- An interrupted uninstall: `hive uninstall --user-root <home> --resume <operation-id>`.

## Finish

Tell the user:

1. the old and new versions;
2. the result code of each step;
3. the files that changed and still need a commit;
4. every point that waits for the user's approval, asked as a question;
5. anything you could not verify.
