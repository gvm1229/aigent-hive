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
  - "repo:crates/hive-cli/src/user_install.rs#sha256:952c1d46fe9a8333ec377f65fd1c2f1c1d1d9f19e01e257b066dd39c85bb7151"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:5414bd2514c02e2a6a9ef3f0e6d8073165dec0cec376845e515a7d8a8e433922"
  - "repo:crates/hive-render/src/lib.rs#sha256:e85b42b696250b9854cc24007c48ae19bb12978ce752678a37bb0ad0642497db"
  - "repo:harness/directives/00-project-harness.md#sha256:2f12882c87ce25d5e3cc7f6c687d9945a6b867fa47629cf11a6432b4b620a5d4"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:48887854361dbe6f34014b497493c8922f21fa7202faf6599af1df615cd6739d"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:85bdc964038bbc2c313ab5fa64904789822071f06ff629c0dc9b4938cc6344ea"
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
