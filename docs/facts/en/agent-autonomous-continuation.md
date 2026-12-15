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
  - "repo:.agents/directives/01-behavior.md#sha256:6c21a24e2876efcb2f27bda85d0d4d314f51d172caf1a3ebd3788d2433714f46"
  - "repo:AGENTS.md#sha256:9aa16d7c4e9504f39c12b9b8445004650d51f0dbecfdbafce47c968d4cd94053"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:065aec8c612d17267583b0b612b447545aa0d4c5c0449d316ddf7859392197d5"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:0148f982ce8836fec96f9903659ff3cdc6e5e59780b390a9a40efe6ee421546a"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:6880003f04f6622e1989f21de9fe4bb05a356fdf87165e06ad5dfbb440a260fc"
  - "repo:crates/hive-render/src/lib.rs#sha256:5fa7dcbd13f7ee572507ccad4feb53d7a8f9112d197de9046d1b67c2fdec79ea"
  - "repo:harness/directives/00-project-harness.md#sha256:9ad1c15d952c37eee2d6f86148156c31e62b395d1ef2e380e46e621de0c2f8d7"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:6b956baa356f843ede4982ddb2fe12f6660c037650f76ecc77971c6fc8a10798"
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
