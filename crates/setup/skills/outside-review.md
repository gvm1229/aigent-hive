---
name: outside-review
description: Have finished work checked by an AI of another provider, such as Codex for work done in Claude Code. Use when the user asks for an outside review or a second opinion.
---

# Have another provider look at it

Another provider's AI has other blind spots. It gets the work through Hive, in whichever app the user opens next.

**You wrote the work:**

1. Finish and check it first. An outside review is no test run.
2. `hive work add "Review: SUBJECT"`, then `hive work note ID "..."` with: the goal in the user's words, the branch and the two commits or the files to compare, what you checked and how, and where you are unsure.
3. Tell the user in one sentence which app to open and that "do the open review" is enough to say there. If this app can start the other one itself and the user agreed to that, do it.
4. When the review is back, judge every point on its own. Fix what is right, and say why where it is not.
5. Two rounds at most. What is still open then goes to the user with both opinions.

**You review:**

1. Take the open work that starts with "Review:" with `hive work start ID`. If you are of the same provider as the author, say so to the user first.
2. Read only the difference and what it touches. Report only three things: what does not do what was asked, what it breaks, and what must not be published, such as secrets or personal data. No taste, and no wishes.
3. For each point give the place, an example that goes wrong, and the smallest fix. Say what you ran and what you only read. "Nothing found" is a good result.
4. Change nothing. Write the points with `hive work note ID`, then `hive work done ID`.

If no review took place, say that plainly. Never call work reviewed because you looked at it yourself.
