---
schema_version: 1
pair_id: agent-autonomous-continuation
topic_slug: agent-autonomous-continuation
language: en
counterpart: ../ko/agent-autonomous-continuation.md
title: "Agent Autonomous Continuation"
summary: "Observed quota exhaustion takes priority; otherwise independent work continues and stable release remains explicit-only."
tags: [agent, completion, regression]
aliases: ["No premature closure"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:5696381c97edd33d9928fee585ead360cd2584848283871ad4b9f4fa15160680"
  - "repo:AGENTS.md#sha256:abb23f07b94040bdd5b258c586aa83189eae6d5ea31daf57890469365b71e504"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:531030171abb0156b3360a2850d3a648e2c8182db95587e6be4cf541d0a5dabc"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:056cdd787e84304e3ffdc2528c38aaaa13987aa3d185333e18a8d04cbaab1b68"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:3681d52b52f8a4e7ed02a8d3ffa379cd539545c5f6436c4e3870728ce59a922b"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:5bd5f9c94d5d395b806931b2a3bcf54eb21a05b8a9d0b2adcbf9c8bbec022b55"
  - "repo:harness/directives/00-project-harness.md#sha256:a724f79cfa92ef604e6161efa3611f3f5a55da78d3f45623bc7ca3a0016f1736"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:380f923a67b6bee0d36f872493d6bfefe61bfdfaff5827de34fbf4a40d32f9f2"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:8825c01d61be1e2f977d1c026d08f1aa04d2dfce7933eeee6721d2b61ebb171b"
links: [automated-user-handoff, source-development, steering-preservation]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent Autonomous Continuation

Source and consumer agents must continue while an independent in-scope action remains. A partial
host, fixture, or external-evidence failure stays with its criterion and cannot block a whole Goal
or task. Stable tag, protected-branch integration, publication, and installation require explicit
authorization of the named stable version in the current request.

Observed quota exhaustion overrides continuation and closure. The agent then sends only a short notice and defers checkpoints, knowledge, lint, Git, cleanup and handoff tools until a new request receives fresh allowed usage.
