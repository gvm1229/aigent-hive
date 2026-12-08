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
  - "repo:README.md#sha256:7b9b44ca4d58bd1b3cd9e7c76d3ffe58cdf7689406a6ff278ffd9c708104bc55"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:dab95b08c149b23ac54703cfdc647a5ac106e1534413e8ecddeb05ed4b8d1295"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:a1ff37ac4c6e7dcfbe2c536f385b80d4c58b03fb9506a1fe905acbe6f46fa15a"
  - "repo:harness/user-setup/catalog.yml#sha256:e1827279bb1021ca44a14d543d733b142be8c3a11462893a10405f0d683cf7f0"
  - "repo:schemas/user-setup.schema.json#sha256:4512fd486cee98122ad6f539fd670f5a29c5aa0dd0f8a7824ab24e138a1b3404"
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
