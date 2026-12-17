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
  - "repo:README.md#sha256:dc2c1e084950d1e629f2b29474c27db397fcc8cb98819c2b62a4de3469353583"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:9d3de31a717c425ac0b1897e193bd28517a5957955b279104cd270d9d2340b40"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:f8a6a0fd934528e28459007ec17804d12096e341ba015a3c2b59aa19c3bf8c6a"
  - "repo:harness/user-setup/catalog.yml#sha256:d72b7ef45b95e9ec168d058910c9849ebf27c505727e6288941baf8410995ec9"
  - "repo:schemas/user-setup.schema.json#sha256:ca6b5bfa76910be6a5abd35262b34bfedaa06d16eaf7e00ce98ea3a4033e6100"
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
