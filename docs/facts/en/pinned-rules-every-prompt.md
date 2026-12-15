---
schema_version: 1
pair_id: pinned-rules-every-prompt
topic_slug: pinned-rules-every-prompt
language: en
counterpart: ../ko/pinned-rules-every-prompt.md
title: "Pinned rules reach every prompt"
summary: "The prompt hook adds the global and the session project pinned rules to every prompt, whatever the search finds."
tags: [hooks, knowledge, policy]
aliases: ["--pin yes", "pinned rules"]
sources:
  - "repo:crates/hive-cli/src/knowledge/lifetime.rs#sha256:ad9d0cf5402d8903124b0096945d8d85779a9a95a13b2c1b6759b2e8e7cbdf64"
  - "repo:crates/hive-cli/src/knowledge/prompt_context.rs#sha256:3c1fb6af68ed987970a04b218e3d8b0db64b20c0039ee21a6e47324c4ed49d44"
  - "repo:crates/hive-cli/src/knowledge/rule_reminder.rs#sha256:e32fc45ddcb6ca4f2a832c3d78c8783d403996d34742678a9aba258fa842cb30"
  - "repo:crates/hive-wiki/src/store.rs#sha256:fc43e1bf4d35b7eb1533e1a01c3ba541f5f33d6d996fb70cb9cea7f21b853ac5"
links: [remember-scope-required]
reviewed_revision: "git:40d8140c0b35ac36a6a0630fc8ca551e8ed597a7"
status: active
---

# Pinned rules reach every prompt

A pinned rule (`--pin yes`) is one the user marked to keep at all times. From 0.17.0 the
prompt hook (`hive knowledge prompt-context`, Claude and Antigravity) adds the pinned rules of
global knowledge and of the session folder's nearest catalog project (subfolders, Git
worktrees and the Hive source checkout count) to every prompt, before the search hits, even
when the search finds nothing. A pinned hit is shown once. The question and compaction
reminder lists the same set. Limits: five rules and 600 bytes per collection, three project
collections. `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off` turns the hook off.
