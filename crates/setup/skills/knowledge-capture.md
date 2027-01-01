---
name: knowledge-capture
description: Save what later work will need again, such as a preference, a decision or a surprise about this project, so that it is there in every app and session. Use when the user says to remember something, corrects you in a way that will come up again, or decides something lasting.
---

# Save what will be needed again

Not saving is the default. A wrong or needless fact is shown to every later session and does harm. Save only when all of this is true:

- The user said it, or you saw it proven. Never a guess.
- Later work will go wrong or take longer without it.
- The repository does not say it already, in code, documents or rule files.
- It is not about this one task ("only today", "this time"). If it ends on a known day, give `--until`.

An instruction to follow, such as "always" or "never", is not a fact. Use `hive commitment add` for it.

1. Look first: `hive knowledge search` with the subject in the user's language and in English, and its synonyms. If a fact on the same subject exists, use its key again, and the new text replaces the old one. Never add a second key for a change.
2. Save: `hive knowledge add KEY "TEXT" --name "OTHER WORDS"`.
   - `KEY` names the subject in small English letters and dashes: `commit-language`, not `user-wants-korean-commits`.
   - `TEXT` is one or two sentences that make sense alone in a year. Write real dates, never "today". Give the reason if the user gave one.
   - `--name` up to three times: what the user would call it in their language and in English. Without it a question in other words may not find the fact.
   - `--from`: who said it and when, or the file or link that shows it. Without a source nobody can check it later.
   - `--global` if it holds in every project.
   - Link a fact that belongs to it with `[[key]]` in the text.
3. Something about a person, such as a name with an address, phone, email or career: add `--confidential`. Never put a confidential fact into a file of a project, a commit, an issue or a message to others unless the user asks for that.
4. Passwords, keys and tokens: never save them anywhere. Hive refuses the shapes it knows, and a password in a plain sentence is not one of them.
5. When a fact is wrong and nothing takes its place: `hive knowledge remove KEY --because "REASON"`. When the user wants something forgotten: `hive knowledge remove KEY --forget`, which clears its history too. Never save that something was removed.

A correction applies to the mistake it was about. Do not turn it into a general rule.

Tell the user in one line what you saved.
