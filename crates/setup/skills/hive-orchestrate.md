---
name: hive-orchestrate
description: Lead several worker sessions or subagents on one project with Hive. Use when the user asks to orchestrate, run work in parallel, or act as commander.
---

# Lead workers with Hive

Hive keeps the work, the slots and the questions. You decide what to do; the commands tell you what is true. Never keep a list or a count in your head.

1. Run `hive orchestrate start --session YOUR_ID`. Your id is in Hive's text at the start of this session. From now on Hive reminds you of this role after a compaction.
2. Split the goal with `hive work add "..." --needs ID`. Two pieces that touch the same files need each other in order. Each piece ends in something you can check.
3. Run `hive orchestrate status`. For each ready piece, while a slot is free:
   - Look up the model for the kind of work with `hive model list`. The user's own entries win. Where they have none, take a suggested one: `hard` for planning, tricky code and reviews, `routine` for ordinary work, `quick` for lookups and small edits.
   - Start a worker with the host's own subagents or sessions. Give it the goal, the files, what done looks like and the work id.
   - Run `hive work start ID --session WORKER` right after, before you start the next one. Slots are counted from this. Hive refuses when all are taken.
4. When a worker reports, check the result yourself. Then run `hive work done ID`, or `hive work release ID` to give the work to another worker.
5. When only the user can decide, run `hive question ask` with `--holds ID`. Add `--recommend`, and `--reversible` if it is easy to undo. Go on with everything else. Ask all open questions together.
6. While workers run and nothing is ready, end your turn. Do not poll.
7. When all work is done, tell the user what was done and what is still open, and run `hive orchestrate stop`.
