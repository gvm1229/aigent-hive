---
name: product-update
description: (product-update) Run the authenticated interactive Hive binary updater or verify, dry-run, and activate a local integrity-bound project release when the user explicitly requests a Hive update; never use for ordinary dependency updates, publication, or knowledge deletion.
---

# Hive Update

Use only the installed Hive CLI. Do not recreate release verification, migration, backup, or
activation logic in shell or host instructions.

## Workflow

1. For a global Hive binary update, run `hive update --check --output json`, show the installed and
   the new version, and ask the user whether to update. The user asking
   you to update Hive is that approval; an update notice alone is not.
   - You run it, only after that approval: `hive update --non-interactive --confirm --output json`.
     Always give both options. `--confirm` alone still asks setup questions in a terminal,
     including a pseudo terminal, and waits forever.
   - The user runs it in their own terminal: `hive update`, which shows every question.

   The CLI checks npm `latest` by default; `test` requires explicit `--channel test`. It
   authenticates the current npm or direct-install owner. Afterwards show the questions, skipped
   hosts and old host programs the result names; the user answers them with `hive update` in a
   terminal. When an update was interrupted, run the same agent command again to finish it.
2. For a project harness update, run `hive update --help`. If unavailable, report the installed
   release as unsupported.
3. Require a local extracted release bundle obtained through npm registry integrity or a verified
   GitHub artifact attestation. Do not download, trust, or execute a release script inside this Skill.
4. Run a dry-run first:

   ```text
   hive update --target <project-root> --bundle <release-dir> --dry-run --output json
   ```

5. Show the exact source/target version, release manifest digest, plan digest, planned
   manifest-owned paths, migration route, and package-manager boundary.
6. Apply only after the requested update and exact dry-run plan remain current:

   ```text
   hive update --target <project-root> --bundle <release-dir> --apply --output json
   ```

7. Accept success only when local artifact lengths and SHA-256 values, downgrade refusal,
   version/classification policy, migration route, backup, staged validation, activation,
   installed parity, and disposable-index rebuild all pass.
8. On an interrupted transaction, run only:

   ```text
   hive update --target <project-root> --recover --output json
   ```

## After the update: migration guide

1. Run `hive --version` before the update and keep the old version.
2. After the global update, the user update, or a project upgrade succeeds, read the migration
   guide of the new release: `hive migration guide --from <old-version>` (JSON:
   `--output json`, field `data.guide.markdown`). A result field `migration_guide` or a line that
   names `hive migration guide` means the same thing.
3. Follow the guide step by step for the user installation and for every project with `.hive/`.
   Verify with `hive project sync --target <project> --check` and `hive doctor`.
4. Stop and ask the user at every approval point: the approval of the update itself,
   `--approve-protected <digest>`, every `--confirm <digest>` preview, the browser and status-line
   settings, a session workspace folder answer, and a raised `[hive] range`.
   Never supply an approval yourself.

## Boundaries

- Preserve user-authored project files, docs, canonical Markdown/YAML/TOML, foreign host
  entries, `.omx/`, and `.omc/` bytes.
- Never treat SQLite, runtime state, cache, or backup bytes as migration authority.
- Never combine update with knowledge delete, suppression, or garbage collection.
- Never generate, read, store, or invoke a release private key or model-provider credential.
- Never reconstruct the binary update command, choose another install owner, or invoke a package
  manager directly. The authenticated CLI may delegate only to its exact current install owner
  after the user's confirmation.
- Homebrew and WinGet own their binaries; Hive may update the harness only after the installed
  CLI supports the signed route.
- A breaking release requires an exact user-supplied target and a separate bound human
  confirmation. Never infer a major version.
