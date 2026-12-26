# Session context fixtures (OV170-180)

Inputs of the three per-session context sources. Hive records them per session for display
only; no usage decision reads them. See
[OV170-180](../../../docs/research/overhaul/OV170-180.md).

| File | Source | Kind |
| --- | --- | --- |
| `ccd-get-usage-max-2026-12-16.json` (`context` object) | Claude desktop tool `get_usage` | Real capture (OV170-175), this session (`"session": "self"`) |
| `claude-statusline-context-window-schema-2026-12-18.json` | Claude Code terminal status line `context_window` | Schema-based, not a real capture |
| `codex-0.179.0-thread-token-usage-updated-2026-12-26.json` | Codex app-server notification `thread/tokenUsage/updated` | Real capture (OV170-185), one short turn |

- Status line: the JSON example and field table of the official page
  <https://code.claude.com/docs/en/statusline>, read 2026-12-18. Only the session, workspace,
  version and context fields are kept; the session ID and folders are placeholders. The real
  Antigravity CLI callbacks in this folder (`antigravity-1.*-callback.json`) carry the same
  `context_window` shape.
- Codex: codex-cli 0.179.0 on Windows 11, read 2026-12-26. Account, thread and turn IDs are
  placeholders. All times move by one constant, so that the turn starts at 1,800,000,000
  seconds; the differences between times are real. All other values are unchanged. See
  [OV170-185](../../../docs/research/overhaul/OV170-185.md).
- A real capture of the status line input replaces its file; the capture steps are in the
  research record.
- `codex-0.179.0-plus-rate-limits-2026-12-26.json` is the `account/rateLimits/read` answer read
  after the same turn. It is a record; no test reads it.
