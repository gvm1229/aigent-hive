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
   Last, ask the one question about a cloud copy: `hive setup feature claim --id cloud-copy
   --output json`, and only when `data.question_required` is true. A cloud that does not answer
   never makes the update a failure.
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
   Supply a digest only after the user approves that exact preview, then run the command yourself.

## Merge the user's changed Hive files

An update never overwrites an installed Hive file that the user changed. It keeps the file, updates
everything else and names the file. `hive.update-repair-needed`, the update result
(`data.user_edits`), `hive doctor` or the session-start notice shows that new Hive content waits for
it. The agent session that sees this merges it at once: finding it is the request, and no separate
go-ahead is needed.

1. Run `hive update repair --output json`. It changes no installed file. `hive.update-repair-none`
   means nothing is left to do.
2. For each entry of `data.files`, read the files named by `before` (the Hive content the user
   changed), `incoming` (this Hive's content) and `current` (the user's version). Their paths are
   relative to `data.user_root`. Read and change nothing else for this repair.
3. Decide each file:
   - Keep every line the user changed and add the changes of this Hive. A line is the user's when it
     is in `current` but in neither `before` nor `incoming`. A line the user deleted from `before`
     stays deleted unless this Hive changed it.
   - `before` is null (no copy exists): merge `current` with `incoming` alone. Keep whatever reads
     like the user's own writing.
   - `incoming` is null (this Hive dropped the file): take `current`, which keeps the user's version.
   - `in_place` is false: the host needs Hive's own file, so the user's version is only in the
     backup. In `plugin.json` and `marketplace.json` only descriptions can be merged; otherwise take
     `incoming` and tell the user what could not be kept.
   - Both sides changed the same place and the meaning differs: ask one choice question that shows
     both versions and what each choice does. Do not ask about anything else.
   - The same change in the files of several hosts gets the same decision.
4. Write `{"repair_id": data.repair_id, "files": [{"path", "take", "content"}]}` to a temporary JSON
   file. `take` is `current`, `incoming` or `merged`; `content` only with `merged`. Include every
   listed path once and no other path.
5. Run `hive update repair --finish --request <decisions.json> --output json`.
   - `hive.update-repair-refused`: nothing changed. Correct each entry of `data.problems` as its
     `fix` says and finish again. For `stale-repair-id`, start again at step 1.
   - `hive.update-repair-failed`: the files of the named host are back as they were. Correct what the
     message names, then start again at step 1.
   - `hive.update-repaired`: run `hive doctor`, then delete the temporary file.
6. Report once, also when no question was needed: which files were merged and how, what was kept, and
   the path in `data.backup`.

`repair_id` proves only that the decisions fit the current files. This repair never uses `--confirm`
or `--approve-protected`, and it is no approval for an update.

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
