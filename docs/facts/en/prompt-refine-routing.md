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
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:26340717077e1fcf0e8dd21b72428b491176a2d6255ce92467bd591b87403434"
  - "repo:crates/hive-projection/src/lib.rs#sha256:571ff96148ea34931d967c7d0de32e5200009f855e62ec3309c6b686c440db79"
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
