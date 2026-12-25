---
schema_version: 1
pair_id: global-user-contexts
topic_slug: global-user-contexts
language: en
counterpart: ../ko/global-user-contexts.md
title: "Global User Contexts"
summary: "Global setup stores multiple user contexts as background only and preserves Korean product terms."
tags: [bootstrap, communication, onboarding]
aliases: ["User contexts", "User profile"]
sources:
  - "repo:README.md#sha256:1e9669bc1cddf0ebbe5d87072a24d7f571ad76701617f79de4b65e669a73c89a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:migrate_legacy_single_profile#sha256:6fdf8db3c341e166bbc40cbed15cbfc57ae7779181acc6b45c8e2c9495cd9783"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:3681d52b52f8a4e7ed02a8d3ffa379cd539545c5f6436c4e3870728ce59a922b"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_user_profile#sha256:039e372b93170975ee6b9b1afc640597a9d0be341f385c9217d48be80fe576b9"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:aa49660e79cc300ae1fb6095ed80ccf0b46030d8a8f8943f243876ac71617188"
  - "repo:harness/user-setup/catalog.yml#sha256:4df5019bdfc22b0356c72820cfb1665a920e7459cec65e9ca9f6b3df192ef60d"
  - "repo:schemas/user-setup.schema.json#sha256:ad11ec9576093655cdcb6b33cbbbaac7ff6cf6b8d030fc4a7ed247ee74364fff"
links: [global-onboarding, language-consistency]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Global User Contexts

Global setup stores any combination of web development, game development, and general knowledge
work, plus an optional short description. They describe the user, never a project workflow,
implementation choice, delivery priority, or Skill selection.

All built-in Skills are the default; users may instead toggle individual Skills. A saved legacy
single profile migrates to its matching context; a legacy custom profile retains its description.
Korean setup keeps `Skill`, `Wiki`, and host names as product terms: never translate `Skill` as `기술`.
