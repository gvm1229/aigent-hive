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
  - "repo:AGENTS.md#sha256:b8f3dc5780989f3f3d18a09417f46a970d9c095d1b6ad324710ce984610e9101"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:7105037fe778192405a5476d87e26926bf0a4a4464640a42f862c43e5fb84dd6"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:ce67e1f420ecdf9dcb598b468e60ed280ddedd66608d0f98bdf6770e0238cc32"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:fa98f7b1234a6e73ac8bafcc682249267cf7f0c90bbffa890d78f75f8d0a0d38"
  - "repo:crates/hive-render/src/lib.rs#sha256:e85b42b696250b9854cc24007c48ae19bb12978ce752678a37bb0ad0642497db"
  - "repo:harness/directives/00-project-harness.md#sha256:c459a59e956b03af64026d56534bbcddb1787b8c2e411eab9b3df5f67fe9e782"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:9ab2dd937713c4bdb69b92f43e8d4dc5b0bbfda54fa172bf00fd83e17e641c7a"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:750b9dad2eb99d58e52812b7fd0c3e95d27f96bd65422c47c3ea010e1a8e9a46"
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
