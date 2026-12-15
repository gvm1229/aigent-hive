---
schema_version: 1
pair_id: project-scoped-remember
topic_slug: project-scoped-remember
language: en
counterpart: ../ko/project-scoped-remember.md
title: "Project-scoped remember"
summary: "Where `remember --scope project|both` stores a fact, and when nothing is recorded."
tags: [knowledge, notice, policy]
aliases: ["project fact storage", "remember --scope"]
sources:
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:233db24dd74b835f7b5c385476f83fc54fe2a42939a742ec8c10de769a8c8e73"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:5c1d8e7f678b37954fc843b3494ba96c428e6a4da69d5ad6220d17d985c0a503"
  - "repo:crates/hive-cli/src/notice.rs#sha256:224314c1ae802d70ad8234d936c4a9cef9a4c0f581e67f948b69dfde7197648b"
links: [project-knowledge-storage-policy, remember-scope-required]
reviewed_revision: "git:56d9fc5d144fa00af4185c9320e78b2f991a8533"
status: active
---

# Project-scoped remember

From 0.17.0, `hive knowledge remember --scope project|both --target <project-root>` stores the
fact in that project's collection: `project` stays private to the project, `both` is shared.
An unlisted Hive project is registered on its first record. A Hive source workspace
(`hive.knowledge-needs-directive`) or a folder without the project file
`.hive/config/harness.toml` (`hive.knowledge-no-project-store`) records nothing and returns
`blocked`; the Apollon notice, in JSON and human output, lists those facts under a "not
recorded" group. Every remember needs a scope: see remember-scope-required.
