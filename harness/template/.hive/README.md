# Aigent Hive installed harness

Files under this `.hive/` directory and exact Aigent Hive marker blocks generated into shared files are licensed under Apache License 2.0. The license text is stored in `.hive/LICENSE-AIGENT-HIVE.txt`.

This license applies only to Aigent Hive-provided material. It does not change the license of the consumer project's own source, documentation, configuration, or data.

Collaborators do not need to install Hive for ordinary development. Follow the availability
gate in `.agents/directives/00-project-harness.md` before the command-backed procedures below.
Without local Hive activation, keep common project rules and use existing development tools;
do not claim Hive coordination or knowledge updates. An existing protection failure is not
permission to bypass it. Installation, global setup, and other tools' settings remain personal.

Project settings files, all tracked in Git:

- `.hive/project.toml`: edited by people. `[hive] range` sets which Hive versions may update
  this project automatically. Since Hive 0.17.0 each `[sections.<name>]` holds the exact text
  of the old settings file named by its `path` (role seeds, knowledge scope, approved Skills
  and hooks), with that file's protection class; answer- and consent-protected sections change
  only with your approval. Do not delete this file: restore it from Git instead.
- `.hive/project.lock`: written by Hive only. Hive version, managed-file digests and Hive's own
  records, including the authenticated project base. After a Git conflict run
  `hive project sync --target .`.
- `.hive/setup-answers.yml`: setup answers. It keeps its own file because Copier reads it.
- `.hive/config/capability-resolution.yml`: the record of the computer that first set up the
  project. Other computers do not rewrite it; their current detection lives in the ignored
  `.hive/runtime/current-capability-resolution.json`.

Canonical project knowledge lives under `.hive/knowledge/`. Markdown and YAML are
tracked source; `.hive/index/hive.sqlite3` is disposable and can be rebuilt with:

```text
hive index rebuild --target . --output json
hive knowledge query --target . --text "<terms>" --output json
hive knowledge lint --target . --output json
```

Hive-aware automated edits coordinate only their own exact project paths through the ignored
`.hive/runtime/active-sessions/` directory. Before an automated edit, follow
`.agents/directives/03-session-coordination.md` and use `hive session`; direct user or editor
writes remain outside that best-effort boundary.

Do not edit an existing Raw revision. Ingest a changed source as a new
content-addressed revision. Deleted prose is not copied into `suppression.yml`.
