---
schema_version: 1
pair_id: prompt-refine-routing
topic_slug: prompt-refine-routing
language: en
counterpart: ../ko/prompt-refine-routing.md
title: "Prompt Refine Approval Routing"
summary: "Explicit prompt authoring requires execution approval; ambiguous work retains its authorized route."
tags: [prompt, routing, skill]
aliases: ["Prompt approval gate"]
sources:
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:dd921ac4600d457aa3e82ef965d2c6848a449c4af6f2689c73b5902423a6c1b2"
  - "repo:crates/hive-projection/src/lib.rs#sha256:01111aab85042b1b1e0d86a60347c087834dd449b3c176c3fb40a193b088aa67"
  - "repo:harness/skills/prompt-refine/SKILL.md#sha256:bbd9a76fed57e1276aa94266709d79f656eafebc98e58723c5f8286b979399ed"
links: [orchestration-ownership, skill-routing]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Prompt Refine Approval Routing

Explicit prompt authoring uses `refine-only`. Delivering the prompt completes that writing task;
`awaiting-approval` refers only to later execution. A local hash of the authored text is allowed,
but project inspection, writes, memory capture, and task execution remain outside refinement.
Explicit same-request run intent or later exact approval authorizes execution.

Ambiguous ordinary work keeps `RunWork` and the host-native route, not automatic Skill
activation. The user guidance intake check (OV170-076 S20) asks only about a doubtful or
unclear meaning and replaces the earlier optional refinement suggestion; once the meaning is
clear, only actions marked as needing approval are asked. No prompt-classifier hook is introduced.
