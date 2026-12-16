# Rule writing

For any edit to `AGENTS.md`, `.agents/directives/` or another always-read instruction file.

- Put a loosening exception in the same item as the rule it loosens, such as "stable needs
  approval; numbered tests proceed without asking" in one item.
- A reference file only narrows or details an always-read rule; it never reverses it.
- Each rule has one owner file. Other files link to it or cite its boundary ID instead of
  restating it.
- Boundary IDs mark only rules deciding whether an action needs the user's approval or a question,
  such as `gate/release-approval`. Cite the ID instead of copying the wording; ordinary guidance
  gets no ID.
- Precedence when rules disagree: fixed safety and secret rules > the user's current words >
  always-read directives > reference files > stored knowledge and host memory. A lower layer
  never loosens a higher one.
- A new or edited rule that forbids or limits something states its reason in the same item, in one
  phrase. Older rules gain a reason when next edited. Reason: a limit without its reason gets
  dropped or stretched by the next reader.
- Keep always-read text within `read-budgets.json`; too many rules get read and then ignored.
- `approval-mentions.json` lists every line of `AGENTS.md`, `.agents/directives/` and
  `.agents/skills/*/SKILL.md` mentioning approval, authority or asking. Adding or
  rewording one fails `scripts/check-agent-directives.py` until all listed lines are reviewed
  together and `--update-approval-mentions` refreshes the list. The check cannot judge a
  contradiction and misses rules worded without its `APPROVAL_WORDS`, such as "consent" or
  "permission".
- Precedence and ask/approval boundaries are behavior rules: shipped guidance keeps them in the
  always-read block, not only in a writing reference (OV170-076 S14 phase 2).
