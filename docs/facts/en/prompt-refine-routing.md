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
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:43fcdb74657fa5cba7d523b8b3994ce037ce1f0f1e5e0606b0e389b325805fca"
  - "repo:crates/hive-projection/src/lib.rs#sha256:a59d0861302d8e22f0a14e4f4681174cc9935f199ee93a456da9cf2f67b2fbba"
  - "repo:harness/skills/prompt-refine/SKILL.md#sha256:afadf3bbd2f51b79e49ac028fc0d72c88ee9187df31c263ffec120bdc6f5d475"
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
