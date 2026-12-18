# Session context fixtures (OV170-180)

Inputs of the three per-session context sources. Hive records them per session for display
only; no usage decision reads them. See
[OV170-180](../../../docs/research/overhaul/OV170-180.md).

| File | Source | Kind |
| --- | --- | --- |
| `ccd-get-usage-max-2026-12-16.json` (`context` object) | Claude desktop tool `get_usage` | Real capture (OV170-175), this session (`"session": "self"`) |
| `claude-statusline-context-window-schema-2026-12-18.json` | Claude Code terminal status line `context_window` | Schema-based, not a real capture |
| `codex-thread-token-usage-updated-schema-2026-12-18.json` | Codex app-server notification `thread/tokenUsage/updated` | Schema-based, not a real capture |

- Status line: the JSON example and field table of the official page
  <https://code.claude.com/docs/en/statusline>, read 2026-12-18. Only the session, workspace,
  version and context fields are kept; the session ID and folders are placeholders. The real
  Antigravity CLI callbacks in this folder (`antigravity-1.*-callback.json`) carry the same
  `context_window` shape.
- Codex: `codex-rs/app-server-protocol/schema/json/ServerNotification.json` on the `main` branch
  of `openai/codex`, read 2026-12-18 (file sha256
  `72fd874b617f5135d9216ed3317f3d167a3d92eebf2d3e36da67d2a40048514b`). Definitions
  `ThreadTokenUsageUpdatedNotification`, `ThreadTokenUsage` and `TokenUsageBreakdown`. All numbers
  and IDs are made up.
- A real capture of either schema-based input replaces its file; the capture steps are in the
  research record.
