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
  - "repo:.agents/directives/01-behavior.md#sha256:af66e39c742634d7da7d22fe832494ccb467f3d7cc265eacc4cc2073121d1d07"
  - "repo:AGENTS.md#sha256:9aa16d7c4e9504f39c12b9b8445004650d51f0dbecfdbafce47c968d4cd94053"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:4bb6c2a7483a874164a03909e94559e086b576c610472de9a2fb106e57ac6d11"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:916ddc5aa720b1184c3ca455dcb34ce96b8f248c5c97a1f32261a632c7ac1c3f"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:3dc4af28282504eae3268f2f2c0fe2315a50b0b4a5e2b6e539ad41bc2c37746d"
  - "repo:crates/hive-render/src/lib.rs#sha256:ad9d6b7ca2ce56855e05b1330ad6aa9643de1be436e24152b374d42ef7afeb9f"
  - "repo:harness/directives/00-project-harness.md#sha256:2f12882c87ce25d5e3cc7f6c687d9945a6b867fa47629cf11a6432b4b620a5d4"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:6989897301d63ad04fe8f6ecf9bb776e3739946678a6a1453df9afef18f9bd9e"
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
