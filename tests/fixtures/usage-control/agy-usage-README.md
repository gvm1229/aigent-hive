# Antigravity `agy usage --json` fixture

`agy-usage-1.5.32-2026-12-17.json` is one real answer of `agy usage --json` from the Antigravity
CLI 1.5.32 (Windows 11, personal Google account signed in, 2026-12-17 00:08 UTC). It is stored
byte for byte. It holds no account identity: `conversation_id` is empty, and there is no email,
user ID or version field. It holds the quota groups, the four pools (`gemini-weekly`,
`gemini-5h`, `3p-weekly`, `3p-5h`), their remaining fractions and reset times only.

Hive does not read this shape in 0.17.0. The reasons are in
[OV170-181](../../../docs/research/overhaul/OV170-181.md).
