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
  - "repo:AGENTS.md#sha256:5881dbff9dcc4bc27d72add4f745c6f49c040318ffba5b719698af7236fc35de"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:c0a0d65b64f3c4f1b5a68f1cadbfb1ce28ac92eaf6e8271e7ede4f3471f9ffea"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:ddb6799192200c114ba7cb9e5b82e6ec519cb3f715853f89730b5ec49f90bfc2"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:fa98f7b1234a6e73ac8bafcc682249267cf7f0c90bbffa890d78f75f8d0a0d38"
  - "repo:crates/hive-render/src/lib.rs#sha256:e85b42b696250b9854cc24007c48ae19bb12978ce752678a37bb0ad0642497db"
  - "repo:harness/directives/00-project-harness.md#sha256:2f12882c87ce25d5e3cc7f6c687d9945a6b867fa47629cf11a6432b4b620a5d4"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:5930fb95ece16294d84aaf25853e7cd30efd06d570d0900c7a55930e02720ebd"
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
