---
schema_version: 1
pair_id: project-skill-defaults
topic_slug: project-skill-defaults
language: en
counterpart: ../ko/project-skill-defaults.md
title: "Project Skill Defaults"
summary: "Project Skill Defaults"
tags: [directive, project, skill]
aliases: []
sources:
  - "repo:crates/hive-render/src/lib.rs#fn:normalize_project_skill_policy#sha256:92ef3ae803dded2f039ace58122a9c1c8ee7d4021260a40147b30d0ca8a5f1d0"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_effective_project_preferences#sha256:03f145520f26c7d71dcc013a8b4989dc9f74390bfa78280fc8a6d2e121f90807"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_project_skill_selection#sha256:1032e5fa597319fe6724dd6c863d1e982dd4ca827887a1c473fa46beb0cce6b6"
  - "repo:harness/project-setup/skill-suites.yml#sha256:e4c953abd8952517d53f9f7aa575db4968790d30e8ca98e793f1738853a9d075"
  - "repo:schemas/setup-answers.schema.json#sha256:c6b95f963918669f87a8a97a2e5136b4d542c879d6eecc0ed5c72b9f9425ba8a"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Project Skill Defaults

The daily-work project suite explicitly lists 30 built-ins. It excludes user-setup, project-setup, custom-subagent-create and project-transition. Project selection can be customized or empty; user-setup remains global-only. Wiki-off removes three knowledge Skills. Policy 1 moves a legacy recommended or unset selection to the new default once; an individually chosen list stays the user's, carried through the rename table, and later choices stay as chosen. Selected Skills support request routing without granting mutation or publication authority.
