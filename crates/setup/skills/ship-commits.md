---
name: ship-commits
description: Turn finished changes into small commits, one for each problem. Use when the user asks to ship, commit, or split changes into commits.
---

# One commit for each problem

1. Read the project's rules for Git, and the last few commits for their style.
2. Look at everything: `git status`, the whole difference, staged or not, and new files. Leave alone what you and the user did not change, and name it.
3. Split by problem, not by file and not by session. Two changes belong together only when neither makes sense without the other. A fix goes with its test. "Ship everything" means all of them, and not one big commit.
4. Write the list before staging: what each commit solves, its files or parts of files, the check that proves it, and its message. When two splits are equally good, take the smaller commits.
5. Go through the list one at a time. Stage only its parts, read what is staged, run its check, commit. When one file holds two problems, stage by parts.
6. The message says what was wrong or missing and why this solves it. Use the project's style, or else `type: what changes` in the imperative.
7. Never credit an AI, in any form: no co-author line, no "generated with", not in the commit, the pull request or a comment.
8. Look for passwords, keys and personal data before each commit. If you find any, stop and tell the user.
9. Push and open a pull request only when the user or the project's rules say so. Never rewrite what is already pushed, and never skip a hook.
10. At the end list the commits, and what was left out and why.
