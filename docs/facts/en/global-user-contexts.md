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
  - "repo:README.md#sha256:fbd7c15368548b8f3c677fe0a62eea6f9a4a3ab2f61aa18f57ad1ea106f28869"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:d2e0fd400238510100e20d37b690e5a0336813fb8e4d61aeff1ea2d5870b8f3d"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:f8a6a0fd934528e28459007ec17804d12096e341ba015a3c2b59aa19c3bf8c6a"
  - "repo:harness/user-setup/catalog.yml#sha256:d72b7ef45b95e9ec168d058910c9849ebf27c505727e6288941baf8410995ec9"
  - "repo:schemas/user-setup.schema.json#sha256:0ad45277448a8f891d0ced17ab01d3d8790103606f6bbc4234550541321dde43"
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
