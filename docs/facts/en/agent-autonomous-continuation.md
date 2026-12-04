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
  - "repo:AGENTS.md#sha256:6385f5f22634a8e51134d7310f4b5416820ed27f9419a9de206c97be26733861"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:147a7ed9221cf914f57a7f9eb62f54bedd4ef5929a51c45d245d14b1e4b66ee0"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:d2ce032d8801551a978306288cff7236af3a123105ae518f41edcc5d1cdea7ff"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:7b65b005a33de9ba9651a90ae71034c8b5766c3f74b28da581c99ebf5f4f45df"
  - "repo:crates/hive-render/src/lib.rs#sha256:bdc99485c0ed38d9002b6574c02d9f40e5e795102500de9b51c47961c9d58461"
  - "repo:harness/directives/00-project-harness.md#sha256:2745a3b014401254f4188ce8eff69270453fd3a9fc22e12c0b1ecf285f989559"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d263c84680b1b11fc49175ee181955a2b18fd90e819b1929212fd818b176e3fd"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:aeb9d24f598e4fc67e59c29114714a7b4d8b77bdfc7b819b6a94762ef35cf195"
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
