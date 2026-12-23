# 05. Security and Safety Directive

Governs filesystem changes, setup, update, releases and integrations.

## Credentials and Network

- Never request or store model-provider API keys, or add a provider SDK or direct model endpoint.
- Keep release credentials outside the repository; use protected CI environments or hardware-backed signing.
- Never enable or propose letting GitHub Actions create and approve PRs: a hijacked job could
  approve its own ([case](../../docs/decisions/actions-pr-permission-off.md)).
- Never commit tokens, certificates, private keys, local account data, or captured host sessions.

## Filesystem Ownership

- Refuse consumer setup when the target contains `hive-source.json`.
- Render into staging before touching a consumer; validate every output path against an ownership manifest.
- Reject path traversal, absolute template paths, symlink escapes, and writes into external namespaces.
- Never read, write, delete, or migrate `.omx/`, `.omc/`, foreign runtime state or host-global configuration in Hive setup/update.
- Project-local host configuration remains foreign-owned by default. The only exception is an exact Hive-namespaced data-integrity hook projection when the host-native hook surface is supported, no explicit external compatibility owner is active, the user has approved the displayed events/capabilities/paths/digest, and the ownership manifest authorizes a non-clobbering structured merge.
- If external orchestration appears, Hive fallback hooks stay inert until a consented reconfigure removes only Hive-owned entries.

Back up before deleting, overwriting or reinstalling user/project data: verified copy in dated
`~/hive-backups/`, never inside `~/.hive` (reinstall/uninstall deletes it); report the path. For install/update, removal, recursive moves, history erasure, release
deletion or key rotation read [update/removal safety](references/update-and-removal.md).
