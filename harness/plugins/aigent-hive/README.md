# Aigent Hive host plugin

Release-generated package for Codex, Claude Code, and Antigravity.

- Canonical Skill source: `harness/skills/`
- Generated Skill projection: `skills/`
- Codex manifest: `.codex-plugin/plugin.json`
- Claude Code manifest: `.claude-plugin/plugin.json`
- Antigravity manifest: `plugin.json` (root `hooks.json` for Antigravity 2.0/Chat, `agy` CLI, and Antigravity IDE)
- Claude status-line capture: opt-in `bin/hive-claude-usage-capture`
- Antigravity status-line capture: `bin/hive-antigravity-usage-capture` (`hive usage capture --host antigravity --stdin-json`)

The plugin's mod (`hooks/usage.ts`) measures Claude usage by itself from Claude Code 2.1.287
(desktop app 2.1.286). Connect the status line only for an older Claude Code or where plugin
code is blocked (consented, reversible):

```sh
hive setup --scope user --section usage --claude-statusline preview
hive setup --scope user --section usage --claude-statusline apply --confirm <approval_digest>
hive setup --scope user --section usage --claude-statusline revert
```

The preview shows the exact `statusLine` change. Apply changes only the `statusLine`
member of `~/.claude/settings.json`, and only with the approval digest from the preview.
An existing status-line command keeps running: the connected command is
`hive usage statusline --host claude --pass-through | <existing command>`, so the
existing command receives the same input and its output stays the status line.
`revert` restores the previous value. A rejected capture never changes the status
line; `hive usage status` and the `hive usage check` warning show its reason.

## Automatic knowledge lookup (Claude Code)

The Claude Code manifest registers one `UserPromptSubmit` hook:
`hive knowledge prompt-context --stdin-json`. For each prompt it runs one local lookup
(top 5, 4 KiB) with the prompt text and the session folder, and adds the matches as
context. The first line always restates the response language saved in user setup, and that a
message in another language does not change it. It writes nothing, never stores the prompt, and
never blocks the prompt: a disabled Global Wiki, an error, or no match adds only that line, and
a missing `hive` command or user setup adds nothing. The same line opens the reminder after a
context compaction. `HIVE_RULE_REMINDER=off` removes the line.
The hook comes with the plugin; it does not change `~/.claude/settings.json`. It is on
by default. To stop it, set `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off` or disable the plugin.
It runs next to other plugins' hooks; Hive does not ask you to remove other harnesses.

## Worker slot check (Claude Code)

The usage monitor hook below first checks new worker sessions, whatever the usage settings are.
A session registered as the orchestrator (`hive session slot takeover`) starts a worker only with
the ticket of a claimed slot in its brief; otherwise that one start is refused with the claim
command, and the turn goes on. A session that writes nothing carries the line
`hive-slot: read-only` instead. Any other session is never refused; from its fourth start on you
see a one-line notice. Cloud sessions, plain subagents and proposals you have not accepted do not
count. Hive stores only the number of starts per session, in the project's slot record, and never
the brief. A record it cannot read lets the start go on with a notice.
`HIVE_USAGE_MONITOR_HOOK=off` turns this check off together with the usage hook. Codex encrypts a
subagent's brief before hooks see it, and Antigravity documents no tool that opens a session, so
neither has this check.

## Workspace folder answer (Claude Code)

In a folder without a saved answer, the session start hook gives the agent one question: use a
workspace folder, work in the folder, or treat it as a project. The Claude Code manifest registers
`hive workspace hook answer --stdin-json` for `PostToolUse` of `AskUserQuestion`, and that hook
saves the option you pick in `~/.hive/config/folder-workspaces.toml`. It works with the Bash
sandbox on, because Claude Code runs hooks outside it, and it adds no permission or sandbox
exception. Any other question, a reworded one or a typed answer is never saved by the hook. If
saving fails, you get one command to run in your own terminal and are not asked again in that
session. `HIVE_WORKSPACE_GUARD=off` turns this off with the other workspace hooks.

## Session title mark (Claude Code)

The Claude Code manifest registers `hive session title-hook --stdin-json` for `UserPromptSubmit`.
When your message starts with `/aigent-hive:orchestrator` or `/orchestrator`, it puts
`[orchestrator] ` before the session title. Claude Code tells the hook only a title that you or a
hook set; without one, the title becomes the first line of your request (up to 60 characters) or
the folder name. It changes nothing else, stores nothing, and any failure leaves the title as it is.
The Claude desktop app keeps its own title, so there the answer of
`hive session slot takeover` asks the session to rename itself with the app's tool. Codex and Antigravity hooks cannot set a session name.

## Antigravity plugin hooks (Antigravity 2.0/Chat, `agy` CLI, Antigravity IDE)

The Antigravity plugin root `hooks.json` registers non-reinvoking lifecycle hooks:

- `SessionStart`: `hive project sync --hook antigravity --stdin-json`, `hive workspace hook session-start --host antigravity --stdin-json`, `hive knowledge rule-reminder --host antigravity --stdin-json`, and `hive run auto-handoff hook --host antigravity --event SessionStart --stdin-json`
- `PreInvocation`: `hive knowledge prompt-context --host antigravity --stdin-json` (on `invocationNum == 0` only) and `hive usage monitor hook --host antigravity --event PreInvocation --stdin-json`
- `PreToolUse`: workspace home-folder guard (`write_file|edit_file|write_to_file|replace_file_content|multi_replace_file_content|run_command`), rule reminder on `ask_question`, and `hive usage monitor hook --host antigravity --event PreToolUse --stdin-json` (`*`)
- `Stop`: `hive run auto-handoff hook --host antigravity --event Stop --stdin-json` saves a handoff record and always answers `{}`. No `Stop` continuation hook is registered under Google Antigravity terms (`OV170-028`).
- Disable switches: `HIVE_PROJECT_SYNC=off`, `HIVE_WORKSPACE_GUARD=off`, `HIVE_RULE_REMINDER=off`, `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off`, `HIVE_USAGE_MONITOR_HOOK=off`, `HIVE_AUTO_HANDOFF=off`. Codex has only the project sync and automatic handoff hooks.

## Automatic handoff (Claude Code, Codex, Antigravity)

When a turn ends, `hive run auto-handoff hook --event Stop` compares the folder's Git state
(branch, commit, changed files) with the last saved one. Only when it differs, Hive replaces one
small record in `~/.hive/runtime/handoffs/`, and checkpoints the project's active Hive run when
there is one. The next session in that folder gets the record as data at `SessionStart`.
The record holds Git facts and an optional note the agent saved with
`hive run auto-handoff save`; never conversation text, tool output, secrets or absolute paths.
A failure never blocks the turn: one short notice per session. Codex runs
these hooks only after you approve them (`/hooks` in the terminal, **Settings > Hooks** in the
app), and asks again after each Hive update, because its approval covers every file of the plugin;
until then it saves nothing. `hive doctor` shows whether Codex is waiting. To stop it, set `HIVE_AUTO_HANDOFF=off` or disable the
plugin. Read a record with `hive run auto-handoff show --target <project> [--all]`.

## Check of the work left (Claude Code, Codex)

After a session ran `hive run open-work --plan <plan> --record <file>` once, the `Stop` hook
`hive run open-work hook` runs the same check at the end of each of its turns. Work that can start
keeps the turn going with the list. The same list does so twice at most, any list six times in a turn
and thirty times a day; then the turn ends and one line tells you what is left, once per list. A
session that commands workers and did not run the check for a day is told to run it. It never goes on
when you interrupt, when the usage monitor asks to wrap up, in another repository, or when something
could only not be checked. When you tell the agent to stop, it runs
`hive run open-work --off --reason "<your words>"`. Hive does not learn that you pressed Esc, so a
notice of another session can start the check again: say that you want to stop. The hook reads the session id and the folder,
never the conversation, and keeps one small count in `~/.hive/runtime/open-work/`. Codex asks you
once to trust the new hook. Turn it off with `HIVE_OPEN_WORK_HOOK=off`. Antigravity has no such hook.

## Usage monitor hook (Claude Code)

The Claude Code manifest also registers `hive usage monitor hook --host claude` for
`UserPromptSubmit` and for every tool (`PreToolUse`). It reads one stored usage reading
that the plugin's mod or the status line wrote, and `rate_limits` in the hook input when
Claude Code sends it. At or below a threshold, prompts and tools go on with a one-line notice.
Only a call that starts a subagent or another session is judged: when a measured limit is at or
below its threshold, that one call is refused until the limit resets, and the turn goes on. A
missing reading lets it start. You decide last: tell the agent to go ahead, and
`hive usage monitor continue --session <id>` lets this session start more until the reset.
`hive usage monitor set --automatic-limit off` ends the refusals, `--advice off` the notices. The hook stores no prompt or tool input and
reads no credential. To stop it, set `HIVE_USAGE_MONITOR_HOOK=off` or disable the plugin.

## Wrap-up reminder

Each host's manifest registers one hook that runs `hive usage monitor remind`: `PostToolBatch` in
Claude Code, `PostToolUse` in Codex and `PreInvocation` in Antigravity. When a stored usage
reading reaches a stage the user chose (by default 20% left, 3% left, and used up while work goes
on), it adds one text for the agent: slow down, save and end the turn, or stop and ask about paid
usage. It is a request, not a guarantee; its effect is confirmed in real Claude Code sessions only.
Codex runs it only after you approve Hive's hooks (`/hooks`). The Antigravity app and IDE hand Hive no
usage value, so there it speaks only while the Antigravity CLI measured one in the last 15 minutes. The
hook only adds text: tools, prompts and turns keep working, and any failure answers `{}`. A
missing or old reading adds nothing. When the user says to go on,
`hive usage monitor continue --session <id>` keeps the session quiet until its limit resets.
The sure way to spend nothing is to turn off paid usage in the account (Claude: Settings > Usage).
Change it with `hive setup --scope user --section usage`; to stop it, set
`HIVE_WRAP_UP_REMINDER=off`.

## Message hook setup

`hive msg hooks apply` changes only the current project's hook file after the preview digest is
confirmed. For Codex, trust the project hooks when Codex shows its trust prompt. For Claude Code
automatic mode, a project permission rule for `Bash(hive msg:*)` in `.claude/settings.json` is your
choice. A `Bash(codex exec:*)` rule removes prompts for every Codex run, including unsafe flags;
prefer approving each run. Check the recorded hook state
with the `hive msg hooks status` command shown after apply; that status does not prove the host
loaded or ran the hook.

## Compatibility

Claude Code resolves `/plugin:skill` commands itself. Hive cannot redirect an old slash-command
name; use the current Skill name shown by the old-name guidance.

Limit: status-line execution in the Claude desktop app Code tab is not verified.
If no measurement arrives there, use Claude Code in a terminal. Work continues with a
missing-measurement warning.

Manual composition without the setup command:

```sh
sh -c 'payload=$(cat); printf "%s" "$payload" | hive-claude-usage-capture; printf "%s" "$payload" | /absolute/path/to/existing-status-command'
```

`scripts/sync-user-plugin.py` refreshes the generated Skill projection.
