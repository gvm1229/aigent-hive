---
schema_version: 1
pair_id: response-language-line
topic_slug: response-language-line
language: en
counterpart: ../ko/response-language-line.md
title: "The saved response language is restated on every prompt"
summary: "The prompt hook and the compaction reminder open with one line naming the saved response language."
tags: [hooks, policy]
aliases: ["interface_language", "response language"]
sources:
  - "repo:crates/hive-cli/src/knowledge/prompt_context.rs#fn:prompt_context_traced_for_host#sha256:3f72e52fca18f97cc5c95a99c56110949e63db49532377d4d85667cf09e43753"
  - "repo:crates/hive-cli/src/knowledge/rule_reminder.rs#fn:response_language_line#sha256:9cee59d451731840d8afc3ce9af2ddee9acbe283d0aa3ef216a7f5d76723e32c"
links: [pinned-rules-every-prompt]
reviewed_revision: "git:80e285e1d378fa36b036890a89c92659a6c7b9f7"
status: active
---

# The saved response language is restated on every prompt

From 0.17.0 the prompt hook (`hive knowledge prompt-context`, Claude and Antigravity) and the
Claude reminder after a context compaction open with one line: the saved `interface_language`,
and that a message in another language does not change it. The line appears even when the
search finds nothing or the Wiki is off; without a readable user setup there is no line. It
stays under 200 bytes. `HIVE_RULE_REMINDER=off` removes the line, and
`HIVE_KNOWLEDGE_PROMPT_CONTEXT=off` turns the whole prompt hook off. Codex has no such hook, so
it does not get the line.
