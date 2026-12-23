# Rule writing

For any amendment to an always-read instruction file (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`,
`.agents/directives/`, `.agents/rules/`) or a Skill.

- Put a loosening exception in the same item as the rule it loosens, such as "stable releases
  need approval; numbered test releases proceed without asking" in one item.
- A reference file only narrows or details an always-read rule; it never reverses it.
- Each rule has one owner file. Other files link to it instead of restating it.
- Give a short ID only to a rule deciding whether an action needs the user's approval or a
  question, such as `gate/release-approval`, and cite the ID elsewhere instead of copying the
  wording. Ordinary guidance gets no ID.
- When rules disagree: fixed safety and secret rules > the user's current words > always-read
  instructions > reference files > stored knowledge and host memory. A lower layer never loosens
  a higher one. Hive's always-read user guidance carries this line.
- When a project's own instructions (such as `AGENTS.md`) disagree with Hive's guidance, that
  order does not decide: quote both rules in one choice question (follow the project rule,
  follow the Hive rule, an exception just this time). Fixed safety and secret rules still win.
- Keep always-read text short; too many rules get read and then ignored.
- Limit: a reviewed list of lines that mention approval or asking makes related rules be read
  together, but it cannot judge a contradiction and misses rules worded without those words.
  `hive knowledge optimize plan --rules` reports overlap and conflict candidates.
