---
name: user-setup
description: Set up Hive or change how it behaves by talking, such as the language, tone, number of workers, warning levels, backups or connected folders. Use when the user asks to set up, configure or change Hive, or after Hive was installed for the first time.
---

# Change Hive's settings for the user

**First setup, or several changes at once:** run `hive setup` as a background command with no time limit. Add `--language ko` or `--language en`, the language you speak with the user. It opens a page in their browser and ends when they press the finish button. Give them the address it prints, and say in one sentence what the page is for. Never ask these questions in plain text yourself. On a computer without a browser, ask the user to run `hive setup --terminal` themselves.

When it ends, do what it lists under "For the agent". Nothing else needs you.

**One change:** run the command and say in one sentence what changed.

| The user wants | Command |
| --- | --- |
| See everything | `hive settings show` |
| Another language or tone | `hive settings language ko`, `hive settings persona "..."` |
| Another way of working | `hive settings work-style hand-over`, `together` or `short` |
| More or fewer workers | `hive settings slots 4`, or for a while `hive settings slots 6 --hours 4` |
| Earlier or later warnings | `hive settings usage-notice 70`, `--host codex`, `--limit "7 days"` |
| Backups elsewhere or smaller | `hive settings backup-place FOLDER`, `hive settings backup-limit 100` |
| Their own notes searched too | `hive knowledge connect FOLDER` |
| A file kept safe | `hive protect add FILE` |
| Questions and notices in Discord | ask them to run `hive discord connect` in their own terminal. It asks for keys that you must not see |
| The same Hive on another computer | see below |

`hive settings --help` shows the rest. Only change what the user asked for.

# Sync between computers

Only when the user said yes to it, here or in `hive setup`.

1. Ask whether they have a private repository for this. If not, offer to create one and name it, for example with `gh repo create hive-knowledge --private`. Wait for the yes. It holds nothing but Hive's files.
2. Run `hive sync connect ADDRESS`. Hive checks that strangers cannot read it, and refuses if they can. Signing in is Git's business: never ask for a password or a token.
3. On every other computer install Hive and run the same `hive sync connect ADDRESS`.

When two computers changed the same fact, Hive keeps both as `KEY` and `KEY-other-1`. Show them to the user, and keep the one they choose.

# Move an app's own memory into Hive

Only when the user said yes to it, here or in `hive setup`.

1. Read the files that `hive setup` named. Never change or delete them.
2. Leave out what the knowledge-capture skill would not save, and what points at something that is gone.
3. For each one that is left, run `hive knowledge search` on its subject.
   - Hive has nothing: save it, with `--from "APP memory, DATE"`. A memory that belongs to one project is saved from that project's folder; one about the user gets `--global`.
   - Both say the same: nothing to do.
   - They differ: compare the dates, the file's for the app and `added` in `hive knowledge show` for Hive. The newer one wins. Use the same key with `--because`.
   - The dates do not settle it: collect it.
4. Put what you collected on one page with the interactive-checklist skill, both texts side by side.
5. Turn the app's memory off as `hive setup` said, and tell the user how to turn it on again.

Where an app has no switch for its memory, both stay. When you notice something lasting in the app's memory, save it in Hive too.
