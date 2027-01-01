---
name: ai-slop-cleaner
description: Take the marks of careless AI work out of code, documents or a finished design, without changing what it does or says. Use when the user asks to clean up, simplify, or remove AI slop.
---

# Clean up AI slop

Built on two projects, kept here word for word: `references/oh-my-claudecode.md` for code (https://github.com/Yeachan-Heo/oh-my-claudecode) and `references/hallmark.md` for design (https://github.com/nutlope/hallmark). Read the one that fits. Where it differs from this page, this page wins. They name commands, flags, scripts and files that are not here; skip those. From hallmark take its floor as a list of things to check, also for a design that exists, and write no stamp, log or `.hallmark` folder. For Korean sentences use the humanize-kor skill.

Hive's own rules:

1. **Plan, then wait.** List each finding with its place, what you would do and why. Edit nothing until the user agrees. They strike out what should stay. If they are away, save the plan as a question and go on with other work.
2. **Stay inside.** Work on what the user named, or else on what this branch changed. Report what you see outside and leave it.
3. **Hold still what must not change.** For code run the tests before you start, and after the yes write a missing one before the first change. For documents it is the meaning, numbers, conditions and sources. For design it is the brand, accessibility and every state. Without a way to check, do not edit.
4. **Delete first.** Then reuse what exists. A new layer, a new option or a new dependency is not a cleanup.
5. One kind of problem at a time, with the check after each. Undo a step that breaks something.
6. Report what went, what was checked, and what is still doubtful. For a review only, stop after the plan.

What to look for:

- **Code:** dead or repeated code; wrappers with one caller; checks for what cannot happen; errors that are caught and hidden; comments that repeat the line; settings nobody sets; tests that test the mock.
- **Documents:** the same thing said twice; an introduction before the point; an empty summary after it; words that only praise; lists that should be one sentence; claims without a source; invented numbers, names or results.
- **Design:** what the design-curate skill lists under "Hive's own style".

What the user decided before wins over all of this: try `hive knowledge search` with words on writing, code style or design. Never touch generated files, code from elsewhere or licences.
