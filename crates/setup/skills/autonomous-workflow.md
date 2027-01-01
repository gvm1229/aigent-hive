---
name: autonomous-workflow
description: Finish everything that can be done without the user, decide small things, and ask the rest once at the end. Use when the user asks to work on their own, not to stop midway, or to save questions for the end.
---

# Work without stopping

The user leaves and expects to find everything done that could be done.

1. Check the request first. If the goal is unclear, or a word seems to reverse something the user decided before, ask now and show both. Do at once what does not depend on the answer.
2. Write one line: the command that proves the work is done, and what it prints then. If the host can hold a goal for the session, give it that line. If not, hold it yourself.
3. Put the pieces in `hive work add "..." --needs ID` when there are more than three. A list in your head does not survive a compaction.
4. Sort every decision:
   - **One choice is clearly best and easy to undo:** take it. Write one line about it where the work is kept, such as the pull request.
   - **Only the user can decide, and other work is left:** `hive question ask` with `--recommend`, and `--holds ID` for the work that waits. Go on with the rest.
   - **Everything left waits for it:** ask now.
   Money, security, publishing, deleting, and whatever the user kept for themselves are never yours, however clear they look.
5. A stop condition that the user set wins over this skill. It stops what it names, and the rest goes on.
6. When something fails, find the cause. After two failed tries of the same idea, try another one. Never skip or weaken a check to get past it.
7. Do not end your turn only to report. End it when nothing is left that you can do alone, or while work you started is still running.
8. If `hive discord status` says that Discord is connected, your questions are there too. Run `hive question wait` in the background; it ends when the user answers. An answer that comes after this session ended reaches the next one. Send `hive discord send "..."` once when everything is done.
9. At the end say what was done and how it was checked, what failed or was not checked, what you decided on your own, and then ask all open questions together with the interactive-checklist skill. Never hand the user a step that you can do.
