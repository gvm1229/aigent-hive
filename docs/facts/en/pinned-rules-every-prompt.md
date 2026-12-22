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
  - "repo:crates/hive-cli/src/knowledge/lifetime.rs#sha256:c6c157e69c783bc0d2c3fe861d0ed0900caa496d12af0ac82b66de31e81c0fa6"
  - "repo:crates/hive-cli/src/knowledge/prompt_context.rs#sha256:5aa834213928d60d45690fdfa988aff787095a2d650676558faaf4f9a919347c"
  - "repo:crates/hive-cli/src/knowledge/rule_reminder.rs#sha256:02cdf06d8ced4f6fd7c52cd0146ae99d40e289e7579ed271aa2ad04b9a193302"
  - "repo:crates/hive-wiki/src/store.rs#fn:load_collection_claims#sha256:cfcb9da5f0c5a6569f55c522a50107dfc60c49f9fcc549c6f5c5a16bc2dffa64"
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
