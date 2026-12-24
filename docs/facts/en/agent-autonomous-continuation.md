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
  - "repo:AGENTS.md#sha256:45bd721f13f5694c6ce375330a96f35c4c46b6a75a1648a03cf76bf27b31c1a9"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:a97db77c643f5c4ca1256e4eda4f4ac8c3be9d76c83a6c07a0f9ee5b99fea7bc"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:7343e75670d7e0db16048b6647750866ad5494c5e3cb384d83dbac0b25ef3a1d"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:bc8c03d4c8316f3b1d01ee51007926de6c641045cbfb2701391487a01d036448"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:5bd5f9c94d5d395b806931b2a3bcf54eb21a05b8a9d0b2adcbf9c8bbec022b55"
  - "repo:harness/directives/00-project-harness.md#sha256:30bbf72de80de94519f6581c0f37b11f888ed3d6b1b562a3afc7add0802d54cc"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:9a0793ca65505cf76a01196a2507f551a721a96619cbfc2cbbb1bb8011e181df"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:ffff2caba224d5b73efefb9094f4579fd5d636f1ad0a8379b6a022308022b5bd"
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
