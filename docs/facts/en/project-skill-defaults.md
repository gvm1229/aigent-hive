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
  - "repo:crates/hive-render/src/lib.rs#fn:normalize_project_skill_policy#sha256:0ece752123e755d62a9df8d42f94e9dff5e3e2d96dbee9018fe7b5d3d1379f61"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_effective_project_preferences#sha256:03f145520f26c7d71dcc013a8b4989dc9f74390bfa78280fc8a6d2e121f90807"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_project_skill_selection#sha256:1032e5fa597319fe6724dd6c863d1e982dd4ca827887a1c473fa46beb0cce6b6"
  - "repo:harness/project-setup/skill-suites.yml#sha256:382ccc4b6198cb3ba99fc10177580adbe9dba3c51de415ad0b6a6f57e63e4c18"
  - "repo:schemas/setup-answers.schema.json#sha256:73ca873ef509e76d5b1f45a72a1c4d30f9e5d94fc5d83ccef33edd2824d5df5c"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Project Skill Defaults

The daily-work project suite explicitly lists 32 built-ins. It excludes user-setup, project-setup, custom-subagent-create and project-transition. Project selection can be customized or empty; user-setup remains global-only. Wiki-off removes three knowledge Skills. Policy 1 moves a legacy recommended or unset selection to the new default once; an individually chosen list stays the user's, carried through the rename table, and later choices stay as chosen. Selected Skills support request routing without granting mutation or publication authority.
