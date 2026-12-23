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
  - "repo:.agents/directives/01-behavior.md#sha256:f0e3e1b8bfdb01097a5ce9d3bb3dd0be7289ab97847e3c7883e758b11183fcd0"
  - "repo:AGENTS.md#sha256:ae8e70bb4d12328fdf8de6bf7f2bddd7e3e93f796173b3198c3d3d8146d219bf"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:f6c718e119b5589f14bf469db0d6ece92e0a58aa6a3395f2659ecff7ff9f0b7d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:e439cd04eb43986f09381999012ab83151b3fdaa0602ce6d9c2d69fd2a23e07a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:c8b8714010dc8fb30ea10a51069b12dda8cc134927e102900e933938c29e763d"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:3672c1d1765215c5f9caf0064565a74aa9c199a71ef8b42f1e5fd79b05880875"
  - "repo:harness/directives/00-project-harness.md#sha256:5a49919ed8210942709fbb5364c62c887bb0ea69a78fc74b01808d94b9c7ca58"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d8762f1d4ea96d7ee0e71eb9eb6922d37d7f28e474f32d8f9a44524966a2a0b1"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:f61e2346153593f4a98cf79e29dea3f7061490c535624a7a53a648c236434d20"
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
