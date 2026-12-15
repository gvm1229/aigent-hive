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
  - "repo:AGENTS.md#sha256:9aa16d7c4e9504f39c12b9b8445004650d51f0dbecfdbafce47c968d4cd94053"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:bcbc93c7e6f765ebf66174e7ffd0715aa1d369a0097f117d8cbeeb58bf536bde"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:8b7728e72cf084331bb7bd37129c186e0fe576426258e86b988ad773f068a46c"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:c95d25175ab24f99595abafb7fc0481394939faed6bc9e78ac100a8e43a0ae20"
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
