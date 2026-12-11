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
  - "repo:crates/hive-render/src/lib.rs#sha256:5fa7dcbd13f7ee572507ccad4feb53d7a8f9112d197de9046d1b67c2fdec79ea"
  - "repo:harness/project-setup/skill-suites.yml#sha256:ba348142434b1565b6c22af5cb9639076c0305a6304bf403fdb8aceea54e165e"
  - "repo:schemas/setup-answers.schema.json#sha256:3433328231cfe9da0c987e4bd972c5e914bad99bc8b2a6a6c551d9c89a443269"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Project Skill Defaults

The daily-work project suite explicitly lists 27 built-ins. It excludes user-setup, project-setup, custom-subagent-create and project-transition. Project selection can be customized or empty; user-setup remains global-only. Wiki-off removes three knowledge Skills. Policy 1 moves a legacy recommended or unset selection to the new default once; an individually chosen list stays the user's, carried through the rename table, and later choices stay as chosen. Selected Skills support request routing without granting mutation or publication authority.
