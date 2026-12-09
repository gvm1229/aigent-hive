---
schema_version: 1
pair_id: remember-scope-required
topic_slug: remember-scope-required
language: en
counterpart: ../ko/remember-scope-required.md
title: "Remember needs a scope"
summary: "Every remember names global, project or both; --project names a catalog project."
tags: [knowledge, notice, policy]
aliases: ["remember --project", "remember --scope required"]
sources:
  - "repo:crates/hive-cli/src/knowledge/named_project.rs#sha256:b541e0de35f2a7c92245d3fb14e08b754691e58269071cc678a4b65fc01655b9"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:da7d906d996057306b963413be8cff3ab2987faf4c8ca75dca2917c1514ebe98"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:5c1d8e7f678b37954fc843b3494ba96c428e6a4da69d5ad6220d17d985c0a503"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:08c0cff9873bcdd7161f1d46eba7648aaf9663e142da70cf5b902f3d9c3d907b"
links: [project-scoped-remember]
reviewed_revision: "git:09bf87e3d9ee0dd7c4c3e2f4d8a14c4e0dc5fc3c"
status: active
---

# Remember needs a scope

From 0.17.0 every `hive knowledge remember` names a scope: `--scope global` (alias
`user-root`), `project` or `both`, or `"scope"` on each `--batch` fact. Without one nothing is
recorded and the result is `blocked` (`hive.knowledge-scope-required`) with the three choices
and exact flags; the Apollon notice lists the waiting facts. `--project <name>` (batch
`"project"`) stores a project fact in a catalog project from any folder, and
`hive knowledge retrieve --project <name>` adds that project's knowledge first, so `--top-k`
and `--byte-budget` trim the other results before it. An unknown or
ambiguous name, or no catalog (Markdown global Wiki off or Notion backend), is `blocked`.
