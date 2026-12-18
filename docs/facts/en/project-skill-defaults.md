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
  - "repo:crates/hive-render/src/lib.rs#sha256:6c5675a0a2c2f73da0fa6dbd3df28209a5485dbdc4e5279234567e2daac36f65"
  - "repo:harness/project-setup/skill-suites.yml#sha256:ba348142434b1565b6c22af5cb9639076c0305a6304bf403fdb8aceea54e165e"
  - "repo:schemas/setup-answers.schema.json#sha256:2a9c6f94fdb1fb311fdb55437bde821dee17e17b9e33f593e9302b492f31f7d3"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Project Skill Defaults

The daily-work project suite explicitly lists 27 built-ins. It excludes user-setup, project-setup, custom-subagent-create and project-transition. Project selection can be customized or empty; user-setup remains global-only. Wiki-off removes three knowledge Skills. Policy 1 moves a legacy recommended or unset selection to the new default once; an individually chosen list stays the user's, carried through the rename table, and later choices stay as chosen. Selected Skills support request routing without granting mutation or publication authority.
