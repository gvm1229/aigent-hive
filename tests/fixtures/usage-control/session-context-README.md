# Session context fixtures (OV170-180)

Inputs of the three per-session context sources. Hive records them per session for display
only; no usage decision reads them. See
[OV170-180](../../../docs/research/overhaul/OV170-180.md).

| File | Source | Kind |
| --- | --- | --- |
| `ccd-get-usage-max-2026-12-16.json` (`context` object) | Claude desktop tool `get_usage` | Real capture (OV170-175), this session (`"session": "self"`) |
| `claude-statusline-2.1.358-input-2026-12-26.json` | Claude Code terminal status line `context_window` (whole input) | Real capture (OV170-180), one draw, text values replaced |
| `codex-0.179.0-thread-token-usage-updated-2026-12-26.json` | Codex app-server notification `thread/tokenUsage/updated` | Real capture (OV170-185), one short turn |

- Status line: the first input with a filled `context_window` in one terminal session of Claude
  Code 2.1.358 on Windows 11, 2026-12-26 (person check 3). A small script saved it and passed the
  untouched input on to `hive usage statusline`.
  - Replaced by the script, before anything reached the disk: every text value except the version,
    model, effort and output style. The original text of those values was never stored, so its
    form (such as the path style) is not proven here.
  - Replaced for this file: the script's `<name>` marks became placeholder IDs and `/fixture`
    paths. Both reset times move by one constant, so that the 5-hour limit resets at
    1,800,000,000; the distance between them is real.
  - Unchanged: every field name, its order, nesting and type, and all other numbers, booleans and
    cost totals. The file was parsed and written again, so it is not a byte copy: a number such as
    `7.0` would appear as `7`.
- Codex: codex-cli 0.179.0 on Windows 11, read 2026-12-26. Account, thread and turn IDs are
  placeholders. All times move by one constant, so that the turn starts at 1,800,000,000
  seconds; the differences between times are real. All other values are unchanged. See
  [OV170-185](../../../docs/research/overhaul/OV170-185.md).
- `codex-0.179.0-plus-rate-limits-2026-12-26.json` is the `account/rateLimits/read` answer read
  after the same turn. The Codex sensor test
  `the_real_answer_of_the_host_check_reads_as_recorded` reads it.
