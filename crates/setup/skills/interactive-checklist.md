---
name: interactive-checklist
description: Ask the user for several decisions on a page with Yes and No buttons instead of plain text. Use when there are three or more things to approve, keep, drop or prioritize, or when the user asks for a checklist, form or something to click.
---

# Ask with a page, not with text

The user clicks, and may type a reason. Every click is saved to a JSON file that you read.

1. Write `NAME.json` in `~/.hive/checklists`, so the answers survive a restart. If your sandbox cannot write there, use a temporary folder. Never the repository. Use the user's language. Each question must make sense alone to someone who has not read the code: say what it is, what the user gets from a yes, and what a yes costs.

   ```json
   {
     "schema": 1,
     "title": "Which old features should come back?",
     "intro": "One or two sentences: what happens with the answers.",
     "yes": "Bring back",
     "no": "Drop",
     "groups": [
       { "title": "Notices", "items": [
         { "id": "discord", "title": "Discord notices",
           "detail": "Sends a message when an agent needs you.",
           "suggest": "yes", "why": "You used it every day." }
       ] }
     ]
   }
   ```

   Leave out `yes` and `no` for plain Yes and No buttons, and `suggest` and `why` when you have no view. Put the most important group first. An `id` must never change its meaning.

   Yes and no do not fit every question. An item may have `"options": [{"value": "a", "title": "Words on the button"}]` to choose one from, or `"input": "number"` or `"text"` for a field. Suggest with `suggest_value` there.
2. Run `hive checklist NAME.json` as a background command, with no time limit. It opens the page in the user's browser and prints the address and the answers file. It ends when the user presses the finish button.
3. Tell the user that the page is open and give the address. Go on with work that does not depend on the answers, or end your turn.
4. When the command ends, or the user says they are done, read `NAME.answers.json`:
   - `choice` is `yes`, `no` or `postponed`. Postponed means the user has not decided. Never treat it as a yes or a no, and never act on it.
   - `value` is the chosen option or the filled in field.
   - `note` is the user's reason. It can limit or change a yes, so read every note before you act.
   - A `note` on a postponed question asks for your opinion. Answer it: what you think of the note, what you recommend and why. Then let the user decide.
   - `finished` is true when the user pressed the finish button. Until then, answers may still change.
5. Say in a few lines what you will do, what you will not do, and what is postponed. Give the opinions the user asked for.

To ask again or go on later, run the same command on the same file. Earlier answers are kept.
