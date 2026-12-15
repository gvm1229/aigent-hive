---
schema_version: 1
pair_id: project-fact-global-guard
topic_slug: project-fact-global-guard
language: en
counterpart: ../ko/project-fact-global-guard.md
title: "Global facts that name a project are held back"
summary: "A global remember that names a registered project records nothing until the user picks project, both or keep-global."
tags: [knowledge, lint, policy]
aliases: ["--keep-global", "global-fact-names-project"]
sources:
  - "repo:crates/hive-cli/src/knowledge/project_mentions.rs#sha256:a9b98cfa160ce872c314bd849078ede3154ca361500f32c51519b796c7a2f226"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:a8d4bb1a186d5a5b3ffb8438143f91111967d2ca8dcacb2bf7091e35047068a1"
  - "repo:crates/hive-cli/src/knowledge/remember/global_guard.rs#sha256:e3c1796fe84780704d34f6848c4dba6391c7dc9212db70e5b5bd888ea7524b1f"
  - "repo:crates/hive-wiki/src/optimize.rs#sha256:f1575c2b8a36dabfb19556af7c113dd11573df9507bc1cb98e6eb91c5a8052db"
links: [remember-scope-required]
reviewed_revision: "git:40d8140c0b35ac36a6a0630fc8ca551e8ed597a7"
status: active
---

# Global facts that name a project are held back

A project's rules belong to that project. From 0.17.0 a `--scope global` remember whose fact
names a registered project (name, alias or folder name, as a whole word) records nothing:
`blocked` (`hive.knowledge-project-fact-in-global`) with three choices, `--scope project
--project <name>` (recommended), `both`, or `--keep-global yes` (batch `"keep_global": true`).
`hive knowledge lint` warns (`global-fact-names-project`) about stored ones; move them with an
`optimize` rehome. The signal is the project catalog, as in the rehome finding, not a keyword
list: add another name with `hive project register --alias`.
Case and the spaces, `-` or `_` between a name's words do not matter: `aigent-hive` also
matches `Aigent Hive` and `AigentHive`.
