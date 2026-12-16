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
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:a8d4bb1a186d5a5b3ffb8438143f91111967d2ca8dcacb2bf7091e35047068a1"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:5c1d8e7f678b37954fc843b3494ba96c428e6a4da69d5ad6220d17d985c0a503"
  - "repo:crates/hive-cli/src/notice.rs#sha256:d11b9ebff8ddb926395d0902bb019c6dd4ad03fc5c7a66f90d09346b2fb1cf3e"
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
