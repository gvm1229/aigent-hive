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
  - "repo:crates/hive-render/src/lib.rs#sha256:1727eb16947f185eeecfe943f5aaa53382a6ef1d6ba200973880988f984d108f"
  - "repo:harness/project-setup/skill-suites.yml#sha256:5b7124dc3dfc40c5fa069b08875fb680aa268d30b8b4ac8d4786e605ac17a855"
  - "repo:schemas/setup-answers.schema.json#sha256:411aeec3c999fffd06207a8f5c6a105f07c9b71fe34fde4b8ae855fdfcd11ee2"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Project Skill Defaults

The daily-work project suite explicitly lists 30 built-ins. It excludes user-setup, project-setup, custom-subagent-create and project-transition. Project selection can be customized or empty; user-setup remains global-only. Wiki-off removes three knowledge Skills. Policy 1 moves a legacy recommended or unset selection to the new default once; an individually chosen list stays the user's, carried through the rename table, and later choices stay as chosen. Selected Skills support request routing without granting mutation or publication authority.
