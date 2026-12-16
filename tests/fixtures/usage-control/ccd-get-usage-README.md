# Claude desktop `get_usage` fixtures

`ccd-get-usage-max-2026-12-16.json` is one real answer of the Claude Code desktop app tool
`get_usage` (Max plan, Windows 11, Code tab, 2026-12-16 08:22 UTC). It is stored byte for byte
except for indentation. It holds no account identity: the plan name, percentages, reset times
and this session's context window only. `hive usage relay` keeps none of the plan name, extra
usage or context fields.

The other relay inputs in `crates/hive-cli/src/usage_control/relay_tests.rs` are derived from
this answer. The "5-hour limit has not started" shape (`percentUsed` 0 and no `resetsAt`) and
the `not_applicable`/`unavailable` shapes (`status` plus `note`, no `windows`) follow the tool's
own description; no real answer of those shapes was captured yet. See
[OV170-175](../../../docs/research/overhaul/OV170-175.md).
