# Codex `account/rateLimits/read` fixtures

`codex-rate-limits-plus-2026-12-17.json` is one real `result` of `account/rateLimits/read` from
`codex app-server --stdio` (`codex-cli` 0.178.0, Plus plan, Windows 11, 2026-12-17). No model
turn was sent. It is stored as returned except for indentation and one change: `accountId` is
replaced with `"redacted"`. The answer holds no email, token or auth data.

`rateLimitsByLimitId` has only the `codex` bucket, whose `limitName` and `normalModelSlug` are
null. The per-model buckets in `crates/hive-cli/src/usage/codex_native.rs` tests follow the
schema of `codex app-server generate-json-schema`; no real answer with such a bucket was
captured yet. See [OV170-178](../../../docs/research/overhaul/OV170-178.md).
