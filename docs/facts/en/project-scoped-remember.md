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
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:447fce056d4928462cef37e51b9a24504f155594833c27b5519b8aad7e4ed78f"
  - "repo:crates/hive-cli/src/knowledge/remember/project_scope.rs#sha256:8c3bdbcc35d6a681dc7942e4a321e7fde882c2d46c512b242c7b149a6ba84716"
  - "repo:crates/hive-cli/src/notice.rs#sha256:897235c8721ac9a7b63a5810a8be507dfbf78ba95a7e9cd74fad53f11d638e31"
links: [project-knowledge-storage-policy]
reviewed_revision: "git:56d9fc5d144fa00af4185c9320e78b2f991a8533"
status: active
---

# Project-scoped remember

From 0.17.0, `hive knowledge remember --scope project|both --target <project-root>` stores the
fact in that project's collection: `project` stays private to the project, `both` is shared.
An unlisted Hive project is registered on its first record. `--scope user-root` (the default)
is unchanged. A Hive source workspace (`hive.knowledge-needs-directive`) or a folder without
the project file `.hive/config/harness.toml` (`hive.knowledge-no-project-store`) records
nothing and returns `blocked`; the Apollon notice, in JSON and human output, lists those facts
under a "not recorded" group.
