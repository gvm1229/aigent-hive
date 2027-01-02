---
name: hive-migrate
description: Move from an old Aigent Hive (0.17.0-test.39 or earlier) to the new one, keeping the user's settings, knowledge and standing instructions. Use when `hive doctor` reports an old Hive or the user asks to migrate or import.
---

# Move from an old Hive

**If the old version is still installed** (`hive --version` shows 0.16 or 0.17.0-test.39 or earlier), the easiest start is its own `hive uninstall --dry-run`, and after a yes `hive uninstall --confirm`. It takes its rules, plugin and monitor out and keeps the knowledge. Then the user installs the new Hive, and you go on below.

You read the old install and write one file. `hive import` does every step that changes something, and moves old files to a backup instead of deleting them. Never move, edit or delete old files yourself.

1. Look, without changing anything. Old versions differ, so read what is there:
   - `~/.hive/config/*.yml`: language, persona, features.
   - `~/.hive/knowledge/`: Markdown to keep.
   - Every other entry in `~/.hive`, except `projects`, `settings.toml`, `local`, `private`, `checklists` and `bin`, which are new.
   - `statusLine` in `~/.claude/settings.json` when its command names `hive usage statusline`. `hive install` puts its own there, so tell the user if it does not.
   - `~/.agents/directives/00-hive-user.md`, and `aigent-hive` under `~/.gemini/config/skills` and `~/.gemini/config/plugins`.
   - A second program: `~/.local/bin/hive` or `%LOCALAPPDATA%\AigentHive\bin\hive.exe` from the old installer. If `hive --version` still shows an old version, it comes first on the PATH. Tell the user which one to remove.
   - On Windows a scheduled task whose name starts with `AigentHive-UsageMonitor`. Show the user how to remove it, for example with `schtasks /Delete /TN NAME`.
   - Hive's blocks in the user's rule files: `CLAUDE.md`, `AGENTS.md`, `GEMINI.md` in the home folder and in `~/.claude`, `~/.codex`, `~/.gemini`. A block starts and ends with a marker line that names Hive.
   - The plugin of 0.16: `aigent-hive@aigent-hive` in `enabledPlugins` of `~/.claude/settings.json`, and the same in Codex's `config.toml`. The app removes it itself, see step 4.
   - Skills, plugins and agents that Hive wrote in `~/.claude`, `~/.codex`, `~/.gemini`, `~/.agents`. If you cannot tell whether Hive wrote something, leave it out and tell the user.
2. Write `hive-import.toml` in the current folder. Leave out what does not apply. Use full paths.

   ```toml
   schema = 1
   language = "ko"                      # en or ko
   persona = "How the user wants agents to talk, in one or two sentences"
   knowledge = "/home/me/.hive/knowledge"
   remove = ["/home/me/.hive/config", "/home/me/.hive/knowledge"]

   [[cut]]
   file = "/home/me/.claude/CLAUDE.md"
   from = "the whole first line of the block"
   to = "the whole last line of the block"

   [[commitments]]
   project = "/home/me/code/app"
   text = "A standing instruction from the user that still holds"
   ```

   On Windows, put paths in single quotes: `'C:\Users\me\.hive\config'`.
3. Run `hive import hive-import.toml`. It checks the file and lists the steps without doing them. Show the list to the user and ask whether to go on.
4. After a yes, first let the apps remove the old plugin where there is one: `claude plugin uninstall aigent-hive@aigent-hive`, then `claude plugin marketplace remove aigent-hive`; in Codex the matching commands of `codex plugin`. Then run `hive import hive-import.toml --yes` and `hive install`.
5. Run `hive doctor` and fix what it reports. If it names facts of an old Hive, run `hive knowledge convert`. With `--projects` and the old `collections.yml` (in `~/.hive/config`, or in a backup under `~/hive-backups`) each fact also finds its project.
6. Give the moved facts other names, or a question in the other language will not find them. In each project folder and once anywhere: `hive knowledge list --unnamed` shows them, and `hive knowledge name KEY "NAME IN THE USER'S LANGUAGE" "ENGLISH NAME" "ANOTHER WORDING"` sets them: what the user would call the subject, 1 to 5 words each. With many facts, give batches to helpers.
7. Some things the user told the old Hive are settings now, such as web pages in their own browser instead of the app's. `hive settings show` lists the settings. Search the moved facts for each one that is still at its default, and ask the user about every setting that a fact speaks against.
8. Ask in which projects they used the old Hive. For each one run `hive clean FOLDER`, show the list, and after a yes run it again with `--yes`. Files that somebody changed stay; look at them with the user. Nothing is committed.
9. Tell the user where the backup is, what moved over and what you left out.
