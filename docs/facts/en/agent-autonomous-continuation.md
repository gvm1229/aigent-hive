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
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:de09f363a4c16c429ae7689f8e1a280045ddf3c30e8c1d2e10227be7c796581d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:08be71e48aa73b2a6d20ce6be49bba9c80422db5d5b58d23ae1488e9b678070c"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:3681d52b52f8a4e7ed02a8d3ffa379cd539545c5f6436c4e3870728ce59a922b"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:5bd5f9c94d5d395b806931b2a3bcf54eb21a05b8a9d0b2adcbf9c8bbec022b55"
  - "repo:harness/directives/00-project-harness.md#sha256:2709b9210f7b208c6cdc0ce2797c630cd98cc26bc214aecaa417af54315ffc34"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:1bb3b15d607b2c3cfac134ffb9a1f485e1765df671f1226aac659bee1a9b424d"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:0a9a9f0841431332d6d77a2a2bf2e2d458976626493925e2f1291365f5420528"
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
