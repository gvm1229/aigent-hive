---
name: wrap-up
description: Close a session safely. Let what runs finish, keep every result, and leave a note that any other session or app can go on from. Use when the user asks to wrap up, close or hand off. Not for finishing all remaining work.
---

# Close a session

1. Start nothing new. What the user adds now goes into the note, unless they say to do it first.
2. Ask the host what is still running, and do not trust your memory. Let builds, tests and workers that you started finish, and read their results. Stop a server that you started once nothing needs it. Never touch what you did not start.
3. Finish the piece in your hands up to a point where the files fit together and can be checked. Not the whole list.
4. Run the checks for that piece. Look at `git status` in every folder you used. Commit and push only as the project and the user allow. Never stash, discard or overwrite changes to look tidy; name them in the note.
5. Write the note for someone who has seen none of this conversation: the goal; what is done and how it was checked; the exact point where you stopped; what failed or was not checked; what still runs and how to look at it; folder, branch and pull request; decisions with their reasons, and ways that did not work; what waits for the user; the first next step. Put it on the work item or in the project's own place for it. No secrets and no raw conversation.
6. Save lasting facts with the knowledge-capture skill, and standing instructions with `hive commitment add`. The next session gets those on any host.
7. Look once more at what is running, then give one verdict:
   - **Safe to close.** Nothing needs this session and every result is saved.
   - **Not yet.** Name what still runs, what closing would lose, and when it ends.
8. Give the user a short text in a code block to start the next session with: the project, where the note is, and the first step. It tells the next session to check the state first, not to start over, and not to ask again what is answered.
9. If the user asked whether the computer can be turned off, answer for everything you can see running on it, not only for this session.
