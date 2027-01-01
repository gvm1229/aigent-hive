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
- **Collects questions.** Agents queue a question and go on with the rest.
- **Leads several sessions** with a limit you set, and shows how much of a subscription is used.

## Try the test version

You need Node.js 18 or newer and at least one of the three apps.

```sh
npm install -g aigent-hive@test
hive install
hive setup
```

`hive install` adds hooks and skills to the apps it finds, and ends with a check. `hive setup` asks on one page how you want to work; you can skip anything and change it later, also by telling your agent. In Codex, approve Hive's hooks with `/hooks` after installing and after an update that changes them; until then Codex ignores them. Codex's sandbox also keeps agents from saving to Hive; the check names the one folder to allow. Run `hive install` again after an update or a change of Node version.

Coming from an older Hive? Ask your agent to use the `hive-migrate` skill. Old files are moved to a backup and not deleted.

To leave: `hive uninstall`, then `npm uninstall -g aigent-hive`. Your data stays in `~/.hive`.

## Limits

- Cloud sessions do not run Hive.
- Claude's usage is known only from terminal sessions. Antigravity's is not known yet.
- `hive doctor` shows what does not work in each app on your computer.

## Privacy

Hive runs on your computer and sends nothing anywhere: no telemetry, no crash reports. It never asks for an API key and never reads a sign-in token. Instructions, work and knowledge are plain files in `~/.hive`. So another app can take over when a limit ends a session, Hive keeps your last five messages per project for a week, on this computer only. `hive recent` shows them and `hive recent --forget` deletes them.

## More

- [What Hive is for, and what it never does](https://github.com/gvm1229/aigent-hive/blob/develop/docs/principles.md)
- [The plan](https://github.com/gvm1229/aigent-hive/blob/develop/docs/plans/active/rewrite-from-scratch.md) and the [milestones](https://github.com/gvm1229/aigent-hive/milestones)
- [How a version ships](https://github.com/gvm1229/aigent-hive/blob/develop/docs/release.md)
- Old code: the `legacy` branch, frozen

Licensed under [Apache-2.0](LICENSE). Your own files stay yours.

Three skills build on the work of others, which comes along unchanged with its licence: [im-not-ai](https://github.com/epoko77-ai/im-not-ai), [oh-my-claudecode](https://github.com/Yeachan-Heo/oh-my-claudecode), [hallmark](https://github.com/nutlope/hallmark), [Anthropic's skills](https://github.com/anthropics/skills) and [impeccable](https://github.com/pbakaus/impeccable).
