# Aigent Hive

**English** | [한국어](https://github.com/gvm1229/aigent-hive/blob/develop/README.ko.md)

A small harness for Claude Code, Codex and Antigravity. It keeps agents from forgetting your instructions, losing track of work and stalling on choices.

**Change apps whenever you like.** Hive uses what each app offers but depends on none of them. Your preferences, instructions and work live in Hive, so they are there when you open another app, with nothing to import.

> Hive was rebuilt from scratch for 0.17.0. Only numbered tests of it exist. npm's default version, 0.16.1, is still the old code.

## What it does

- **Keeps your instructions.** They are stored per project and shown again in every new session, in all three apps.
- **Keeps track of work.** Agents see what is ready, what waits and what is done. Hive computes it, so nobody has to remember.
- **Holds an early stop.** An agent that wants to stop with open work is reminded once.
- **Remembers what matters.** Facts about you and your projects are plain Markdown files with a source, links and topic pages. Agents search them in every app. What is personal is kept apart, and nothing is tidied up without your consent. You can also connect folders of your own notes; Hive only reads them.
- **Collects questions.** Agents queue a question and go on with the rest. If you connect your own Discord channel and bot, you can answer there with one click.
- **Leads several sessions** with a limit you set, shows how much of each subscription is used, and passes work on when a limit ends a session.
- **Keeps files safe.** Commands that would delete your `.env`, files you protect or work that is not committed are refused, also when an app runs with every permission open. What happens all the same is reported when the agent stops.
- **Keeps AI credits out of your commits.** Agents may not add lines such as "Co-Authored-By: Claude". `hive settings ai-attribution true` allows them.
- **Tells you what ran.** Ten parts of Hive have names, such as Hades for removing and guarding. You can call them by name, and each says what it did and why.
- **Brings skills along**: working without stopping, closing a session, one commit per problem, research, natural Korean, cleaning up AI slop, and design.
- **Syncs your computers** through a private Git repository of your own, if you want that.

## Try the test version

You need Node.js 18 or newer and at least one of the three apps.

```sh
npm install -g aigent-hive@test
hive install
hive setup
```

`hive install` adds hooks and skills to the apps it finds, and ends with a check. `hive setup` asks on one page how you want to work; you can skip anything and change it later, also by telling your agent. In Codex, approve Hive's hooks with `/hooks` after installing and after an update that changes them; until then Codex ignores them. Codex's sandbox also keeps agents from saving to Hive; the check names the one folder to allow. `hive update` installs a newer version later; Hive looks for one once a day and tells you.

Coming from an older Hive? Ask your agent to use the `hive-migrate` skill. Old files are moved to a backup and not deleted. `hive clean PROJECT` takes what an old Hive left in a project out of it.

To leave: `hive uninstall`, then `npm uninstall -g aigent-hive`. Your data stays in `~/.hive`, and its copies in `~/hive-backups`.

## Limits

- Seen working in real sessions on Windows: Claude Code's desktop app, and Codex with every permission open. macOS and Linux are tested by machines only.
- Cloud sessions do not run Hive.
- No check can read every command, so a file can still be lost in a way Hive does not see coming. It tells you then, and restores the files you protected.
- Usage is as fresh as the apps allow: Claude's while a session is open, Antigravity's while you work there or when you run `hive usage`.
- `hive doctor` shows what does not work in each app on your computer.

## Privacy

Hive runs on your computer. No telemetry, no crash reports, no model of its own. It never asks for the key of a model provider and never reads a sign-in token. Instructions, work and knowledge are plain files in `~/.hive`.

It goes online only for this:

- Once a day it asks npm for the newest version and GitHub for a list of suggested models. That sends nothing about you, and `hive settings update-check false` turns it off.
- The sync, if you connect a repository. Hive refuses one that anyone can read. Confidential facts go along unless you turn that off.
- Discord, if you connect it. What looks personal or confidential is not sent. The keys stay on this computer, and Hive never prints them. Needs `curl`, which Windows, macOS and most Linux systems have.
- Antigravity's own command for usage, while you work there or when you run `hive usage`. It contacts Google.

So another app can take over when a limit ends a session, Hive keeps your last five messages per project for a week, on this computer only. `hive recent` shows them and `hive recent --forget` deletes them.

## More

- [What Hive is for, and what it never does](https://github.com/gvm1229/aigent-hive/blob/develop/docs/principles.md)
- [The plan](https://github.com/gvm1229/aigent-hive/blob/develop/docs/plans/active/rewrite-from-scratch.md) and the [milestones](https://github.com/gvm1229/aigent-hive/milestones)
- [How a version ships](https://github.com/gvm1229/aigent-hive/blob/develop/docs/release.md)
- Old code: the `legacy` branch, frozen

Licensed under [Apache-2.0](LICENSE). Your own files stay yours.

Three skills build on the work of others, which comes along unchanged with its licence: [im-not-ai](https://github.com/epoko77-ai/im-not-ai), [oh-my-claudecode](https://github.com/Yeachan-Heo/oh-my-claudecode), [hallmark](https://github.com/nutlope/hallmark), [Anthropic's skills](https://github.com/anthropics/skills) and [impeccable](https://github.com/pbakaus/impeccable).
