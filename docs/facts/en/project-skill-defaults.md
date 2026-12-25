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
  - "repo:crates/hive-render/src/lib.rs#fn:follow_current_project_skills#sha256:de12ea6057cf88dd21beac009a7090a45626bda46d52303ae740a630d9bba3fc"
  - "repo:crates/hive-render/src/lib.rs#fn:normalize_project_skill_policy#sha256:295367ae57095a31a6395f0f36705cb13d5be7753f92c3103c2d354c60887e35"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_effective_project_preferences#sha256:adfeb5b191d05913f90820044bf242ae0ef2a328093d82a754382db4c9c4caa2"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_project_skill_selection#sha256:90835f9e22480276ea61861ea68f4863f2dfe4f15fb6fae8d6feff9c94663824"
  - "repo:harness/project-setup/skill-suites.yml#sha256:3a1d3828310bf5c3a765d2ade5913c9eefb276fabc7f2f5c42b959ca06e88e55"
  - "repo:schemas/setup-answers.schema.json#sha256:80b8cfd1d35ec13aee4dcfff89a64791a8d319b5692cfcca67fa731298d967a8"
links: [agent-directive-ownership, codex-skill-delivery]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Project Skill Defaults

A project uses all 33 project Skills except the ones its answers turn off, singly or by purpose; user-setup remains global-only. A Skill that needs an excluded one is off too. Disabling Wiki also turns off three knowledge Skills. An update adds new Skills and keeps exclusions; an individually chosen list, including an empty one, never gains a Skill. A stored 0.16 suite name means all Skills. Matching Skill use stays separate from authority to change or publish.
