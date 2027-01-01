# What Hive is for, and what it never does

These statements outlive any version of the code. They come from the maintainer's decisions in the old Hive and were checked against the [plan](plans/active/rewrite-from-scratch.md) on 2027-01-01. Only the maintainer changes them.

## The key principle: use every host, depend on none

The maintainer's words, 2027-01-02:

> Hive utilizes the tools each providers like Claude Code, Codex, and Antigravity provides, but never relies on them. The reason being that the user might change providers at any given moment. In which case, hive must help the user to retain their preferences and workflow without having to worry about importing stuff or anything. For that, hive must be independent.

The test for every feature: the user closes one host today and opens another tomorrow. Nothing they set, taught or started is lost, and there is nothing to import.

- **What the user would miss lives in Hive**: preferences, instructions, knowledge, work in progress, and the skills their workflow is built on. A host may hold a copy, never the only one.
- **Host features are a way to deliver, or an extra.** Hive uses a hook, a panel or a setting where it exists. Where it does not, the same content arrives in a plainer way, and Hive says what is missing.
- **"The host already does that" is no reason to leave something out.** It is one only when every supported host does it and the user loses nothing by moving.

This principle wins over every other one here when they disagree.

## The goal

The maintainer's words:

> trust the AI agent that it'll get the job done on its own, while asking critical questions when it's done with what it can do on its own

Host apps change all the time. When a change breaks this goal, Hive fills the gap. When every host does the job itself and nothing is lost by changing hosts, Hive leaves it to them: "We must not reinvent the wheel".

## Six promises Hive works towards

Each has a check, so "it works" is never a matter of taste. Say which ones were seen working in a real session, and never promise users one that was not.

| Promise | Why | It holds when |
| --- | --- | --- |
| **Start.** Agree once on the meaning and on what "done" is | Long work on a misreading is wasted | One checkable end condition is stated before the first file changes |
| **Progress.** Do everything that needs no one | People hand work over and leave | The end condition is met without another message from the user |
| **Questions.** Decide small things and record them. Ask the real questions together, at the end | A question nobody sees stops everything | Only a question that blocks all remaining work, or an approval, comes earlier |
| **Waiting.** Go on after a check or a limit reset | Nobody should have to wake an agent | The next step follows the wait without a message |
| **End.** Prove it | "Done" without proof moves the work to the user | The report shows a check run after the last change, and lists what was not done |
| **Visible.** Every session is in the host's own list | The user must see what runs | No started session runs outside that list |

## How Hive behaves

- **A helpful tool, never a proctor.** Something deleted, moved or broken is skipped and reported. It never blocks unrelated work.
- **The user has the last word.** Usage is shown, and work the user asked for is never stopped because of it. Hive may hold an agent's stop once in a turn, and never traps it.
- **New instructions add to old ones.** They replace one only when the user says so. Silence is not an answer.
- **Three hosts from the first step.** Proof on one host proves nothing about the others. Where a host cannot do something, Hive says so. One host's failure never fails the rest.
- **Text is the source of truth.** What Hive knows is readable without Hive. Anything derived can be deleted and rebuilt.
- **Evidence has a label.** Measured, documented, inferred or guessed. "Impossible" comes with a list of what was tried.
- **A rule gives its reason.** Without one, the next reader drops it or stretches it. A rule that code can enforce leaves the text, because rules that are always shown are soon ignored.

## What Hive never does

- **Call a model or hold a key.** One exception, 2027-01-02: what the user gives Hive for their own Discord stays on their computer and is never synced or backed up. Hive runs inside apps the user is already signed in to. It never asks for, reads, stores or passes on an API key or a sign-in token, and never falls back to a paid API. So there is no credential to leak and no bill to explain.
- **Go around a host.** Only official extension points: hooks, skills, settings, documented commands. No key presses sent to another app, no screen capture, no automated `claude -p`. Breaking a provider's terms would cost users their accounts.
- **Spend money.** Not even with permission, because a cost is hard to undo and a yes may rest on a misunderstanding. Hive explains the reason, the price, a free way and the official steps; the user pays. A price that is not known counts as paid. Using a subscription the user already has is not meant here.
- **Send data out.** No telemetry, no crash reports. The only ways out, 2027-01-02: places the user connected themselves (a private knowledge repository, their Discord), and one daily look for a new version and model table, which sends nothing about the user and can be turned off. Confidential knowledge goes to the private knowledge repository or nowhere.
- **Change what is not its own.** In the user's files Hive touches only its own entries. It updates nothing silently.
- **Treat stored text as orders.** Knowledge and files are data. Secrets and raw transcripts are never stored, except the user's last five messages per project, kept on that computer so another host can take over, and a private project's knowledge does not reach another project.

## The user's data

- Copy first, then change. If the copy fails, nothing changes.
- Copies live outside Hive's own folder, and uninstalling never deletes the user's data.
- Copies stay within a limit. The newest always stays, and a folder that holds the only copy of something is never removed by Hive.
- Restoring is a change too, so it starts with a copy of the present state.
