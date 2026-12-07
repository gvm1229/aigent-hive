---
schema_version: 1
pair_id: agent-autonomous-continuation
topic_slug: agent-autonomous-continuation
language: en
counterpart: ../ko/agent-autonomous-continuation.md
title: "Agent Autonomous Continuation"
summary: "Usage halts take priority; otherwise independent work continues and stable release remains explicit-only."
tags: [agent, completion, regression]
aliases: ["No premature closure"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:54f993c4403e7de3612efa12f499bbf1c3a957ee5893875cb0c50204505b1f40"
  - "repo:AGENTS.md#sha256:0ed9ceba9600c6ce98df84f6a559c53ac40bd34d2ff5654872e3f083fd5ddbd5"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:065aec8c612d17267583b0b612b447545aa0d4c5c0449d316ddf7859392197d5"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:1d202c42bab118759d2c6a9d629c5ea9642c602a9a203bc284c91ff98af5bee0"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:9cf1f15bf58153bf4ed5b40d8f0f0fdaa8b898125a66dab727a25c315d1e0391"
  - "repo:crates/hive-render/src/lib.rs#sha256:46fc8f3a537f294ae0415811634c1368024f142d18691d2fb9e1e3ed99063e9e"
  - "repo:harness/directives/00-project-harness.md#sha256:209a6b7dcad0a3a26ec8c97ae1c411d0b855df1d84021e4552e24ae9c8cf4371"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:7e67ad4dd7f5aa2fba68c6d69bde35dc94727a433456d425b93ab16fe939b981"
links: [automated-user-handoff, source-development, steering-preservation]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent Autonomous Continuation

Source and consumer agents must continue while an independent in-scope action remains. A partial
host, fixture, or external-evidence failure stays with its criterion and cannot block a whole Goal
or task. Stable tag, protected-branch integration, publication, and installation require explicit
authorization of the named stable version in the current request.

An observed usage halt overrides continuation and closure. After exhaustion, the agent sends only a short halt notice and defers checkpoints, knowledge, lint, Git, cleanup and handoff tools until a new request receives fresh allowed usage.
