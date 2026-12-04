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
  - "repo:AGENTS.md#sha256:228a7cc44d2cf7f178ccf94158360a7950677874672877c13125efab635f0a0f"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:26340717077e1fcf0e8dd21b72428b491176a2d6255ce92467bd591b87403434"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:195bb32f11c03a91917aa2964ad45445cfd2b50a0b3bea2ba6928e98044d2861"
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
