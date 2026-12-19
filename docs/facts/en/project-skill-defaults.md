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
  - "repo:crates/hive-render/src/lib.rs#sha256:b0c1706492e63498997679a36c4bc0ecb8025f2d45f6eae28dfa4e430181ec92"
  - "repo:harness/project-setup/skill-suites.yml#sha256:71ced50a7ecea472d2f406e14c95f75c22a9ff525937b0627cbd409cca324960"
  - "repo:schemas/setup-answers.schema.json#sha256:7ba2af3b0169c3d0556406e89a0f1e41f5984cd8135a81001e418b060b062275"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Project Skill Defaults

The daily-work project suite explicitly lists 31 built-ins. It excludes user-setup, project-setup, custom-subagent-create and project-transition. Project selection can be customized or empty; user-setup remains global-only. Wiki-off removes three knowledge Skills. Policy 1 moves a legacy recommended or unset selection to the new default once; an individually chosen list stays the user's, carried through the rename table, and later choices stay as chosen. Selected Skills support request routing without granting mutation or publication authority.
