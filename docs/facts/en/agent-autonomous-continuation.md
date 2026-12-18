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
  - "repo:AGENTS.md#sha256:0c905da6f999559917e559f2808a1d094328debc3b35b24aaead02f08aacb464"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:7105037fe778192405a5476d87e26926bf0a4a4464640a42f862c43e5fb84dd6"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:fc2e775cb47ab4905b96e8ecf69053e921148faa42817ede4611a896b21d6dd5"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:b62719b659baa740fa9d10a80ddc17a3b5f7227e52a6b7827991b84eb20f9e73"
  - "repo:crates/hive-render/src/lib.rs#sha256:6c5675a0a2c2f73da0fa6dbd3df28209a5485dbdc4e5279234567e2daac36f65"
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
