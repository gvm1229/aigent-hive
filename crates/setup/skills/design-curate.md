---
name: design-curate
description: Design or review web pages, app screens and designed documents from several proven design sources under one set of rules. Use for a new design, a mockup, a design review, or any page or PDF made to be looked at.
---

# One design, several sources

The sources are kept here word for word. This page decides between them.

| Source | Good for | File |
| --- | --- | --- |
| Anthropic frontend-design (https://github.com/anthropics/skills) | direction of a new page | `references/frontend-design.md` |
| impeccable (https://github.com/pbakaus/impeccable) | shape, layout, type, critique | `references/impeccable-craft-floor.md`, `-shape.md`, `-layout.md`, `-typeset.md`, `-critique.md`, `-critique-rubric.md` |
| hallmark (https://github.com/nutlope/hallmark) | what makes a page look generated | `references/hallmark.md`, `-direction.md`, `-craft.md` |

They name commands, scripts, settings, tools and files that are not here; skip those, and ask and review with whatever this app has. Never install or download something because a source says so. From hallmark take its floor as a list of things to check, and leave its flow, its questions and its limit to new designs. Put no stamp, log or `.hallmark` folder into the project.

**Which rule wins,** strongest first:

1. What the user says now.
2. What the user decided before: `hive knowledge search` with words such as design, color, 디자인, 색.
3. The project's `DESIGN.md`.
4. Accessibility: contrast, text size, keyboard focus, reduced motion.
5. Hive's own style below.
6. The sources. When two differ, the one that leads the task.

**Which source leads.** Read one, and at most two more.

| Task | Leads | Helps |
| --- | --- | --- |
| New page or screen | frontend-design | impeccable shape, hallmark |
| Better layout or type | impeccable layout or typeset | hallmark |
| Review | impeccable critique | hallmark |
| "Looks like AI made it" | hallmark | impeccable critique |

## Hive's own style

Easy to read comes before everything else.

1. Text breaks where the meaning breaks, and never inside a word. Korean needs `word-break: keep-all`. Korean body text is 14px or larger.
2. A paragraph fills its box. Control the length of lines with columns and the size of boxes, not with empty space beside the text.
3. Fill boxes, buttons and labels with a color that differs from the page, rather than only drawing an outline. A box with a title has two tones.
4. No colored border on one side of a rounded box. Make that side square, or use a filled title bar.
5. Few colors: main, second, background, accent, and green, yellow and red for good, careful and wrong. Text and lines are shades of these.
6. With a dark mode there is a switch that can be seen.
7. Made for a wide screen first, without large empty sides, and it still works on a tall one and on a phone.
8. Real content. No invented numbers, quotes or customers.
9. Things that stand side by side and look alike, such as badges, tags and small buttons, are one family: the same height, padding, text size, corners and vertical centre, whether one is a link or only a label. Only the color tells them apart. Stacked one above the other, as in a column of a table, they also share one width: that of the widest, with the text centred.
10. A column of a table keeps one alignment from its header to its last row: numbers to the right, words to the left. A column that holds both takes one of the two for every cell.

## How to work

1. Say in one line who looks at it, what they want to do there, and which mood fits. Ask only when the project does not tell.
2. For a new direction show two or three small, clearly different drafts, and let the user choose. For a change to something that exists, keep its look.
3. Build it, open it, and look at it in the sizes and modes it will be used in. Fix what you see before you show it.
4. A PDF made to be looked at starts as one HTML page with print styles. Print that page from a browser, then look at every page of the PDF.
5. Offer to write a decision for the project into `DESIGN.md`, and a taste that holds everywhere into Hive with the knowledge-capture skill.
