---
name: knowledge-upkeep
description: Keep what Hive knows true and tidy, with the user's consent. Use when the user asks to clean up, review or organize what is remembered, or when Hive says that the weekly upkeep is due and the user agrees.
---

# Keep the knowledge true

You propose, the user decides. Never change or remove a fact that the user has not allowed here.

1. Run `hive knowledge check`. It lists what to look at: facts that ended, facts that say nearly the same, facts on one subject that may disagree, broken links, and facts without a source or other names.
2. Look at each one with `hive knowledge show KEY`. Check what you can against the files of the project or the source that the fact names. A fact is not wrong because it is old.
3. Write one checklist with the interactive-checklist skill. One question per change, the most useful first, at most 20. Each shows the text now, the text after, and the reason. Put two facts that disagree side by side and ask which holds. Never merge them on your own: both may be right in different cases.
4. Do what was allowed, and nothing else:
   - Change: `hive knowledge add` with the same key and `--because "REASON"`.
   - Remove: `hive knowledge remove KEY --because "REASON"`. The old text goes to the history.
   - Names: `hive knowledge name`. This needs no question.
5. When five or more facts share a subject, offer a topic page: a text that sums them up and links each as `[[key]]`. Save it with `hive knowledge add KEY --page "TITLE" --file DRAFT.md`. Only what the facts say goes in. When a fact on a page changes, change the page too.
6. Tell the user in two lines what changed and what is still open.
