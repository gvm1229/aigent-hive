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
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:be10251ba22af74526b0ca11b0772ca0b1065bbb47ae9bba8439c68a39e96f65"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:5c1d8e7f678b37954fc843b3494ba96c428e6a4da69d5ad6220d17d985c0a503"
  - "repo:crates/hive-cli/src/notice.rs#sha256:88f5247bbff4cc158bb0244ed6cdb866960321724011c2f142988b0a0c4bdfd5"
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
